//! Your always-on server, seen from this PC.
//!
//! The server is a Kestrel of its own, linked to your WhatsApp as another device. This PC signs
//! in to it like a browser would and keeps both the same (`sync.rs`). Flows, auto-replies and
//! scheduled messages run in one of the two at a time: you hand them over, and can take them
//! back. If the server doesn't answer, this PC says so and never starts answering by itself:
//! the server may be fine and only the connection to it broken, and then people would get
//! everything twice.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};

use crate::core::{AppEvent, Core, FAR, PendingSend};
use crate::sync::{Link, gather, merge, rev};

/// What the page about the server shows.
#[derive(Debug, Clone, Default)]
pub struct State {
    /// What it's doing for you right now ("" = nothing).
    pub busy: String,
    /// What went wrong last.
    pub trouble: String,
    /// When it last answered.
    pub reached: Option<Instant>,
    /// Its connection to WhatsApp, as the web page gets it.
    pub connection: Value,
    pub version: String,
    /// It speaks an older or newer language than this PC: nothing is shared until both are updated.
    pub other_version: bool,
    pub runs_there: bool,
}

static STATE: RwLock<Option<State>> = RwLock::new(None);
/// One conversation with the server at a time.
static ONE: Mutex<()> = Mutex::new(());
/// What the last pass wrote on either side, so a value one side can't keep isn't written forever.
static WROTE: Mutex<(String, String)> = Mutex::new((String::new(), String::new()));

pub fn state() -> State {
    STATE.read().unwrap_or_else(|p| p.into_inner()).clone().unwrap_or_default()
}

pub(crate) fn set(core: &Core, f: impl FnOnce(&mut State)) {
    f(STATE.write().unwrap_or_else(|p| p.into_inner()).get_or_insert_default());
    core.emit(AppEvent::Update);
}

/// Do something slow for the page, and show how it went.
pub fn work(core: &Arc<Core>, what: &str, f: impl FnOnce(&Arc<Core>) -> Result<()> + Send + 'static) {
    if !state().busy.is_empty() {
        return;
    }
    let what = what.to_string();
    set(core, |s| {
        s.busy = what;
        s.trouble.clear();
    });
    let core = core.clone();
    core.rt.clone().spawn_blocking(move || {
        let r = f(&core);
        set(&core, |s| {
            s.busy.clear();
            s.trouble = r.err().map(|e| format!("{e:#}")).unwrap_or_default();
        });
    });
}

// ------------------------------------------------------------------ talking to it

fn agent(secs: u64) -> ureq::Agent {
    // no redirects: what signs this PC in must not end up somewhere else
    crate::net::build(ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(secs))).http_status_as_error(false).max_redirects(0))
}

