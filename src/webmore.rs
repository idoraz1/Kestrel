//! What the browser page can do beyond the agent tools (`POST /web/api/do/{name}`, JSON in and out):
//! your lists, a chat's details, status, channels, communities, calls, your profile and privacy,
//! Claude, and building rules, boxes and flows. All of it is you (`Actor::Human`) and signed in.
//!
//! Two rules hold for every branch here: a chat that's named goes through `web::open_chat`, and
//! whatever lists chats leaves the locked ones out (`web::locked`).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use whatsapp_rust::prelude::*;

use crate::core::{Actor, AppEvent, Core};
use crate::flows::{Act, Env, Flow, Got, Kind, Run, State, Step, Tick, Trigger};
use crate::store::Message;
use crate::web::{base64, locked, open_chat, show, show_chat, who};

fn s<'a>(a: &'a Value, k: &str) -> &'a str {
    a[k].as_str().unwrap_or("").trim()
}
fn on(a: &Value, k: &str) -> bool {
    a[k].as_bool().unwrap_or(false)
}
fn n(a: &Value, k: &str, other: u64) -> u64 {
    a[k].as_u64().unwrap_or(other)
}
fn need<'a>(a: &'a Value, k: &str) -> Result<&'a str> {
    Some(s(a, k)).filter(|v| !v.is_empty()).ok_or_else(|| anyhow!("missing '{k}'"))
}
fn list(a: &Value, k: &str) -> Vec<String> {
    a[k].as_array().map(|v| v.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}
/// Ids travel as text: JavaScript can't hold every number one can be.
fn id_in(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str().and_then(|t| t.parse().ok()))
}
fn id(a: &Value) -> Result<u64> {
    id_in(&a["id"]).ok_or_else(|| anyhow!("missing 'id'"))
}
fn chat(core: &Core, a: &Value, k: &str) -> Result<String> {
    open_chat(core, need(a, k)?)
}
fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
fn message(core: &Core, a: &Value) -> Result<Message> {
    let jid = chat(core, a, "chat")?;
    core.message(&jid, need(a, "id")?)
}
fn done() -> Value {
    json!({"ok": true})
}

/// The settings the page shows and may change. The rest is either only for the window, or has a
/// way of its own (the agent mode, webhooks, your Claude key).
const OPTIONS: [&str; 26] = [
    "theme", "enter_sends", "notifications", "notification_previews", "notify_groups", "notify_reactions", "notification_sound", "auto_download", "auto_download_other",
    "big_emoji", "link_previews", "send_typing", "ai_model", "hd_photos", "auto_update", "wallpaper", "default_timer", "security_notices", "emoji_replace", "spell_check",
    "suggest_replies", "biz_buttons", "recent_emoji", "ringtone", "notify_when_away", "highlight_chats",
];

pub fn options(core: &Core) -> Value {
    let all = json!(core.cfg());
    let mut out: serde_json::Map<String, Value> = OPTIONS.iter().map(|k| (k.to_string(), all[*k].clone())).collect();
    out.insert("models".into(), json!(crate::ai::MODELS));
    Value::Object(out)
}

/// My number and my hidden id, the way mentions write them.
fn my_users(core: &Core) -> Vec<String> {
    core.wa.my_ids().iter().filter_map(|j| j.split(['@', ':']).next()).filter(|u| !u.is_empty()).map(str::to_string).collect()
}

/// Whether a new message deserves a notification, by the same rules as the app's own.
pub fn worth_telling(core: &Core, m: &Message) -> bool {
    let cfg = core.cfg();
    if m.from_me || m.kind == "system" || m.kind == "reaction" || now() - m.ts > 90 || m.chat_jid == "status@broadcast" || m.chat_jid.ends_with("@newsletter") {
        return false;
    }
    let c = core.store.get_chat(&m.chat_jid).ok().flatten();
    if c.is_some_and(|c| c.is_muted() || c.archived || c.locked) || (m.chat_jid.ends_with("@g.us") && !cfg.notify_groups) {
        return false;
    }
    if !cfg.highlight_chats.contains(&m.chat_jid) {
        return true;
    }
    // "Highlights": a mention of you, an answer to you, or someone from your contacts
    let me = my_users(core);
    me.iter().any(|u| m.text.contains(&format!("@{u}")) || m.quoted_sender.split(['@', ':']).next() == Some(u))
        || (!m.quoted_id.is_empty() && core.store.find_message(&m.chat_jid, &m.quoted_id).ok().flatten().is_some_and(|q| q.from_me))
        || core.store.is_saved_contact(&m.sender)
}

/// What the list of chats marks: who mentioned you, who reacted, the board, running flows.
pub struct Marks {
    mentions: HashSet<String>,
    reacted: HashMap<String, String>,
    stages: HashMap<String, String>,
    notes: HashSet<String>,
    flows: HashSet<String>,
}

impl Marks {
    pub fn read(core: &Core) -> Self {
        let d = core.desk.get();
        Self {
            mentions: core.store.mention_chats(&my_users(core)).unwrap_or_default().into_iter().collect(),
            reacted: core.store.reacted_chats().unwrap_or_default().into_iter().collect(),
            stages: d.cards.iter().filter(|(_, c)| !c.stage.is_empty()).map(|(j, c)| (j.clone(), c.stage.clone())).collect(),
            notes: d.cards.iter().filter(|(_, c)| !c.note.trim().is_empty()).map(|(j, _)| j.clone()).collect(),
            flows: core.runs.get().runs.keys().cloned().collect(),
        }
    }

    pub fn put(&self, v: &mut Value) {
        let Some(j) = v["jid"].as_str().map(str::to_string) else { return };
        if self.mentions.contains(&j) {
            v["mention"] = json!(true);
        }
        if let Some(e) = self.reacted.get(&j) {
            v["reacted"] = json!(e);
        }
        if let Some(s) = self.stages.get(&j) {
            v["stage"] = json!(s);
        }
        if self.notes.contains(&j) {
            v["note"] = json!(true);
        }
        if self.flows.contains(&j) {
            v["flow"] = json!(true);
        }
    }
}

