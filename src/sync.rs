//! What two Kestrels share: the one on your PC and your always-on server.
//!
//! Flows, auto-reply rules, scheduled messages, quick replies, notes, the board and reminders are
//! laid out as one flat list ("flow/17…", "card/972…"), and compared item by item with how both
//! looked after the last time. So a flow you change on the PC and a note a flow writes on the
//! server both survive. When the same item changed on both sides, the PC's wins; an item one side
//! removed stays removed, so a scheduled message that went out can't come back.
//!
//! Files that flows send are on your PC. In the list they're named by their contents
//! ("kestrel-file:<sha256>/<name>") and the server keeps a copy.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};
use std::time::SystemTime;

use anyhow::{Context, Result, anyhow};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sha2::Digest;

use crate::core::{AppEvent, Core};
use crate::flowrun::Flows;
use crate::flows::{Flow, Kind, Step};

/// Both sides must write the list the same way. Raise it when a block or a field is added, so an
/// older server is asked to update instead of losing what it doesn't know.
pub const FORMAT: u32 = 1;

pub type Items = BTreeMap<String, Value>;

const FILE: &str = "kestrel-file:";
/// Biggest file a flow can take along to the server.
pub const MAX_FILE: u64 = 64 * 1024 * 1024;

fn js<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// Your always-on server, as your PC knows it (server.json).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Link {
    /// Like "https://kestrel-abc.fly.dev"; empty: there's none.
    pub url: String,
    /// What signing in gave this PC.
    pub token: String,
    /// It may use your Claude key.
    pub key: bool,
    /// The list as both had it last time, and the server's fingerprint of it.
    pub base: Items,
    pub rev: String,
    /// The last notice that was shown here.
    pub seen: u64,
    /// The server's `web::Door::era` when `base` was made.
    pub era: u64,
    /// Made on Fly.io by Kestrel: the app and machine there, so it can be updated and removed.
    pub fly_app: String,
    pub fly_machine: String,
}

/// Everything there is to share, as it is now. `with_key`: your Claude key too.
pub fn gather(core: &Core, with_key: bool) -> Items {
    let mut out = Items::new();
    let cfg = core.cfg();
    {
        let flows = core.flows.get();
        for f in &flows.flows {
            let mut f = f.clone();
            each_file(&mut f.steps, &mut |p| *p = to_token(p));
            out.insert(format!("flow/{}", f.id), js(&f));
        }
        out.insert("order/flow".into(), js(&flows.flows.iter().map(|f| f.id).collect::<Vec<_>>()));
    }
    for r in &cfg.automations {
        out.insert(format!("rule/{}", r.id), js(r));
    }
    out.insert("order/rule".into(), js(&cfg.automations.iter().map(|r| r.id).collect::<Vec<_>>()));
    for s in &cfg.scheduled {
        out.insert(format!("later/{}", s.id), js(s));
    }
    {
        let d = core.desk.get();
        for q in &d.quick {
            let mut q = q.clone();
            q.file = to_token(&q.file);
            out.insert(format!("quick/{}", q.id), js(&q));
        }
        for b in &d.boxes {
            out.insert(format!("box/{}", b.id), js(b));
        }
        for (chat, c) in &d.cards {
            out.insert(format!("card/{chat}"), js(c));
        }
        for r in &d.reminders {
            out.insert(format!("reminder/{}", r.id), js(r));
        }
        out.insert("stages".into(), js(&d.stages));
    }
    out.insert("set/language".into(), json!(cfg.language));
    out.insert("set/time_zone".into(), json!(if crate::web::is_server() { cfg.time_zone.clone() } else { crate::clock::zone() }));
    out.insert("set/locked".into(), json!(core.store.locked_chats().unwrap_or_default()));
    out.insert("set/agent_mode".into(), js(&cfg.agent_mode));
    out.insert("set/sends".into(), json!(cfg.agent_sends_per_minute));
    out.insert("set/ai_model".into(), json!(cfg.ai_model));
    out.insert("set/biz_buttons".into(), json!(cfg.biz_buttons));
    // the ones only this network can reach stay here
    out.insert("set/webhooks".into(), js(&cfg.webhooks.iter().filter(|u| !crate::net::at_home(u)).collect::<Vec<_>>()));
    if with_key {
        out.insert("set/ai_key".into(), json!(cfg.ai_api_key));
    }
    out
}