fn read(res: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<(u16, Value)> {
    let mut res = res.map_err(|e| anyhow!("the server doesn't answer ({e})"))?;
    let code = res.status().as_u16();
    let text = res.body_mut().with_config().limit(64 * 1024 * 1024).read_to_string().map_err(|e| anyhow!("the server's answer broke off ({e})"))?;
    Ok((code, serde_json::from_str(&text).unwrap_or(Value::Null)))
}

/// An answer that says it worked, or what the server says is wrong.
fn good((code, v): (u16, Value)) -> Result<Value> {
    match code {
        200..=299 if !v.is_null() => Ok(v),
        401 if v["error"].as_str() == Some("sign in first") => bail!("the server signed this PC out. Connect to it again"),
        _ => match v["error"].as_str() {
            Some(e) => bail!("{e}"),
            None => bail!("there's no Kestrel server at this address (it answered {code})"),
        },
    }
}

fn ask(l: &Link, path: &str, body: Option<Value>) -> Result<(u16, Value)> {
    let url = format!("{}/web/api{path}", l.url);
    let auth = format!("Bearer {}", l.token);
    let a = agent(30);
    read(match body {
        None => a.get(&url).header("authorization", &auth).call(),
        Some(b) => a.post(&url).header("authorization", &auth).header("content-type", "application/json").send(&b.to_string()),
    })
}

fn put(l: &Link, path: &str, body: Value) -> Result<(u16, Value)> {
    let url = format!("{}/web/api{path}", l.url);
    read(agent(60).put(&url).header("authorization", &format!("Bearer {}", l.token)).header("content-type", "application/json").send(&body.to_string()))
}

fn there(core: &Core) -> Option<Link> {
    let l = core.link.get().clone();
    (!l.url.is_empty()).then_some(l)
}

/// What you typed, as the address it means. Your password and chats go there, so out on the
/// internet it has to be https.
pub fn tidy(typed: &str) -> Result<String> {
    let t = typed.trim().trim_end_matches('/');
    let full = if t.contains("://") { t.to_string() } else { format!("https://{t}") };
    let uri: ureq::http::Uri = full.parse().map_err(|_| anyhow!("that isn't a web address"))?;
    let host = uri.host().filter(|h| !h.is_empty()).ok_or_else(|| anyhow!("that isn't a web address"))?;
    let port = uri.port_u16().map(|p| format!(":{p}")).unwrap_or_default();
    match uri.scheme_str() {
        Some("https") => {}
        Some("http") if crate::net::at_home(&full) || tailscale(host) => {}
        Some("http") => bail!("use https:// here, or anybody on the way could read your password and chats"),
        _ => bail!("the address must start with https://"),
    }
    Ok(format!("{}://{host}{port}", uri.scheme_str().unwrap_or("https")))
}

/// Tailscale's own addresses (100.64.0.0/10): encrypted by it already.
fn tailscale(host: &str) -> bool {
    host.parse::<std::net::Ipv4Addr>().is_ok_and(|a| a.octets()[0] == 100 && (64..128).contains(&a.octets()[1]))
}

// ------------------------------------------------------------------ keeping both the same

pub async fn run(core: Arc<Core>) {
    let mut last: Option<Instant> = None;
    let mut mine = String::new();
    loop {
        tokio::time::sleep(Duration::from_secs(3)).await;
        let Some(l) = there(&core) else { continue };
        let calm = if state().trouble.is_empty() { 10 } else { 30 };
        let due = last.is_none_or(|t| t.elapsed() >= Duration::from_secs(calm));
        let c = core.clone();
        let old = mine.clone();
        let done = tokio::task::spawn_blocking(move || {
            // something changed here: the server hears about it right away
            if !due && rev(&gather(&c, l.key)) == old {
                return None;
            }
            if let Err(e) = pass(&c) {
                log::warn!("always-on server: {e:#}");
                let text = format!("{e:#}");
                if state().trouble != text && state().busy.is_empty() {
                    set(&c, |s| s.trouble = text);
                }
            } else if !state().trouble.is_empty() && state().busy.is_empty() {
                set(&c, |s| s.trouble.clear());
            }
            Some(rev(&gather(&c, l.key)))
        })
        .await;
        if let Ok(Some(r)) = done {
            mine = r;
            last = Some(Instant::now());
        }
    }
}

/// Bring both sides together once.
pub fn pass(core: &Core) -> Result<()> {
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    for _ in 0..4 {
        if once(core)? {
            return Ok(());
        }
    }
    bail!("both sides keep changing. Trying again soon")
}

/// False: something changed on the way, so start over.
fn once(core: &Core) -> Result<bool> {
    let Some(l) = there(core) else { return Ok(true) };
    let idle = crate::away::idle_secs();
    let got = good(ask(&l, &format!("/sync?rev={}&seen={}&key={}&idle={idle}", l.rev, l.seen, l.key), None)?)?;
    news(core, &got);
    let other = got["format"].as_u64() != Some(u64::from(crate::sync::FORMAT));
    let (runs_there, version) = (got["runs_here"] == true, got["version"].as_str().unwrap_or("").to_string());
    let was = state();
    set_quietly(|s| {
        s.reached = Some(Instant::now());
        s.connection = got["connection"].clone();
        s.version = version.clone();
        s.other_version = other;
        s.runs_there = runs_there;
    });
    if was.reached.is_none() || was.connection != got["connection"] || was.runs_there != runs_there || was.version != version {
        core.emit(AppEvent::Update);
    }
    if core.runs_here() && runs_there {
        // it once ran them and this PC took them back while it couldn't be reached
        good(ask(&l, "/run", Some(json!({"on": false})))?)?;
    }
    if other {
        bail!("the server has another version of Kestrel. Update both, and they'll share your flows again");
    }
    if !core.runs_here() && runs_there {
        // so this PC shows where the flows are
        if let Ok(r) = serde_json::from_value::<crate::flowrun::Runs>(got["runs"].clone()) {
            if json!(*core.runs.get()) != got["runs"] {
                core.runs.change(|x| *x = r);
                core.emit(AppEvent::ChatsChanged);
            }
        }
    }

    let era = got["era"].as_u64().unwrap_or(0);
    if era != l.era {
        // the server began empty: it only lacks things, nobody deleted them there
        core.link.change(|x| {
            x.era = era;
            x.base.clear();
            x.rev.clear();
        });
        return Ok(false);
    }

    let their_rev = got["rev"].as_str().unwrap_or("").to_string();
    let theirs = if got["items"].is_null() { l.base.clone() } else { serde_json::from_value(got["items"].clone()).context("the server's list can't be read")? };
    let mine = gather(core, l.key);
    let both = merge(&l.base, &mine, &theirs);
    let (both_rev, mine_rev) = (rev(&both), rev(&mine));
    let wrote = WROTE.lock().unwrap_or_else(|p| p.into_inner()).clone();

    if both_rev != mine_rev && wrote.0 != format!("{both_rev} {mine_rev}") {
        if rev(&gather(core, l.key)) != mine_rev {
            return Ok(false);
        }
        crate::sync::apply(core, &both)?;
        WROTE.lock().unwrap_or_else(|p| p.into_inner()).0 = format!("{both_rev} {}", rev(&gather(core, l.key)));
    }
    let mut new_rev = their_rev.clone();
    let mut wanted: Vec<String> = serde_json::from_value(got["missing"].clone()).unwrap_or_default();
    if both != theirs && wrote.1 != format!("{both_rev} {their_rev}") {
        let (code, v) = put(&l, "/sync", json!({"format": crate::sync::FORMAT, "if_rev": their_rev, "key": l.key, "items": both}))?;
        if code == 409 {
            return Ok(false);
        }
        let v = good((code, v))?;
        new_rev = v["rev"].as_str().unwrap_or("").to_string();
        wanted = serde_json::from_value(v["missing"].clone()).unwrap_or_default();
        WROTE.lock().unwrap_or_else(|p| p.into_inner()).1 = format!("{both_rev} {new_rev}");
    }
    // the server keeps it a little differently: read its list again next time
    let known = if new_rev == both_rev { new_rev } else { String::new() };
    if l.base != both || l.rev != known {
        core.link.change(|x| {
            if x.url == l.url {
                x.base = both.clone();
                x.rev = known;
            }
        });
    }
    files(core, &l, &both, wanted)
}

fn set_quietly(f: impl FnOnce(&mut State)) {
    f(STATE.write().unwrap_or_else(|p| p.into_inner()).get_or_insert_default());
}

/// Files that flows send: the server gets the ones it misses, and this PC the ones made there.
fn files(core: &Core, l: &Link, items: &crate::sync::Items, wanted: Vec<String>) -> Result<bool> {
    let auth = format!("Bearer {}", l.token);
    for sha in wanted {
        let Some(path) = crate::sync::local_file(items, &sha) else { continue };
        let f = std::fs::File::open(&path)?;
        good(read(agent(600).put(&format!("{}/web/api/file/{sha}", l.url)).header("authorization", &auth).header("content-type", "application/octet-stream").send(f))?)
            .with_context(|| format!("sending {} to the server", crate::sync::safe_name(&path.to_string_lossy())))?;
    }
    for sha in crate::sync::missing(items) {
        let (Some(to), true) = (crate::sync::copy_of(&sha), crate::sync::local_file(items, &sha).is_none()) else { continue };
        let mut res = agent(600).get(&format!("{}/web/api/file/{sha}", l.url)).header("authorization", &auth).call()?;
        if !res.status().is_success() {
            continue;
        }
        let bytes = res.body_mut().with_config().limit(crate::sync::MAX_FILE).read_to_vec()?;
        if crate::sync::fingerprint_of(&bytes) == sha {
            std::fs::create_dir_all(core.data_dir.join("files"))?;
            std::fs::write(to, bytes)?;
        }
    }
    Ok(true)
}

/// What the server's flows have to say, and what waits for your approval there.
fn news(core: &Core, got: &Value) {
    let new: Vec<crate::web::Notice> = serde_json::from_value(got["notices"].clone()).unwrap_or_default();
    if let Some(last) = new.iter().map(|n| n.id).max() {
        core.link.change(|l| l.seen = l.seen.max(last));
    }
    for n in new {
        core.emit(AppEvent::Reminder { chat: n.chat, name: n.name, text: n.text });
    }
    let wait: Vec<PendingSend> = serde_json::from_value::<Vec<PendingSend>>(got["pending"].clone()).unwrap_or_default().into_iter().map(|p| PendingSend { id: p.id + FAR, ..p }).collect();
    let changed = {
        let mut far = core.far_pending.lock().unwrap_or_else(|p| p.into_inner());
        let changed = far.iter().map(|p| p.id).ne(wait.iter().map(|p| p.id));
        *far = wait;
        changed
    };
    if changed {
        core.emit(AppEvent::PendingChanged);
    }
}

// ------------------------------------------------------------------ what you can do with it

/// Sign in to a server and share everything with it. Flows keep running here until you hand
/// them over. `code`: from the log of a server nobody has set up yet.
pub fn connect(core: &Core, address: &str, password: &str, code: &str, key: bool) -> Result<()> {
    let url = tidy(address)?;
    let hello = read(agent(20).get(&format!("{url}/web/hello")).call())?;
    let needs = hello.1["needs"].as_str().ok_or_else(|| anyhow!("there's no Kestrel server at this address (it answered {})", hello.0))?.to_string();
    let name = format!("Kestrel on {}", std::env::var("COMPUTERNAME").unwrap_or_else(|_| "your PC".into()));
    let (path, body) = match needs.as_str() {
        "off" => bail!("that's a Kestrel window, not a server"),
        "setup" if code.trim().is_empty() => bail!("nobody set this server up yet. Its log shows a setup code: type it here too"),
        "setup" => ("setup", json!({"code": code, "password": password, "app": true, "name": name})),
        _ => ("login", json!({"password": password, "app": true, "name": name})),
    };
    let v = good(read(agent(30).post(&format!("{url}/web/{path}")).header("content-type", "application/json").send(&body.to_string()))?)?;
    let token = v["token"].as_str().ok_or_else(|| anyhow!("the server didn't let this PC in"))?.to_string();
    let l = Link { url, token, key, seen: crate::automation::next_id(), ..Default::default() };
    if core.runs_here() {
        good(ask(&l, "/run", Some(json!({"on": false})))?)?;
    }
    core.link.change(|x| *x = Link { fly_app: x.fly_app.clone(), fly_machine: x.fly_machine.clone(), ..l });
    *WROTE.lock().unwrap_or_else(|p| p.into_inner()) = Default::default();
    set_quietly(|s| *s = State { busy: s.busy.clone(), ..Default::default() });
    pass(core)
}

pub fn use_key(core: &Core, on: bool) -> Result<()> {
    core.link.change(|l| l.key = on);
    let Some(l) = there(core) else { return Ok(()) };
    if !on {
        // and it forgets the one it has
        good(ask(&l, "/settings", Some(json!({"ai_key": ""})))?)?;
        core.link.change(|l| {
            l.base.remove("set/ai_key");
            l.rev.clear();
        });
    }
    pass(core)
}

/// From now on the server answers, also when this PC is off.
pub fn hand_over(core: &Core) -> Result<()> {
    pass(core)?;
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    let l = there(core).ok_or_else(|| anyhow!("connect to a server first"))?;
    // quiet here first, so nobody gets two answers in between
    core.update_config(|c| c.runs_here = false);
    let runs = json!(*core.runs.get());
    let r = ask(&l, "/run", Some(json!({"on": true, "runs": runs}))).and_then(good);
    if let Err(e) = r {
        // did it hear us, and only the answer got lost?
        let on = ask(&l, "/sync", None).and_then(good).is_ok_and(|v| v["runs_here"] == true);
        if !on {
            core.update_config(|c| c.runs_here = true);
            return Err(e);
        }
    }
    set_quietly(|s| s.runs_there = true);
    core.audit(&crate::core::Actor::Human, "flows run on the server", "");
    core.emit(AppEvent::ChatsChanged);
    Ok(())
}

/// Flows run on this PC again. `anyway`: even though the server can't be told to stop.
pub fn take_back(core: &Core, anyway: bool) -> Result<()> {
    if !anyway {
        // notes and answers its flows wrote come along
        pass(core)?;
    }
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(l) = there(core) {
        match ask(&l, "/run", Some(json!({"on": false}))).and_then(good) {
            Ok(v) => {
                if let Ok(r) = serde_json::from_value::<crate::flowrun::Runs>(v["runs"].clone()) {
                    core.runs.change(|x| *x = r);
                }
            }
            Err(e) if !anyway => return Err(e),
            Err(e) => log::warn!("the server couldn't be told to stop: {e:#}"),
        }
    }
    core.update_config(|c| c.runs_here = true);
    set_quietly(|s| s.runs_there = false);
    core.audit(&crate::core::Actor::Human, "flows run on this PC", "");
    core.emit(AppEvent::ChatsChanged);
    Ok(())
}

/// Forget the server. Flows run here again.
pub fn disconnect(core: &Core, anyway: bool) -> Result<()> {
    if !core.runs_here() {
        take_back(core, anyway)?;
    }
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(l) = there(core) {
        let _ = ask(&l, "/logout", Some(json!({})));
    }
    core.link.change(|l| *l = Link::default());
    core.far_pending.lock().unwrap_or_else(|p| p.into_inner()).clear();
    set_quietly(|s| *s = State { busy: s.busy.clone(), ..Default::default() });
    core.emit(AppEvent::PendingChanged);
    Ok(())
}

/// The code to type on the phone, to link the server without scanning.
pub fn phone_code(core: &Core, phone: &str) -> Result<String> {
    let l = there(core).ok_or_else(|| anyhow!("connect to a server first"))?;
    let v = ask(&l, "/link", Some(json!({"phone": phone}))).and_then(good)?;
    Ok(v["code"].as_str().unwrap_or_default().to_string())
}

fn later(core: &Core, chat: String, f: impl FnOnce(&Core, &Link) -> Result<()> + Send + 'static) {
    let (Some(l), Some(core)) = (there(core), core.me()) else { return };
    core.rt.clone().spawn_blocking(move || {
        if let Err(e) = f(&core, &l) {
            core.emit(AppEvent::Reminder { name: core.display_name(&chat), chat, text: format!("⚠ {e:#}") });
        }
        let _ = pass(&core);
    });
}

pub fn start_there(core: &Core, flow: u64, chat: &str, by_me: bool, answers: BTreeMap<String, String>) {
    let to = chat.to_string();
    later(core, chat.to_string(), move |core, l| {
        // it may be a flow you just made
        pass(core)?;
        good(ask(l, "/flow/start", Some(json!({"id": flow.to_string(), "chat": to, "by_agent": !by_me, "answers": answers})))?).map(drop)
    });
}

/// Stop the flow in a chat; or, with `allow`, let flows write there again.
pub fn stop_there(core: &Core, chat: &str, allow: bool) {
    if core.runs_here() {
        return;
    }
    let to = chat.to_string();
    later(core, chat.to_string(), move |_, l| good(ask(l, "/flow/stop", Some(json!({"chat": to, "allow_again": allow})))?).map(drop));
}

pub async fn answer_pending(core: &Core, id: u64, approve: bool) -> Result<()> {
    let l = there(core).ok_or_else(|| anyhow!("no server is connected"))?;
    tokio::task::spawn_blocking(move || good(ask(&l, &format!("/pending/{id}"), Some(json!({"approve": approve})))?).map(drop)).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(tidy(" kestrel-abc.fly.dev/ ").unwrap(), "https://kestrel-abc.fly.dev");
        assert_eq!(tidy("https://my.server:8443/some/page").unwrap(), "https://my.server:8443");
        assert_eq!(tidy("http://192.168.1.9:7777").unwrap(), "http://192.168.1.9:7777");
        assert_eq!(tidy("http://100.101.102.103:7777").unwrap(), "http://100.101.102.103:7777");
        assert!(tidy("http://example.com").is_err(), "the password would go in the open");
        assert!(tidy("ftp://example.com").is_err());
        assert!(tidy("").is_err());
    }

    /// Two real Kestrels talking over HTTP: this PC and a server.
    #[test]
    fn a_pc_and_its_server() {
        let dir = std::env::temp_dir().join(format!("kestrel-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let mut pc = Core::new(dir.join("pc"), rt.handle().clone()).unwrap();
        let mut server = Core::new(dir.join("server"), rt.handle().clone()).unwrap();
        server.web.change(|d| d.password = crate::web::hash_password("correct horse").unwrap());
        let listener = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        rt.spawn(crate::api::serve_on(server.clone(), listener));
        let flow = |name: &str| crate::flows::Flow { name: name.into(), steps: vec![crate::flows::Step { id: 0, kind: crate::flows::Kind::Message { text: "hi".into() } }], ..Default::default() };
        let a = pc.flows.change(|d| d.put(flow("made on the PC")));
        server.desk.change(|d| d.edit_card("1@s.whatsapp.net", |c| c.note = "written there".into()));

        assert!(connect(&pc, &url, "wrong password", "", false).is_err());
        assert!(pc.link.get().url.is_empty());
        connect(&pc, &url, "correct horse", "", false).unwrap();
        assert_eq!(server.flows.get().flows[0].name, "made on the PC");
        assert_eq!(pc.desk.get().card("1@s.whatsapp.net").note, "written there");
        assert!(pc.runs_here() && !server.runs_here(), "still here until handed over");

        // it isn't linked to WhatsApp yet, so it doesn't take them, and this PC goes on
        assert!(hand_over(&pc).is_err());
        assert!(pc.runs_here());
        server.set_conn(crate::core::ConnState::Connected { me: String::new() });
        pc.runs.change(|r| { r.paused.insert("2@s.whatsapp.net".into(), i64::MAX); });
        hand_over(&pc).unwrap();
        assert!(!pc.runs_here() && server.runs_here());
        assert!(crate::flowrun::opted_out(&server, "2@s.whatsapp.net"), "who asked to stop is known there too");

        // both change something, also the same card
        pc.flows.change(|d| d.flows[0].name = "renamed".into());
        pc.desk.change(|d| d.edit_card("1@s.whatsapp.net", |c| c.stage = "VIP".into()));
        server.desk.change(|d| d.edit_card("1@s.whatsapp.net", |c| drop(c.facts.insert("city".into(), "Haifa".into()))));
        server.runs.change(|r| { r.count.insert(a, (3, 2)); });
        pass(&pc).unwrap();
        for c in [&pc, &server] {
            assert_eq!(c.flows.get().flows[0].name, "renamed");
            let card = c.desk.get().card("1@s.whatsapp.net");
            assert_eq!((card.note.as_str(), card.stage.as_str(), card.facts["city"].as_str()), ("written there", "VIP", "Haifa"));
        }
        assert_eq!(pc.runs.get().count[&a], (3, 2), "this PC shows what runs there");
        // nothing new: nothing is written
        let before = (pc.link.get().rev.clone(), std::fs::metadata(dir.join("server/config.json")).unwrap().modified().unwrap());
        pass(&pc).unwrap();
        assert_eq!(before, (pc.link.get().rev.clone(), std::fs::metadata(dir.join("server/config.json")).unwrap().modified().unwrap()));
        assert!(!before.0.is_empty());

        // a damaged file on one side isn't "you deleted everything": the other side keeps it all
        std::fs::write(dir.join("server/flows.json"), "{ broken").unwrap();
        let old = std::mem::replace(&mut server, Core::new(dir.join("server"), rt.handle().clone()).unwrap());
        assert!(server.flows.get().flows.is_empty());
        server.set_conn(crate::core::ConnState::Connected { me: String::new() });
        let listener = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        pc.link.change(|l| l.url = format!("http://{}", listener.local_addr().unwrap()));
        rt.spawn(crate::api::serve_on(server.clone(), listener));
        pass(&pc).unwrap();
        assert_eq!((pc.flows.get().flows.len(), server.flows.get().flows.len()), (1, 1));
        std::fs::write(dir.join("pc/flows.json"), "").unwrap();
        std::fs::remove_file(dir.join("pc/desk.json")).unwrap();
        let old = (old, std::mem::replace(&mut pc, Core::new(dir.join("pc"), rt.handle().clone()).unwrap()));
        assert!(pc.flows.get().flows.is_empty());
        pass(&pc).unwrap();
        for c in [&pc, &server] {
            assert_eq!((c.flows.get().flows.len(), c.desk.get().card("1@s.whatsapp.net").stage.as_str()), (1, "VIP"));
        }
        // and what you do delete is still deleted on both, also after a restart
        pc.flows.change(|d| d.flows.clear());
        let old = (old, std::mem::replace(&mut pc, Core::new(dir.join("pc"), rt.handle().clone()).unwrap()));
        pass(&pc).unwrap();
        assert!(pc.flows.get().flows.is_empty() && server.flows.get().flows.is_empty());

        take_back(&pc, false).unwrap();
        assert!(pc.runs_here() && !server.runs_here());
        disconnect(&pc, false).unwrap();
        assert!(pc.link.get().url.is_empty() && server.web.get().sessions.is_empty());
        rt.shutdown_background();
        drop((pc, server, old));
        let _ = std::fs::remove_dir_all(dir);
    }
}