/// Who each browser follows the presence of: opening another chat lets the last ones go.
static FOLLOWING: Mutex<Option<HashMap<String, Arc<tokio::sync::Notify>>>> = Mutex::new(None);

pub fn unfollow(session: &str) {
    if let Some(n) = FOLLOWING.lock().unwrap_or_else(|p| p.into_inner()).as_mut().and_then(|f| f.remove(session)) {
        n.notify_waiters();
        n.notify_one();
    }
}

/// The last links that were looked at, so sending one doesn't fetch it again.
static PREVIEWS: Mutex<Vec<(String, crate::more::LinkPreview)>> = Mutex::new(Vec::new());

async fn preview(text: &str) -> Option<crate::more::LinkPreview> {
    let link = crate::more::first_link(text)?;
    let known = |l: &str| PREVIEWS.lock().unwrap_or_else(|p| p.into_inner()).iter().find(|(u, _)| u == l).map(|(_, p)| p.clone());
    if let Some(p) = known(&link) {
        return Some(p);
    }
    let l = link.clone();
    let p = tokio::task::spawn_blocking(move || crate::more::fetch_preview(&l)).await.ok()?.ok()?;
    let mut all = PREVIEWS.lock().unwrap_or_else(|p| p.into_inner());
    if all.len() > 20 {
        all.remove(0);
    }
    all.push((link, p.clone()));
    Some(p)
}

/// The fingerprint of a sticker or a GIF, so the same one is offered once.
fn sha_of(m: &Message) -> Vec<u8> {
    let raw = crate::wa::decode_raw(m);
    let b = raw.as_ref().map(|r| r.get_base_message());
    let sha = b.and_then(|b| b.sticker_message.as_option().and_then(|s| s.file_sha256.clone()).or_else(|| b.video_message.as_option().and_then(|v| v.file_sha256.clone())));
    sha.unwrap_or_else(|| m.id.clone().into_bytes())
}

fn is_gif(m: &Message) -> bool {
    crate::wa::decode_raw(m).is_some_and(|r| r.get_base_message().video_message.as_option().is_some_and(|v| v.gif_playback == Some(true)))
}

/// A file a flow or a quick reply sends: one that was uploaded here, or one it already had. A
/// path typed by hand would let the page read any file of this computer.
fn file_ok(path: &str, had: &HashSet<String>) -> Result<()> {
    if path.is_empty() || path.starts_with("kestrel-file:") || had.contains(path) {
        return Ok(());
    }
    bail!("choose the file again")
}

fn files_in(steps: &[Step]) -> HashSet<String> {
    let mut out = HashSet::new();
    crate::flows::walk(steps, &mut |s| {
        if let Kind::File { path, .. } = &s.kind {
            out.insert(path.clone());
        }
    });
    out
}

/// A flow as the page edits it, with ids as text.
fn flow_out(f: &Flow) -> Value {
    fn go(v: &mut Value) {
        match v {
            Value::Array(a) => a.iter_mut().for_each(go),
            Value::Object(o) => {
                // "to" is a block in "jump", but an hour in the opening hours
                let hours = o.get("do").is_some_and(|d| d == "hours");
                for k in ["id", "flow", "to"] {
                    if let Some(x) = o.get_mut(k).filter(|x| x.is_u64() && !(hours && k == "to")) {
                        *x = json!(x.to_string());
                    }
                }
                o.values_mut().for_each(go);
            }
            _ => {}
        }
    }
    let mut v = json!(f);
    go(&mut v);
    v
}

fn flow_in(v: &Value) -> Result<Flow> {
    fn go(v: &mut Value) {
        match v {
            Value::Array(a) => a.iter_mut().for_each(go),
            Value::Object(o) => {
                for k in ["id", "flow", "to"] {
                    if let Some(x) = o.get_mut(k).filter(|x| x.is_string()) {
                        *x = json!(id_in(x).unwrap_or(0));
                    }
                }
                o.values_mut().for_each(go);
            }
            _ => {}
        }
    }
    let mut v = v.clone();
    go(&mut v);
    let f: Flow = serde_json::from_value(v).map_err(|e| anyhow!("that isn't a flow: {e}"))?;
    if !matches!(f.scope.as_str(), "private" | "all" | "chats") {
        bail!("unknown scope");
    }
    Ok(f)
}

fn problems(f: &Flow) -> Value {
    json!(f.problems().iter().map(|(i, t)| json!([i.to_string(), t])).collect::<Vec<_>>())
}

/// One line of the "Try it" conversation, and what the block gets back.
fn sim_line(a: Act) -> (Value, Got) {
    let info = |what: &str, text: String| (json!({"k": "info", "what": what, "text": text}), Got::Nothing);
    match a {
        Act::Say(t) => (json!({"k": "mine", "text": t}), Got::Nothing),
        Act::Choose(b) => (json!({"k": "box", "box": b}), Got::Nothing),
        Act::File { path, caption } => info("file", format!("{} {caption}", crate::sync::safe_name(&path))),
        Act::Claude(_) => info("claude", String::new()),
        Act::List { list, on } => info(if on { "list_on" } else { "list_off" }, list),
        Act::Stage(t) => info("stage", t),
        Act::Note(t) => info("note", t),
        Act::Remind { minutes, text, .. } => (json!({"k": "info", "what": "remind", "text": text, "minutes": minutes}), Got::Nothing),
        Act::Notify(t) => info("notify", t),
        Act::React(e) => info("react", e),
        Act::Read => info("read", String::new()),
        Act::Http { url, .. } => (json!({"k": "info", "what": "http", "text": url}), Got::Text("…".into())),
        Act::Save(k, v) => (json!({"k": "info", "what": "save", "text": format!("{{{k}}} = {v}")}), Got::Text(v)),
        Act::Flow(_) => info("flow", String::new()),
        Act::HandOver(t) => info("hand_over", t),
    }
}