/// This Kestrel started without some of its files (a new one, or one whose files got lost or
/// damaged). What's missing now wasn't deleted by you, so the other side mustn't delete it too.
pub fn began_empty(core: &Core, no_config: bool) {
    // written now, so the next start isn't taken for another loss
    core.desk.change(|_| ());
    core.flows.change(|_| ());
    core.web.change(|w| w.era = crate::automation::next_id());
    if core.link.get().url.is_empty() {
        return;
    }
    let now = gather(core, core.link.get().key);
    core.link.change(|l| {
        l.rev.clear();
        l.base.retain(|k, _| k.starts_with("set/") && !no_config);
        // settings and orders that began again here: the server's count
        l.base.extend(now.into_iter().filter(|(k, _)| k.starts_with("order/") || no_config && k.starts_with("set/")));
    });
}

/// A short fingerprint: the same list always has the same one.
pub fn rev(items: &Items) -> String {
    hex(&sha2::Sha256::digest(serde_json::to_vec(items).unwrap_or_default()))[..32].to_string()
}

/// `mine` and `theirs` brought together. `base` is how both looked last time.
pub fn merge(base: &Items, mine: &Items, theirs: &Items) -> Items {
    let mut out = Items::new();
    let keys: std::collections::BTreeSet<&String> = base.keys().chain(mine.keys()).chain(theirs.keys()).collect();
    for k in keys {
        let (b, m, t) = (base.get(k), mine.get(k), theirs.get(k));
        let v = if m == t || t == b {
            m
        } else if m == b {
            t
        } else if b.is_some() && (m.is_none() || t.is_none()) {
            None
        } else if let (true, Some(Value::Object(m)), Some(Value::Object(t))) = (k.starts_with("card/"), m, t) {
            // a note you wrote here and an answer a flow kept there are both part of the card
            let none = serde_json::Map::new();
            out.insert(k.clone(), Value::Object(merge_fields(b.and_then(Value::as_object).unwrap_or(&none), m, t)));
            continue;
        } else {
            m
        };
        if let Some(v) = v {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

type Fields = serde_json::Map<String, Value>;

fn merge_fields(b: &Fields, m: &Fields, t: &Fields) -> Fields {
    let mut out = Fields::new();
    for k in m.keys().chain(t.keys().filter(|k| !m.contains_key(*k))) {
        let v = match (b.get(k), m.get(k), t.get(k)) {
            (_, Some(Value::Object(m)), Some(Value::Object(t))) => Some(Value::Object(merge_fields(b.get(k).and_then(Value::as_object).unwrap_or(&Fields::new()), m, t))),
            (b, m, t) if m == b => t.cloned(),
            (_, m, _) => m.cloned(),
        };
        if let Some(v) = v {
            out.insert(k.clone(), v);
        }
    }
    out
}

fn read<T: DeserializeOwned>(k: &str, v: &Value) -> Result<T> {
    serde_json::from_value(v.clone()).with_context(|| format!("can't read {}", k.split('/').next().unwrap_or(k)))
}

/// All items of one kind ("flow/…"), by id.
fn all<T: DeserializeOwned>(items: &Items, kind: &str) -> Result<BTreeMap<String, T>> {
    let start = format!("{kind}/");
    items.range(start.clone()..).take_while(|(k, _)| k.starts_with(&start)).map(|(k, v)| Ok((k[start.len()..].to_string(), read(k, v)?))).collect()
}

/// In the order somebody put them in; new ones at the end, oldest first.
fn ordered<T: DeserializeOwned>(items: &Items, kind: &str) -> Result<Vec<T>> {
    let order: Vec<u64> = items.get(&format!("order/{kind}")).map(|v| read(kind, v)).transpose()?.unwrap_or_default();
    let mut v: Vec<(u64, T)> = all::<T>(items, kind)?.into_iter().map(|(id, x)| (id.parse().unwrap_or(0), x)).collect();
    v.sort_by_key(|(id, _)| (order.iter().position(|o| o == id).unwrap_or(usize::MAX), *id));
    Ok(v.into_iter().map(|(_, x)| x).collect())
}

/// Make this Kestrel's things look like `items`. Nothing changes if any of it can't be read.
pub fn apply(core: &Core, items: &Items) -> Result<()> {
    let mut flows: Vec<Flow> = ordered(items, "flow")?;
    let rules: Vec<crate::automation::Rule> = ordered(items, "rule")?;
    let later: BTreeMap<String, crate::automation::Scheduled> = all(items, "later")?;
    let mut quick: Vec<crate::desk::QuickReply> = ordered(items, "quick")?;
    let boxes: Vec<crate::desk::BoxMsg> = ordered(items, "box")?;
    let cards: BTreeMap<String, crate::desk::Card> = all(items, "card")?;
    let reminders: Vec<crate::desk::Reminder> = ordered(items, "reminder")?;
    let stages: Option<Vec<String>> = items.get("stages").map(|v| read("stages", v)).transpose()?;
    let mode = items.get("set/agent_mode").map(|v| read("agent mode", v)).transpose()?;
    let locked: Option<Vec<String>> = items.get("set/locked").map(|v| read("locked chats", v)).transpose()?;
    let hooks: Option<Vec<String>> = items.get("set/webhooks").map(|v| read("webhooks", v)).transpose()?;

    for f in &mut flows {
        each_file(&mut f.steps, &mut |p| *p = to_path(p));
    }
    for q in &mut quick {
        q.file = to_path(&q.file);
    }
    let old = core.flows.get().flows.clone();
    if old != flows {
        // conversations inside a flow that looks different now would land on the wrong blocks
        let changed: Vec<u64> = old.iter().filter(|f| flows.iter().find(|n| n.id == f.id).is_none_or(|n| n.steps != f.steps)).map(|f| f.id).collect();
        core.runs.change(|r| r.runs.retain(|_, x| !changed.contains(&x.flow)));
        core.flows.change(|d| *d = Flows { flows });
    }
    core.desk.change(|d| {
        d.quick = quick;
        d.boxes = boxes;
        d.cards = cards;
        d.reminders = reminders;
        if let Some(s) = stages {
            d.stages = s;
        }
    });
    let text = |k: &str| items.get(k).and_then(Value::as_str).map(str::to_string);
    core.update_config(|c| {
        c.automations = rules;
        c.scheduled = later.into_values().collect();
        c.scheduled.sort_by_key(|s| s.at);
        if let Some(v) = text("set/language").filter(|l| l == "en" || l == "he") {
            c.language = v;
        }
        if let Some(m) = mode {
            c.agent_mode = m;
        }
        if let Some(z) = text("set/time_zone").filter(|_| crate::web::is_server()) {
            crate::clock::set_zone(&z);
            c.time_zone = z;
        }
        if let Some(n) = items.get("set/sends").and_then(Value::as_u64) {
            c.agent_sends_per_minute = n.clamp(1, 1000) as u32;
        }
        if let Some(v) = text("set/ai_model") {
            c.ai_model = v;
        }
        if let Some(b) = items.get("set/biz_buttons").and_then(Value::as_bool) {
            c.biz_buttons = b;
        }
        if let Some(v) = text("set/ai_key") {
            c.ai_api_key = v;
        }
        if let Some(h) = hooks {
            let home: Vec<String> = c.webhooks.iter().filter(|u| crate::net::at_home(u)).cloned().collect();
            c.webhooks = h.into_iter().filter(|u| !crate::net::at_home(u)).chain(home).collect();
        }
    });
    if let Some(locked) = locked {
        let now = core.store.locked_chats()?;
        for jid in now.iter().filter(|j| !locked.contains(j)) {
            core.store.set_chat_flag(jid, "locked", 0)?;
        }
        for jid in locked.iter().filter(|j| !now.contains(j)) {
            core.store.set_chat_flag(jid, "locked", 1)?;
        }
    }
    core.emit(AppEvent::ChatsChanged);
    Ok(())
}

// ------------------------------------------------------------------ files

fn each_file(steps: &mut Vec<Step>, f: &mut impl FnMut(&mut String)) {
    for s in steps {
        if let Kind::File { path, .. } = &mut s.kind {
            f(path);
        }
        for b in s.kind.branches_mut() {
            each_file(b, f);
        }
    }
}

/// Where copies of flow files are kept (set when Kestrel starts).
static DIR: RwLock<Option<PathBuf>> = RwLock::new(None);
/// Fingerprints already worked out, and which file on this PC each name stands for.
static KNOWN: Mutex<Option<Known>> = Mutex::new(None);

#[derive(Default)]
struct Known {
    of: HashMap<PathBuf, (u64, Option<SystemTime>, String)>,
    paths: HashMap<String, String>,
}

pub fn keep_files_in(dir: PathBuf) {
    *DIR.write().unwrap_or_else(|p| p.into_inner()) = Some(dir);
}

/// The fingerprint inside "kestrel-file:<sha256>/<name>".
fn sha_of(token: &str) -> Option<&str> {
    let sha = token.strip_prefix(FILE)?.split('/').next()?;
    is_sha(sha).then_some(sha)
}

pub fn is_sha(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The copy of a flow file, whether it's there or not.
pub fn copy_of(sha: &str) -> Option<PathBuf> {
    if !is_sha(sha) {
        return None;
    }
    DIR.read().unwrap_or_else(|p| p.into_inner()).as_ref().map(|d| d.join(sha))
}

/// The real file behind a path in a flow or a quick reply: itself, or the copy that's kept here
/// (under its own name, because that's what the other person sees).
pub fn file(path: &str) -> PathBuf {
    let Some(sha) = sha_of(path) else { return PathBuf::from(path) };
    let Some(copy) = copy_of(sha) else { return PathBuf::from(path) };
    let named = copy.with_file_name(format!("{sha}.d")).join(safe_name(path));
    if !named.exists() && copy.exists() {
        let _ = std::fs::create_dir_all(named.parent().unwrap_or(&copy));
        if std::fs::hard_link(&copy, &named).is_err() {
            let _ = std::fs::copy(&copy, &named);
        }
    }
    named
}

pub fn safe_name(path: &str) -> String {
    let n: String = path.rsplit(['/', '\\']).next().unwrap_or("").chars().map(|c| if c.is_alphanumeric() || ".-_ ()".contains(c) { c } else { '_' }).take(120).collect();
    let n = n.trim_matches(|c| c == '.' || c == ' ').to_string();
    if n.is_empty() { "file".into() } else { n }
}

fn to_token(path: &str) -> String {
    if path.is_empty() || path.starts_with(FILE) {
        return path.to_string();
    }
    match fingerprint(Path::new(path)) {
        Ok(sha) => {
            let token = format!("{FILE}{sha}/{}", safe_name(path));
            if let Some(k) = KNOWN.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
                k.paths.insert(token.clone(), path.to_string());
            }
            token
        }
        // it's gone, or too big: the server will say it's missing, as this PC does
        Err(_) => path.to_string(),
    }
}

/// This PC's own file for a name, when it's still the one it stood for.
fn to_path(token: &str) -> String {
    if token.starts_with(FILE) {
        if let Some(p) = KNOWN.lock().unwrap_or_else(|p| p.into_inner()).as_ref().and_then(|k| k.paths.get(token)) {
            return p.clone();
        }
    }
    token.to_string()
}

fn fingerprint(path: &Path) -> Result<String> {
    let m = std::fs::metadata(path)?;
    if !m.is_file() || m.len() > MAX_FILE {
        return Err(anyhow!("not a file Kestrel can take along"));
    }
    let now = (m.len(), m.modified().ok());
    {
        let mut k = KNOWN.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((len, at, sha)) = k.get_or_insert_default().of.get(path) {
            if (*len, *at) == now {
                return Ok(sha.clone());
            }
        }
    }
    let mut h = sha2::Sha256::new();
    let (mut f, mut buf) = (std::fs::File::open(path)?, vec![0u8; 256 * 1024]);
    loop {
        match std::io::Read::read(&mut f, &mut buf)? {
            0 => break,
            n => h.update(&buf[..n]),
        }
    }
    let sha = hex(&h.finalize());
    KNOWN.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert_default().of.insert(path.to_path_buf(), (now.0, now.1, sha.clone()));
    Ok(sha)
}

/// Files the list talks about that aren't kept here.
pub fn missing(items: &Items) -> Vec<String> {
    let mut out: Vec<String> = tokens(items).into_iter().filter(|t| sha_of(t).and_then(copy_of).is_some_and(|p| !p.exists())).filter_map(|t| sha_of(&t).map(str::to_string)).collect();
    out.sort();
    out.dedup();
    out
}

/// The file on this PC for a fingerprint in the list.
pub fn local_file(items: &Items, sha: &str) -> Option<PathBuf> {
    let t = tokens(items).into_iter().find(|t| sha_of(t) == Some(sha))?;
    let p = PathBuf::from(to_path(&t));
    if p.exists() { Some(p) } else { copy_of(sha).filter(|p| p.exists()) }
}

fn tokens(items: &Items) -> Vec<String> {
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) if sha_of(s).is_some() => out.push(s.clone()),
            Value::Array(a) => a.iter().for_each(|v| walk(v, out)),
            Value::Object(o) => o.values().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    items.iter().filter(|(k, _)| k.starts_with("flow/") || k.starts_with("quick/")).for_each(|(_, v)| walk(v, &mut out));
    out
}

pub fn fingerprint_of(bytes: &[u8]) -> String {
    hex(&sha2::Sha256::digest(bytes))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(v: &[(&str, &str)]) -> Items {
        v.iter().map(|(k, x)| (k.to_string(), json!(x))).collect()
    }

    #[test]
    fn changes_on_both_sides_come_together() {
        let base = items(&[("flow/1", "a"), ("flow/2", "b"), ("card/x", "old"), ("later/5", "hi"), ("later/6", "yo")]);
        let mine = items(&[("flow/1", "a2"), ("card/x", "old"), ("later/5", "hi, edited"), ("later/6", "yo"), ("later/7", "new")]);
        let theirs = items(&[("flow/1", "a"), ("flow/2", "b"), ("card/x", "a flow wrote this"), ("card/y", "and this")]);
        let m = merge(&base, &mine, &theirs);
        // flow 2 was deleted here, 5 and 6 were sent there (even though 5 was edited here meanwhile)
        assert_eq!(m, items(&[("flow/1", "a2"), ("card/x", "a flow wrote this"), ("card/y", "and this"), ("later/7", "new")]));
        // the same change twice is one change, and the PC wins a real conflict
        assert_eq!(merge(&base, &items(&[("flow/1", "z")]), &items(&[("flow/1", "z")])), items(&[("flow/1", "z")]));
        assert_eq!(merge(&base, &items(&[("flow/1", "pc")]), &items(&[("flow/1", "server")])), items(&[("flow/1", "pc")]));
        // the first time there is no "last time": both keep everything
        assert_eq!(merge(&Items::new(), &items(&[("flow/1", "a")]), &items(&[("flow/2", "b")])), items(&[("flow/1", "a"), ("flow/2", "b")]));
        assert_eq!(rev(&m), rev(&m.clone()));
        assert_ne!(rev(&m), rev(&base));
    }

    #[test]
    fn a_card_changed_on_both_sides_keeps_both() {
        let one = |note: &str, city: Option<&str>, old: bool| -> Items {
            let mut facts = serde_json::Map::new();
            city.map(|c| facts.insert("city".into(), json!(c)));
            old.then(|| facts.insert("old".into(), json!("x")));
            [("card/a".to_string(), json!({"note": note, "stage": "New", "facts": facts}))].into()
        };
        let m = merge(&one("", None, true), &one("call back", None, false), &one("", Some("Haifa"), true));
        assert_eq!(m, one("call back", Some("Haifa"), false));
    }

    #[test]
    fn everything_arrives_as_it_left() {
        let dir = std::env::temp_dir().join(format!("kestrel-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let pc = Core::new(dir.join("pc"), rt.handle().clone()).unwrap();
        let server = Core::new(dir.join("server"), rt.handle().clone()).unwrap();
        let brochure = dir.join("price list.pdf");
        std::fs::write(&brochure, b"%PDF not really").unwrap();
        let mut f = Flow { name: "Prices".into(), enabled: true, trusted: true, ..Default::default() };
        f.steps = vec![Step { id: 0, kind: Kind::Hours { from: 9, to: 18, days: vec![0, 1], open: vec![Step { id: 0, kind: Kind::File { path: brochure.to_string_lossy().into(), caption: "here".into() } }], closed: vec![] } }];
        let first = pc.flows.change(|d| d.put(f));
        let second = pc.flows.change(|d| d.put(Flow { id: 1, name: "Second".into(), ..Default::default() }));
        pc.desk.change(|d| {
            d.edit_card("1@s.whatsapp.net", |c| c.note = "likes tea".into());
            d.set_stage("1@s.whatsapp.net", "VIP");
        });
        pc.update_config(|c| {
            c.scheduled.push(crate::automation::Scheduled { id: 9, chat: "1@s.whatsapp.net".into(), text: "later".into(), at: 5, ..Default::default() });
            c.webhooks = vec!["https://hooks.example.com/a".into(), "http://localhost:5678/b".into()];
            c.ai_api_key = "secret".into();
        });
        let list = gather(&pc, false);
        let text = serde_json::to_string(&list).unwrap();
        assert!(!text.contains("secret") && !text.contains("localhost") && !text.contains("sync-"), "the key, home addresses and this PC's folders stay here");
        apply(&server, &list).unwrap();
        assert_eq!(server.flows.get().flows.iter().map(|f| f.id).collect::<Vec<_>>(), [first, second], "in the same order");
        assert_eq!(server.desk.get().card("1@s.whatsapp.net").note, "likes tea");
        assert_eq!(server.cfg().scheduled.len(), 1);
        assert_eq!(rev(&gather(&server, false)), rev(&list), "and it reads the same from there");
        // the server hasn't the file yet; once it has, the flow sends it under its own name
        keep_files_in(dir.join("files"));
        let sha = missing(&list).pop().unwrap();
        assert_eq!(local_file(&list, &sha).unwrap(), brochure);
        std::fs::create_dir_all(dir.join("files")).unwrap();
        std::fs::copy(&brochure, copy_of(&sha).unwrap()).unwrap();
        assert!(missing(&list).is_empty());
        let there = file(&format!("{FILE}{sha}/price list.pdf"));
        assert_eq!(there.file_name().unwrap(), "price list.pdf");
        assert_eq!(std::fs::read(there).unwrap(), b"%PDF not really");
        assert_eq!(file("C:/x/y.pdf"), PathBuf::from("C:/x/y.pdf"));
        // back on the PC it's the PC's own file again, not a copy
        apply(&pc, &gather(&server, false)).unwrap();
        assert!(matches!(&pc.flows.get().flows[0].steps[0].kind, Kind::Hours { open, .. } if matches!(&open[0].kind, Kind::File { path, .. } if *path == brochure.to_string_lossy())));
        assert_eq!(pc.cfg().ai_api_key, "secret");
        assert_eq!(pc.cfg().webhooks.len(), 2);
        // something from a newer Kestrel: nothing is touched
        let mut odd = list.clone();
        odd.insert("flow/77".into(), json!({"id": 77, "steps": [{"id": 1, "do": "teleport"}]}));
        assert!(apply(&server, &odd).is_err());
        assert_eq!(server.flows.get().flows.len(), 2);
        drop((pc, server));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_name_in_a_list_cant_point_outside() {
        for t in ["kestrel-file:../../session.db", "kestrel-file:abc/x", "kestrel-file:/etc/passwd"] {
            assert_eq!(sha_of(t), None, "{t}");
        }
        let sha = "a".repeat(64);
        assert_eq!(sha_of(&format!("{FILE}{sha}/../../x")), Some(sha.as_str()));
        assert_eq!(safe_name("kestrel-file:x/../../etc/pass wd"), "pass wd");
        assert_eq!(safe_name("C:\\a\\..\\"), "file");
    }
}