/// One turn of a flow that only pretends: nothing is sent and nothing is kept. The page holds
/// the state between turns.
fn try_flow(core: &Core, a: &Value) -> Result<Value> {
    let f = flow_in(&a["flow"])?;
    let mut env = Env { name: s(a, "name").to_string(), hebrew: core.cfg().language == "he", saved: true, ..Env::at_now() };
    env.now = a["now"].as_i64().unwrap_or(0);
    let mut lines: Vec<Value> = Vec::new();
    let mut over = false;
    let mut run: Run = match a["run"].as_str() {
        Some(r) => serde_json::from_str(r)?,
        None => {
            let mut r = Run::new(&f, "try", 0);
            match &f.trigger {
                Trigger::MissedCall => lines.push(json!({"k": "info", "what": "missed", "text": ""})),
                Trigger::Manual => lines.push(json!({"k": "info", "what": "manual", "text": ""})),
                t => {
                    let first = match t {
                        Trigger::Keywords { words } => words.iter().find(|w| !w.trim().is_empty()).cloned().unwrap_or_default(),
                        _ => if env.hebrew { "היי!" } else { "Hi!" }.to_string(),
                    };
                    lines.push(json!({"k": "theirs", "text": first}));
                    r.heard = first;
                }
            }
            r
        }
    };
    let mut goes = true;
    if let Some(t) = a["say"].as_str() {
        lines.push(json!({"k": "theirs", "text": t}));
        if run.state == State::Asked {
            match run.hear(&f, t, &env) {
                Some(Act::Say(t)) => {
                    lines.push(json!({"k": "mine", "text": t}));
                    goes = false;
                }
                Some(a) => lines.push(sim_line(a).0),
                None => {}
            }
        } else if run.ends_on_reply(&f) {
            run.at = None;
            over = true;
            goes = false;
            lines.push(json!({"k": "info", "what": "answered", "text": ""}));
        } else {
            run.heard = t.to_string();
            goes = false;
        }
    }
    if on(a, "skip") {
        if let State::Until(t) = run.state {
            env.now = t;
        }
    }
    let mut waits = if run.state == State::Asked { "reply" } else { "time" };
    while goes && lines.len() < 200 {
        match run.tick(&f, &env) {
            Tick::Do(a) => {
                let (line, got) = sim_line(a);
                lines.push(line);
                run.done(&f, got);
            }
            Tick::Until(t) => {
                lines.push(json!({"k": "info", "what": "waits", "text": "", "minutes": (t - env.now) / 60}));
                waits = "time";
                break;
            }
            Tick::Reply => {
                waits = "reply";
                break;
            }
            Tick::Done => {
                over = true;
                lines.push(json!({"k": "info", "what": "over", "text": ""}));
                break;
            }
        }
    }
    Ok(json!({"run": serde_json::to_string(&run)?, "now": env.now, "lines": lines, "waits": if over { "" } else { waits }, "over": over}))
}

fn desk_changed(core: &Core) -> Value {
    core.emit(AppEvent::ChatsChanged);
    done()
}

/// Channels as WhatsApp has them now, or as they were last time when it doesn't answer.
async fn channels(core: &Core) -> Vec<Value> {
    let known = |j: &str| core.store.get_chat(j).ok().flatten();
    let mut out: Vec<Value> = match core.wa.channels_full(core).await {
        Ok(v) => v.iter().map(|c| channel(c)).collect(),
        Err(_) => core.store.channel_chats().unwrap_or_default().into_iter().map(|(jid, name, muted)| json!({"jid": jid, "name": name, "muted": muted, "role": "subscriber", "old": true})).collect(),
    };
    for c in &mut out {
        if let Some(k) = known(c["jid"].as_str().unwrap_or("")) {
            c["ts"] = json!(k.last_ts);
            c["last"] = json!(k.last_preview);
            c["unread"] = json!(k.unread);
        }
    }
    out
}

fn channel(c: &crate::features::Channel) -> Value {
    json!({
        "jid": c.jid, "name": c.name, "description": c.description, "followers": c.followers, "many": crate::chan::compact(c.followers), "verified": c.verified, "muted": c.muted,
        "role": c.role, "admin": c.is_admin(), "link": c.link(), "created": c.created,
    })
}

/// Someone's status updates of the last day, one entry per person, yours first.
fn statuses(core: &Core) -> Result<Value> {
    let seen = core.store.viewed_statuses()?;
    let muted = core.store.status_muted_jids()?;
    let mut order: Vec<String> = Vec::new();
    let mut by: HashMap<String, Vec<Value>> = HashMap::new();
    for m in core.store.statuses()? {
        let key = if m.from_me { "me".to_string() } else { core.canon(&m.sender) };
        let mut v = show(core, &m);
        v["seen"] = json!(m.from_me || seen.contains(&m.id));
        if let Some(c) = crate::wa::decode_raw(&m).and_then(|r| r.get_base_message().extended_text_message.as_option().and_then(|e| e.background_argb)) {
            v["color"] = json!(format!("#{:06x}", c & 0xFF_FFFF));
        }
        if m.from_me {
            let by = core.store.receipts("status@broadcast", &m.id).unwrap_or_default();
            v["views"] = json!(by.iter().filter(|r| r.status >= 3).map(|r| json!({"who": who(core, &r.who), "ts": r.ts})).collect::<Vec<_>>());
        }
        if !by.contains_key(&key) {
            order.push(key.clone());
        }
        by.entry(key).or_default().push(v);
    }
    let mut out: Vec<Value> = order
        .into_iter()
        .map(|j| {
            let items = by.remove(&j).unwrap_or_default();
            json!({"mine": j == "me", "who": if j == "me" { Value::Null } else { who(core, &j) }, "jid": j, "muted": muted.contains(&j), "items": items})
        })
        .collect();
    out.sort_by_key(|p| std::cmp::Reverse(p["items"].as_array().and_then(|a| a.last()).and_then(|m| m["ts"].as_i64())));
    Ok(json!(out))
}

/// Everything about one chat for its side panel.
async fn info(core: &Core, jid: &str) -> Result<Value> {
    let c = core.store.get_chat(jid)?.unwrap_or_else(|| crate::store::Chat { jid: jid.to_string(), name: core.display_name(jid), ..Default::default() });
    let cfg = core.cfg();
    let mut v = json!({
        "ephemeral": c.ephemeral, "muted_until": c.muted_until, "locked": c.locked, "highlight": cfg.highlight_chats.iter().any(|j| j == jid),
        "saved": core.store.is_saved_contact(jid), "card": core.desk.get().card(jid),
        "away_ai": cfg.automations.iter().any(|r| r.enabled && r.scope == "chats" && r.action == "ai" && r.chats.len() == 1 && r.chats[0] == jid),
        "chat": show_chat(core, c),
    });
    if jid.ends_with("@g.us") {
        match core.wa.group_info(core, jid).await {
            Ok(g) => {
                let mine = core.wa.my_ids();
                let people: Vec<Value> = g
                    .participants
                    .iter()
                    .map(|p| {
                        let mut v = who(core, &p.jid);
                        v["admin"] = json!(p.admin);
                        v["label"] = json!(p.label);
                        v["me"] = json!(mine.contains(&p.jid) || mine.contains(&core.canon(&p.jid)));
                        v
                    })
                    .collect();
                v["group"] = json!({
                    "description": g.description, "created": g.created, "creator": if g.creator.is_empty() { Value::Null } else { who(core, &g.creator) }, "announce": g.announce, "locked": g.locked,
                    "approval": g.approval, "ephemeral": g.ephemeral, "admin": g.i_am_admin, "community": g.is_community, "members_can_add": g.members_can_add, "link_admins_only": g.link_admins_only,
                    "limit": g.limit_sharing, "reports": g.admin_reports, "people": people,
                });
            }
            Err(e) => v["error"] = json!(e.to_string()),
        }
    } else if !jid.ends_with("@newsletter") {
        v["about"] = json!(core.wa.about(core, jid).await);
    }
    Ok(v)
}

/// Claude, when you ask for it.
async fn claude(core: &Core, a: &Value) -> Result<Value> {
    let lang = core.cfg().language;
    let what = need(a, "what")?;
    Ok(match what {
        "test" => {
            crate::ai::complete(core, "Reply with the single word OK.", "ping".into(), 50).await?;
            done()
        }
        "rewrite" => json!({"text": crate::ai::rewrite(core, need(a, "text")?, s(a, "how")).await?}),
        "translate" => json!({"text": crate::ai::translate(core, &message(core, a)?.text, &lang).await?}),
        _ => {
            let jid = chat(core, a, "chat")?;
            let name = core.display_name(&jid);
            match what {
                "suggest" => json!({"replies": crate::ai::suggest_replies(core, &name, core.store.messages(&jid, 30, None)?).await?}),
                "summary" | "catchup" => {
                    let many = if what == "summary" { 300 } else { n(a, "unread", 0).clamp(1, 300) as usize + 10 };
                    json!({"text": crate::ai::summarize(core, &name, core.store.messages(&jid, many, None)?, &lang).await?})
                }
                other => bail!("unknown request '{other}'"),
            }
        }
    })
}

fn folder_size(dir: &std::path::Path) -> (u64, u64) {
    let mut out = (0, 0);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match e.metadata() {
            Ok(m) if m.is_dir() => {
                let x = folder_size(&e.path());
                out = (out.0 + x.0, out.1 + x.1);
            }
            Ok(m) => out = (out.0 + m.len(), out.1 + 1),
            _ => {}
        }
    }
    out
}

pub async fn ask(core: &Arc<Core>, session: &str, name: &str, a: &Value) -> Result<Value> {
    let hidden = locked(core)?;
    let shown = |j: &str| !hidden.contains(j);
    let named = |j: &str| {
        let mut v = who(core, j);
        v["chat"] = json!(core.display_name(j));
        v
    };
    Ok(match name {
        // ------------------------------------------------ the list of chats
        "marks" => {
            let cfg = core.cfg();
            let lists = core.wa.lists(core).await.unwrap_or_default();
            json!({
                "lists": lists.iter().map(|l| json!({"id": l.id, "name": l.name, "chats": l.chats.iter().filter(|c| shown(c)).collect::<Vec<_>>()})).collect::<Vec<_>>(),
                "calls": core.store.missed_calls_since(cfg.calls_seen)?, "statuses": core.store.new_statuses_since(cfg.status_seen)?, "channels": core.store.unread_channels()?,
                "archived": core.store.list_chats_ext("", false, false, Some(true), 3000)?.iter().filter(|c| !c.locked).count(), "locked": !hidden.is_empty(),
                "due": core.desk.get().reminders.iter().filter(|r| shown(&r.chat) && (r.due || r.at <= now())).count(),
            })
        }
        "list_new" => {
            let chats = list(a, "chats").iter().map(|c| open_chat(core, c)).collect::<Result<Vec<_>>>()?;
            json!({"id": core.wa.create_list(core, need(a, "name")?, &chats).await?})
        }
        "list_rename" => {
            core.wa.rename_list(need(a, "id")?, need(a, "name")?).await?;
            desk_changed(core)
        }
        "list_delete" => {
            core.wa.delete_list(need(a, "id")?).await?;
            desk_changed(core)
        }
        "list_set" => {
            core.wa.set_in_list(core, need(a, "id")?, &chat(core, a, "chat")?, on(a, "on")).await?;
            done()
        }
        "people" => {
            let v = core.store.people(s(a, "q"), n(a, "limit", 60).min(2000) as usize)?;
            json!(v.iter().filter(|c| shown(&c.jid)).map(|c| who(core, &c.jid)).collect::<Vec<_>>())
        }
        "seen" => {
            match need(a, "what")? {
                "calls" => core.update_config(|c| c.calls_seen = now()),
                "status" => core.update_config(|c| c.status_seen = now()),
                "reaction" => core.store.set_reacted(&chat(core, a, "chat")?, "")?,
                other => bail!("unknown '{other}'"),
            }
            done()
        }
        "read_all" => {
            for c in core.store.list_chats_ext("", true, false, None, 3000)?.into_iter().filter(|c| !c.locked) {
                core.mark_read(Actor::Human, &c.jid).await?;
            }
            done()
        }
        "lock" => {
            core.wa.lock_chat(core, &chat(core, a, "chat")?, on(a, "on")).await?;
            desk_changed(core)
        }
        "report" => {
            core.wa.report(core, &chat(core, a, "chat")?, on(a, "block")).await?;
            desk_changed(core)
        }

        // ------------------------------------------------ one chat
        "info" => info(core, &chat(core, a, "chat")?).await?,
        "common" => {
            let v = core.wa.groups_in_common(core, &chat(core, a, "chat")?).await?;
            json!(v.into_iter().filter(|(j, _)| shown(j)).map(|(j, name)| json!({"jid": j, "name": name})).collect::<Vec<_>>())
        }
        "files" => {
            let jid = chat(core, a, "chat")?;
            let many = n(a, "limit", 120).min(1000) as usize;
            let v = match need(a, "what")? {
                "media" => core.store.media_in_chat(&jid, &["image", "video"], many)?,
                "docs" => core.store.media_in_chat(&jid, &["document"], many)?,
                "audio" => core.store.media_in_chat(&jid, &["audio"], many)?,
                "links" => core.store.links_in_chat(&jid, many)?,
                "starred" => core.store.starred_in(&jid, many)?,
                other => bail!("unknown '{other}'"),
            };
            json!(v.iter().map(|m| show(core, m)).collect::<Vec<_>>())
        }
        "follow" => {
            unfollow(session);
            let jid = chat(core, a, "chat")?;
            if jid.ends_with("@g.us") {
                let stop = Arc::new(tokio::sync::Notify::new());
                FOLLOWING.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert_default().insert(session.to_string(), stop.clone());
                let c = core.clone();
                core.rt.spawn(async move {
                    if let Ok(g) = c.wa.group_info(&c, &jid).await {
                        let people: Vec<String> = g.participants.into_iter().map(|p| p.jid).take(200).collect();
                        c.wa.follow_presence(&people, &stop).await;
                    }
                });
            } else {
                core.wa.watch_presence(&jid).await?;
                let c = core.clone();
                core.rt.spawn(async move { c.wa.recheck_ticks(&c, &jid).await });
            }
            done()
        }
        "receipts" => {
            let m = message(core, a)?;
            let v = core.store.receipts(&m.chat_jid, &m.id)?;
            json!(v.iter().map(|r| json!({"who": who(core, &r.who), "status": r.status, "ts": r.ts})).collect::<Vec<_>>())
        }
        "played" => {
            let m = message(core, a)?;
            core.mark_played(&m.chat_jid, &m.id).await?;
            done()
        }
        "pin_for" => {
            let m = message(core, a)?;
            let days = n(a, "days", 7) as u32;
            core.wa.pin_for(&m, days).await?;
            core.store.set_pinned_msg(&m.chat_jid, if days == 0 { "" } else { &m.id })?;
            desk_changed(core)
        }

        // ------------------------------------------------ writing
        "send" => {
            let to = chat(core, a, "to")?;
            let text = need(a, "text")?;
            let tags = list(a, "mentions");
            if a["reply"].is_object() {
                let q = message(core, &a["reply"])?;
                return Ok(json!({"id": core.answer(&to, &q, text, &tags).await?}));
            }
            if !tags.is_empty() {
                let id = core.wa.send_with_mentions(core, &to, text, &tags).await?;
                core.audit(&Actor::Human, "send", &format!("to {}: {}", core.display_name(&to), crate::core::clip(text)));
                return Ok(json!({"id": id}));
            }
            if on(a, "preview") {
                if let Some(p) = preview(text).await.filter(|p| !p.title.is_empty()) {
                    let id = core.wa.send_text_preview(core, &to, text, &p).await?;
                    core.audit(&Actor::Human, "send", &format!("to {}: {}", core.display_name(&to), crate::core::clip(text)));
                    return Ok(json!({"id": id}));
                }
            }
            json!(core.send_text(Actor::Human, &to, text).await?)
        }
        "preview" => match preview(need(a, "text")?).await {
            Some(p) if !p.title.is_empty() => json!({"url": p.url, "title": p.title, "description": p.description, "thumb": if p.thumb.is_empty() { String::new() } else { base64(&p.thumb) }}),
            _ => Value::Null,
        },
        "recent" => {
            let gifs = s(a, "kind") == "gif";
            let mut seen = HashSet::new();
            let v = core.store.recent_kind(if gifs { "video" } else { "sticker" }, 600)?;
            let v: Vec<Value> = v.iter().filter(|m| shown(&m.chat_jid) && (!gifs || is_gif(m)) && seen.insert(sha_of(m))).take(60).map(|m| show(core, m)).collect();
            json!(v)
        }
        "again" => {
            let m = message(core, a)?;
            let to = chat(core, a, "to")?;
            let q = if a["reply"].is_object() { Some(message(core, &a["reply"])?) } else { None };
            json!({"id": core.wa.send_again(core, &to, &m, q.as_ref()).await?})
        }
        "call_link" => json!({"link": crate::calls::create_link(core, on(a, "video")).await?}),
        "report_admins" => {
            core.wa.report_to_admins(&message(core, a)?).await?;
            done()
        }
        "quick_send" => {
            let jid = chat(core, a, "chat")?;
            let i = id(a)?;
            let q = core.desk.get().quick.iter().find(|q| q.id == i).cloned().ok_or_else(|| anyhow!("this quick reply was deleted"))?;
            let text = crate::desk::fill(&q.text, core, &jid);
            if q.file.is_empty() {
                core.send_text(Actor::Human, &jid, &text).await?;
            } else {
                core.send_file_opts(Actor::Human, &jid, &crate::sync::file(&q.file), &text, crate::wa::SendOpts::default()).await?;
            }
            core.desk.change(|d| d.quick.iter_mut().filter(|q| q.id == i).for_each(|q| q.used += 1));
            done()
        }
        "quick_used" => {
            let i = id(a)?;
            core.desk.change(|d| d.quick.iter_mut().filter(|q| q.id == i).for_each(|q| q.used += 1));
            done()
        }

        // ------------------------------------------------ groups
        "group_label" => {
            core.wa.set_my_label(core, &chat(core, a, "chat")?, s(a, "label")).await?;
            done()
        }
        "group_reported" => {
            let jid = chat(core, a, "chat")?;
            let v = core.wa.reported_messages(core, &jid).await?;
            json!(v.iter().map(|r| {
                let m = core.store.find_message(&jid, &r.message_id).ok().flatten();
                json!({"id": r.message_id, "by": r.by.iter().map(|j| who(core, j)).collect::<Vec<_>>(), "message": m.map(|m| show(core, &m))})
            }).collect::<Vec<_>>())
        }

        // ------------------------------------------------ status
        "statuses" => statuses(core)?,
        "status_seen" => {
            core.store.mark_status_viewed(need(a, "id")?)?;
            done()
        }
        "status_react" => {
            let m = core.message("status@broadcast", need(a, "id")?)?;
            core.wa.react_status(&m, s(a, "emoji")).await?;
            done()
        }
        "status_mute" => {
            core.wa.mute_status(core, need(a, "jid")?, on(a, "on")).await?;
            done()
        }
        "status_text" => {
            let color = u32::from_str_radix(s(a, "color").trim_start_matches('#'), 16).unwrap_or(0x1E_6E4F) & 0xFF_FFFF;
            core.wa.post_status(core, need(a, "text")?, 0xFF00_0000 | color).await?;
            core.audit(&Actor::Human, "post status", "");
            done()
        }
        "status_people" => match core.wa.status_privacy() {
            Some((mode, people)) => json!({"mode": mode, "people": people.iter().map(|j| who(core, &core.canon(j))).collect::<Vec<_>>()}),
            None => json!({"mode": 2, "people": [], "unknown": true}),
        },
        "status_people_set" => {
            core.wa.set_status_privacy(core, a["mode"].as_i64().unwrap_or(2) as i32, &list(a, "people")).await?;
            done()
        }

        // ------------------------------------------------ channels
        "channels" => json!(channels(core).await),
        "channel" => {
            let jid = need(a, "jid")?;
            let meta = core.wa.sync_channel(core, jid, n(a, "limit", 50).min(100) as u32).await?;
            json!(meta)
        }
        "channel_find" => {
            let c = core.wa.find_channel(need(a, "link")?).await?;
            channel(&c)
        }
        "channel_new" => json!({"jid": core.wa.create_channel(need(a, "name")?, s(a, "description")).await?}),
        "channel_mute" => {
            let jid = need(a, "jid")?;
            core.wa.mute_channel(jid, on(a, "on")).await?;
            core.store.set_muted(jid, if on(a, "on") { -1 } else { 0 })?;
            done()
        }
        "channel_followers" => json!(core.wa.channel_followers(core, need(a, "jid")?).await?),
        "channel_delete" => {
            core.wa.delete_channel(core, need(a, "jid")?).await?;
            core.audit(&Actor::Human, "delete channel", "");
            done()
        }

        // ------------------------------------------------ communities
        "communities" => {
            let mut v = json!(core.wa.communities().await?);
            for c in v.as_array_mut().into_iter().flatten() {
                let has = |j: &Value| j.as_str().is_some_and(|j| !hidden.contains(j));
                let keep: Vec<bool> = c["groups"].as_array().into_iter().flatten().map(|g| has(&g[0])).collect();
                for k in ["groups", "sizes", "joined"] {
                    if let Some(a) = c[k].as_array_mut() {
                        let mut i = 0;
                        a.retain(|_| {
                            i += 1;
                            keep.get(i - 1).copied().unwrap_or(true)
                        });
                    }
                }
            }
            v
        }
        "community_new" => json!({"jid": core.wa.create_community(core, need(a, "name")?, s(a, "description")).await?}),
        "community_add" => {
            core.wa.add_groups_to_community(need(a, "community")?, &list(a, "groups")).await?;
            done()
        }
        "community_members" => {
            let v = core.wa.community_members(core, need(a, "community")?).await?;
            json!(v.iter().map(|(j, _)| who(core, j)).collect::<Vec<_>>())
        }
        "community_exit" => json!({"left": core.wa.exit_community(need(a, "community")?).await?}),
        "community_off" => {
            core.wa.deactivate_community(need(a, "community")?).await?;
            core.audit(&Actor::Human, "deactivate community", "");
            done()
        }

        // ------------------------------------------------ calls and stars
        "calls" => {
            let v = core.store.calls(n(a, "limit", 300).min(1000) as usize)?;
            json!(v.iter().filter(|c| shown(&c.jid)).map(|c| json!({"id": c.id, "jid": c.jid, "who": named(&c.jid), "ts": c.ts, "missed": c.missed, "video": c.video, "me": c.from_me, "secs": c.secs})).collect::<Vec<_>>())
        }
        "calls_forget" => {
            let ids = list(a, "ids");
            if ids.is_empty() && !on(a, "all") {
                bail!("missing 'ids'");
            }
            core.store.delete_calls(&ids)?;
            desk_changed(core)
        }
        "starred" => {
            let v = core.store.starred(n(a, "limit", 300).min(2000) as usize)?;
            json!(v.iter().filter(|m| shown(&m.chat_jid)).map(|m| { let mut v = show(core, m); v["chat_name"] = json!(core.display_name(&m.chat_jid)); v }).collect::<Vec<_>>())
        }

        // ------------------------------------------------ you
        "me" => {
            let jid = core.wa.me().unwrap_or_default();
            let about = if jid.is_empty() { None } else { core.wa.about(core, &jid).await };
            json!({"jid": jid, "name": core.wa.my_name(), "about": about, "phone": crate::desk::phone_of(&jid)})
        }
        "about_set" => {
            let (text, emoji, secs) = (s(a, "text"), s(a, "emoji"), n(a, "secs", 0));
            if emoji.is_empty() && secs == 0 { core.wa.set_about(core, text).await? } else { core.wa.set_about_for(core, text, emoji, secs).await? }
            done()
        }
        "photo_remove" => {
            let jid = need(a, "jid")?;
            match jid {
                "me" => core.wa.remove_photo(core).await?,
                j if j.ends_with("@g.us") => core.wa.set_group_photo(core, &open_chat(core, j)?, None).await?,
                j if j.ends_with("@newsletter") => core.wa.set_channel_photo(core, j, None).await?,
                _ => bail!("that photo isn't yours to change"),
            }
            done()
        }
        "privacy" => json!(core.wa.privacy().await?),
        "privacy_set" => {
            core.wa.set_privacy(need(a, "what")?, need(a, "value")?).await?;
            done()
        }
        "blocked" => {
            let _ = core.wa.refresh_blocklist(core).await;
            json!(core.store.blocked()?.iter().filter(|c| !c.locked).map(|c| who(core, &c.jid)).collect::<Vec<_>>())
        }
        "resync" => {
            core.wa.resync_all(core).await?;
            desk_changed(core)
        }
        "keep_archived" => {
            core.wa.set_keep_archived(on(a, "on")).await?;
            done()
        }
        "options" => options(core),
        "option" => {
            let k = need(a, "key")?;
            if !OPTIONS.contains(&k) {
                bail!("the page can't change '{k}'");
            }
            let mut all = json!(core.cfg());
            all[k] = a["value"].clone();
            // a value of the wrong kind stops here
            let next: crate::core::Config = serde_json::from_value(all).map_err(|_| anyhow!("that value doesn't fit '{k}'"))?;
            if k == "ai_model" && !crate::ai::MODELS.iter().any(|m| m.0 == next.ai_model) {
                bail!("unknown model");
            }
            core.update_config(|c| *c = next);
            if k == "link_previews" {
                // the phone follows, when it can be reached
                let _ = core.wa.set_link_previews(on(a, "value")).await;
            }
            done()
        }
        "highlight" => {
            let jid = chat(core, a, "chat")?;
            core.update_config(|c| {
                c.highlight_chats.retain(|j| *j != jid);
                if on(a, "on") {
                    c.highlight_chats.push(jid);
                }
            });
            done()
        }
        "storage" => {
            let dir = core.data_dir.join("media");
            let (bytes, files) = tokio::task::spawn_blocking(move || folder_size(&dir)).await?;
            let (chats, messages, _) = core.store.stats()?;
            json!({"bytes": bytes, "files": files, "chats": chats, "messages": messages})
        }

        // ------------------------------------------------ Claude and automations
        "ai" => claude(core, a).await?,
        "rule_save" => {
            let mut v = a["rule"].clone();
            v["id"] = json!(id_in(&v["id"]).unwrap_or(0));
            let mut r: crate::automation::Rule = serde_json::from_value(v)?;
            if r.text.trim().is_empty() {
                bail!("write what it should answer");
            }
            r.chats = r.chats.iter().map(|c| open_chat(core, c)).collect::<Result<_>>()?;
            // locked chats it works in weren't shown, so they stay as they were
            for c in core.cfg().automations.iter().filter(|o| o.id == r.id).flat_map(|o| o.chats.iter()) {
                if hidden.contains(c) && !r.chats.contains(c) {
                    r.chats.push(c.clone());
                }
            }
            if r.scope == "chats" && r.chats.is_empty() {
                bail!("choose the chats it works in");
            }
            r.keywords = r.keywords.iter().map(|k| k.trim().to_string()).filter(|k| !k.is_empty()).collect();
            r.from_hour = r.from_hour.min(23);
            r.to_hour = r.to_hour.min(24);
            if r.id == 0 {
                r.id = crate::automation::next_id();
            }
            let i = r.id;
            core.update_config(|c| match c.automations.iter_mut().find(|x| x.id == i) {
                Some(x) => *x = r,
                None => c.automations.push(r),
            });
            core.emit(AppEvent::ChatsChanged);
            json!({"id": i.to_string()})
        }
        "rule_delete" => {
            let i = id(a)?;
            core.update_config(|c| c.automations.retain(|r| r.id != i));
            desk_changed(core)
        }
        "quick_save" => {
            let i = id_in(&a["id"]).unwrap_or(0);
            let old = core.desk.get().quick.iter().find(|q| q.id == i).cloned().unwrap_or_default();
            let q = crate::desk::QuickReply { id: i, shortcut: need(a, "shortcut")?.to_string(), text: a["text"].as_str().unwrap_or("").to_string(), file: s(a, "file").to_string(), used: old.used };
            file_ok(&q.file, &HashSet::from([old.file]))?;
            if q.text.trim().is_empty() && q.file.is_empty() {
                bail!("write the answer first");
            }
            let short = crate::desk::shortcut(&q.shortcut);
            if core.desk.get().quick.iter().any(|x| x.id != i && x.shortcut == short) {
                bail!("/{short} is already used");
            }
            let i = core.desk.change(|d| d.add_quick(q));
            core.emit(AppEvent::ChatsChanged);
            json!({"id": i.to_string()})
        }
        "quick_delete" => {
            let i = id(a)?;
            core.desk.change(|d| d.quick.retain(|q| q.id != i));
            desk_changed(core)
        }
        "box_save" => {
            let mut v = a["box"].clone();
            v["id"] = json!(id_in(&v["id"]).unwrap_or(0));
            let b: crate::desk::BoxMsg = serde_json::from_value(v)?;
            if let Some(p) = b.problem() {
                bail!("{p}");
            }
            let i = core.desk.change(|d| d.add_box(b));
            core.emit(AppEvent::ChatsChanged);
            json!({"id": i.to_string()})
        }
        "box_delete" => {
            let i = id(a)?;
            core.desk.change(|d| d.boxes.retain(|b| b.id != i));
            desk_changed(core)
        }

        // ------------------------------------------------ the board
        "board" => {
            let d = core.desk.get().clone();
            let cards: Vec<Value> = d
                .cards
                .iter()
                .filter(|(j, c)| shown(j) && !c.stage.is_empty())
                .map(|(j, c)| {
                    let k = core.store.get_chat(j).ok().flatten().unwrap_or_else(|| crate::store::Chat { jid: j.clone(), name: core.display_name(j), ..Default::default() });
                    json!({"chat": show_chat(core, k), "stage": c.stage, "since": c.since, "note": c.note, "facts": c.facts})
                })
                .collect();
            json!({"stages": d.stages, "cards": cards})
        }
        "stage_new" => {
            let name = need(a, "name")?.to_string();
            core.desk.change(|d| if !d.stages.contains(&name) { d.stages.push(name) });
            desk_changed(core)
        }
        "stage_rename" => {
            let (from, to) = (need(a, "from")?, need(a, "to")?);
            core.desk.change(|d| d.rename_stage(from, to));
            desk_changed(core)
        }
        "stage_delete" => {
            let name = need(a, "name")?;
            core.desk.change(|d| d.remove_stage(name));
            desk_changed(core)
        }
        "fact_delete" => {
            let jid = chat(core, a, "chat")?;
            core.desk.change(|d| d.edit_card(&jid, |c| { c.facts.remove(a["key"].as_str().unwrap_or("")); }));
            desk_changed(core)
        }
        "remind_later" => {
            let i = id(a)?;
            let at = now() + n(a, "minutes", 60).clamp(1, 60 * 24 * 365) as i64 * 60;
            core.desk.change(|d| d.reminders.iter_mut().filter(|r| r.id == i).for_each(|r| (r.at, r.due) = (at, false)));
            desk_changed(core)
        }

        // ------------------------------------------------ flows
        "flow" => {
            let f = core.flows.get().get(id(a)?).cloned().ok_or_else(|| anyhow!("this flow was deleted"))?;
            let chats: Vec<&String> = f.chats.iter().filter(|c| shown(c)).collect();
            let mut v = flow_out(&f);
            v["chats"] = json!(chats);
            json!({"flow": v, "problems": problems(&f), "answers": f.answers(), "chats": chats.iter().map(|c| json!({"jid": c, "name": core.display_name(c)})).collect::<Vec<_>>()})
        }
        "flow_check" => {
            let f = flow_in(&a["flow"])?;
            json!({"problems": problems(&f), "answers": f.answers()})
        }
        "flow_try" => try_flow(core, a)?,
        "flow_save" => {
            let mut f = flow_in(&a["flow"])?;
            if f.name.trim().is_empty() {
                bail!("the flow needs a name");
            }
            let old = core.flows.get().get(f.id).cloned();
            let had = old.as_ref().map(|o| files_in(&o.steps)).unwrap_or_default();
            files_in(&f.steps).iter().try_for_each(|p| file_ok(p, &had))?;
            for c in &mut f.chats {
                *c = open_chat(core, c)?;
            }
            for c in old.iter().flat_map(|o| o.chats.iter()) {
                if hidden.contains(c) && !f.chats.contains(c) {
                    f.chats.push(c.clone());
                }
            }
            if f.id != 0 && old.is_none() {
                f.id = 0;
            }
            f.fix_ids();
            // one that can't run stays off
            f.enabled &= f.problems().is_empty();
            if old.is_some_and(|o| o.steps != f.steps) {
                // chats in the middle of the old one would land on the wrong blocks
                core.runs.change(|r| r.runs.retain(|_, x| x.flow != f.id));
            }
            let (name, on, wrong) = (f.name.clone(), f.enabled, problems(&f));
            let i = core.flows.change(|d| d.put(f));
            core.audit(&Actor::Human, "save flow", &name);
            core.emit(AppEvent::ChatsChanged);
            json!({"id": i.to_string(), "enabled": on, "problems": wrong})
        }
        other => bail!("the page can't do '{other}'"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flow() -> Flow {
        let mut f: Flow = serde_json::from_value(json!({"id": 1_770_000_000_123u64, "name": "x", "trigger": {"on": "keywords", "words": ["price"]}, "steps": [
            {"do": "hours", "from": 9, "to": 18, "days": [0], "open": [{"do": "stop"}], "closed": [{"do": "hours", "from": 1, "to": 5}]},
            {"do": "menu", "title": "Pick", "ways": [{"text": "A", "steps": [{"do": "message", "text": "You chose A"}]}, {"text": "B"}], "again": "One of them, please"},
            {"do": "wait", "minutes": 60, "stop_if_reply": true},
            {"do": "run_flow", "flow": 1_770_000_000_999u64},
            {"do": "jump", "to": 2}
        ]})).unwrap();
        f.fix_ids();
        f
    }

    /// What the page gets and sends back is the same flow, and hours stay hours.
    #[test]
    fn a_flow_survives_the_page() {
        let f = flow();
        let v = flow_out(&f);
        assert_eq!(v["id"], "1770000000123");
        assert_eq!(v["steps"][0]["to"], 18);
        assert_eq!(v["steps"][0]["closed"][0]["to"], 5);
        assert_eq!(v["steps"][3]["flow"], "1770000000999");
        assert_eq!(v["steps"][4]["to"], "2");
        assert!(v["steps"][1]["ways"][0]["steps"][0]["id"].is_string());
        assert_eq!(flow_in(&v).unwrap(), f);
    }

    #[test]
    fn only_files_that_were_given_to_kestrel() {
        let had = HashSet::from(["C:\\prices.pdf".to_string()]);
        assert!(file_ok("", &had).is_ok() && file_ok("C:\\prices.pdf", &had).is_ok() && file_ok(&format!("kestrel-file:{}/a.pdf", "a".repeat(64)), &had).is_ok());
        assert!(file_ok("C:\\Windows\\win.ini", &had).is_err() && file_ok("/etc/passwd", &had).is_err());
    }
}
