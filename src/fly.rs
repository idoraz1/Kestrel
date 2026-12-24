//! Making an always-on server on Fly.io, from one pasted token.
//!
//! It's made in your own account: an app with an address, a small disk and one machine that runs
//! the Kestrel server. The token is used for that and then forgotten. If a step fails, what was
//! made so far is removed again, so nothing stays behind that costs money.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};

use crate::core::Core;
use crate::link::{self, set};

const API: &str = "https://api.machines.dev";
pub const IMAGE: &str = "ghcr.io/idoraz1/kestrel-server:latest";
/// Enough for the connection, the flows and the page, with room for the first sync.
const MEMORY_MB: u32 = 512;

/// Where it can be: Fly's name for the place, and ours. The first is the cheapest.
pub const PLACES: [(&str, &str); 5] = [("iad", "Virginia, USA"), ("fra", "Frankfurt"), ("lhr", "London"), ("sin", "Singapore"), ("gru", "São Paulo")];

struct Fly {
    api: String,
    auth: String,
}

impl Fly {
    fn new(api: &str, token: &str) -> Result<Fly> {
        let t = token.trim().trim_start_matches("Bearer ").trim();
        if t.len() < 20 || t.contains(char::is_whitespace) && !t.starts_with("FlyV1 ") {
            bail!("that isn't a Fly.io token. It starts with FlyV1 or fo1_");
        }
        Ok(Fly { api: api.into(), auth: if t.starts_with("FlyV1 ") { t.to_string() } else { format!("Bearer {t}") } })
    }

    fn ask(&self, method: &str, path: &str, body: Option<Value>, secs: u64) -> Result<(u16, Value)> {
        let a: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(secs))).http_status_as_error(false).max_redirects(0).build().into();
        let url = format!("{}{path}", self.api);
        let body = body.map(|b| b.to_string());
        let res = match (method, body) {
            ("GET", _) => a.get(&url).header("authorization", &self.auth).call(),
            ("DELETE", _) => a.delete(&url).header("authorization", &self.auth).call(),
            (_, b) => a.post(&url).header("authorization", &self.auth).header("content-type", "application/json").send(&b.unwrap_or_default()),
        };
        let mut res = res.map_err(|e| anyhow!("Fly.io doesn't answer ({e})"))?;
        let code = res.status().as_u16();
        let text = res.body_mut().read_to_string().unwrap_or_default();
        Ok((code, serde_json::from_str(&text).unwrap_or(Value::Null)))
    }

    fn need(&self, method: &str, path: &str, body: Option<Value>, secs: u64) -> Result<Value> {
        match self.ask(method, path, body, secs)? {
            (200..=299, v) => Ok(v),
            (401, _) => bail!("Fly.io doesn't know this token. Copy it again, all of it"),
            (code, v) => bail!("Fly.io says: {}", said(code, &v)),
        }
    }
}

fn said(code: u16, v: &Value) -> String {
    ["error", "message"].iter().find_map(|k| v[*k].as_str()).map(str::to_string).unwrap_or_else(|| format!("error {code}"))
}

fn short_name() -> String {
    format!("kestrel-{}", &crate::core::random_token()[..10])
}

/// A password for the web page that's strong and can still be typed on a phone.
pub fn new_password() -> String {
    let t = crate::core::random_token();
    let part = |i: usize| t[i..i + 5].to_string();
    format!("{}-{}-{}-{}", part(0), part(5), part(10), part(15))
}

/// Make it, wait until it answers, and connect this PC to it.
pub fn make(core: &Core, token: &str, place: &str, password: &str, key: bool) -> Result<()> {
    let hash = crate::web::hash_password(password)?;
    let fly = Fly::new(API, token)?;
    let made = build(&fly, place, &hash, &crate::clock::zone(), |s| set(core, |x| x.busy = s.into()))?;
    let url = format!("https://{}.fly.dev", made.0);
    let up = (|| {
        set(core, |x| x.busy = "Waiting for it to answer…".into());
        wait_for(&url, 180)?;
        set(core, |x| x.busy = "Connecting this PC to it…".into());
        link::connect(core, &url, password, "", key)
    })();
    if let Err(e) = up {
        return Err(undo(&fly, &made.0, e));
    }
    core.link.change(|l| (l.fly_app, l.fly_machine) = made);
    Ok(())
}

/// Take away what was made so far.
fn undo(fly: &Fly, app: &str, why: anyhow::Error) -> anyhow::Error {
    match fly.need("DELETE", &format!("/v1/apps/{app}?force=true"), None, 60) {
        Ok(_) => why.context("It didn't work, and what was made so far was removed again"),
        Err(e) => why.context(format!("It didn't work, and {app} couldn't be removed ({e:#}). Delete it on fly.io/dashboard, so it costs nothing")),
    }
}

/// Returns the app and its machine.
fn build(fly: &Fly, place: &str, hash: &str, zone: &str, step: impl Fn(&str)) -> Result<(String, String)> {
    step("Making a place for it on Fly.io…");
    let mut app = short_name();
    for i in 0.. {
        match fly.ask("POST", "/v1/apps", Some(json!({"name": app, "org_slug": "personal"})), 30)? {
            (200..=299, _) => break,
            (422, v) if v["status"] == "name_taken" && i < 3 => app = short_name(),
            (401, _) => bail!("Fly.io doesn't know this token. Copy it again, all of it"),
            (403 | 404, v) => bail!("this token can't make a new app ({}). On fly.io/tokens, make one for the whole organization", said(403, &v)),
            (code, v) => bail!("Fly.io says: {}", said(code, &v)),
        }
    }
    let rest = || -> Result<String> {
        for kind in ["shared_v4", "v6"] {
            fly.need("POST", &format!("/v1/apps/{app}/ip_assignments"), Some(json!({"type": kind})), 30).context("giving it an address")?;
        }
        step("Making its disk…");
        let v = fly.need("POST", &format!("/v1/apps/{app}/volumes"), Some(json!({"name": "kestrel_data", "region": place, "size_gb": 1, "encrypted": true})), 60).context("making its disk")?;
        let disk = v["id"].as_str().ok_or_else(|| anyhow!("Fly.io made no disk"))?.to_string();
        step("Starting it…");
        let v = fly.need("POST", &format!("/v1/apps/{app}/machines"), Some(json!({"name": "kestrel", "region": place, "config": config(&disk, hash, zone)})), 120).context("starting it")?;
        let machine = v["id"].as_str().ok_or_else(|| anyhow!("Fly.io started no machine"))?.to_string();
        // the first time it has to fetch the program, which can take longer than one wait allows
        for i in 0..4 {
            match fly.ask("GET", &format!("/v1/apps/{app}/machines/{machine}/wait?state=started&timeout=60"), None, 75)? {
                (200..=299, _) => break,
                (408 | 504, _) if i < 3 => {}
                (code, v) => bail!("it didn't start: {}", said(code, &v)),
            }
        }
        Ok(machine)
    };
    match rest() {
        Ok(machine) => Ok((app, machine)),
        Err(e) => Err(undo(fly, &app, e)),
    }
}

fn config(disk: &str, hash: &str, zone: &str) -> Value {
    json!({
        "image": IMAGE,
        "env": {"KESTREL_DATA": "/data", "PORT": "7777", "KESTREL_PASSWORD_HASH": hash, "TZ": zone},
        "guest": {"cpu_kind": "shared", "cpus": 1, "memory_mb": MEMORY_MB},
        "mounts": [{"volume": disk, "path": "/data"}],
        "services": [{
            "protocol": "tcp", "internal_port": 7777,
            // it has to stay up to hear WhatsApp, not only while someone looks at the page
            "autostart": true, "autostop": "off", "min_machines_running": 1,
            "ports": [{"port": 443, "handlers": ["tls", "http"]}, {"port": 80, "handlers": ["http"], "force_https": true}],
        }],
        "checks": {"alive": {"type": "http", "port": 7777, "method": "GET", "path": "/health", "interval": "30s", "timeout": "5s", "grace_period": "20s"}},
        "restart": {"policy": "always"},
    })
}

fn wait_for(url: &str, secs: u64) -> Result<()> {
    let until = std::time::Instant::now() + Duration::from_secs(secs);
    loop {
        let r = crate::net::agent(10).get(&format!("{url}/health")).call().and_then(|mut r| r.body_mut().read_to_string());
        let why = match r {
            Ok(t) if t.trim() == "ok" => return Ok(()),
            Ok(_) => "something else answers there".to_string(),
            Err(e) => e.to_string(),
        };
        if std::time::Instant::now() > until {
            bail!("it was started, but {url} doesn't answer ({why})");
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}

/// Give the machine the newest Kestrel server. Its disk stays as it is.
pub fn update(core: &Core, token: &str) -> Result<()> {
    let l = core.link.get().clone();
    if l.fly_app.is_empty() {
        bail!("this server wasn't made here");
    }
    let fly = Fly::new(API, token)?;
    set(core, |x| x.busy = "Updating the server…".into());
    let path = format!("/v1/apps/{}/machines/{}", l.fly_app, l.fly_machine);
    let mut m = fly.need("GET", &path, None, 30)?;
    let mut c = m["config"].take();
    if !c.is_object() {
        bail!("Fly.io doesn't say how the server is set up");
    }
    c["image"] = json!(IMAGE);
    fly.need("POST", &path, Some(json!({"config": c})), 120)?;
    wait_for(&l.url, 180)?;
    link::pass(core)
}

/// Remove the server from your Fly.io account, with everything on it. Flows run here again.
pub fn remove(core: &Core, token: &str) -> Result<()> {
    let l = core.link.get().clone();
    if l.fly_app.is_empty() {
        bail!("this server wasn't made here");
    }
    let fly = Fly::new(API, token)?;
    // check the token before the flows come back
    fly.need("GET", &format!("/v1/apps/{}", l.fly_app), None, 30)?;
    set(core, |x| x.busy = "Removing the server…".into());
    if !core.runs_here() {
        link::take_back(core, false).or_else(|_| link::take_back(core, true))?;
    }
    fly.need("DELETE", &format!("/v1/apps/{}?force=true", l.fly_app), None, 60)?;
    link::disconnect(core, true)
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::sync::{Arc, Mutex};

    use super::*;

    /// A pretend Fly.io: answers with `reply(method, path)` and remembers what it was asked.
    fn pretend(reply: impl Fn(&str, &str) -> (u16, &'static str) + Send + 'static) -> (Fly, Arc<Mutex<Vec<(String, String, String)>>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let api = format!("http://{}", l.local_addr().unwrap());
        let log: Arc<Mutex<Vec<(String, String, String)>>> = Arc::default();
        let seen = log.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut r = BufReader::new(s.try_clone().unwrap());
                let (mut line, mut len, mut auth) = (String::new(), 0, String::new());
                r.read_line(&mut line).unwrap();
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    let low = h.to_lowercase();
                    if let Some(n) = low.strip_prefix("content-length:") {
                        len = n.trim().parse().unwrap();
                    }
                    if low.starts_with("authorization:") {
                        auth = h[14..].trim().to_string();
                    }
                    if h.trim().is_empty() {
                        break;
                    }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                let mut w = line.split(' ');
                let (m, p) = (w.next().unwrap().to_string(), w.next().unwrap().to_string());
                assert_eq!(auth, "FlyV1 fm2_0123456789abcdef");
                let (code, text) = reply(&m, &p);
                seen.lock().unwrap().push((m, p, String::from_utf8(body).unwrap()));
                write!(s, "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len()).unwrap();
            }
        });
        (Fly::new(&api, " FlyV1 fm2_0123456789abcdef\n").unwrap(), log)
    }

    #[test]
    fn one_token_makes_a_server() {
        let (fly, log) = pretend(|m, p| match (m, p.rsplit('/').next().unwrap()) {
            ("POST", "apps") => (201, r#"{"id":"x"}"#),
            ("POST", "volumes") => (200, r#"{"id":"vol_1"}"#),
            ("POST", "machines") => (200, r#"{"id":"m1"}"#),
            _ => (200, r#"{"ok":true}"#),
        });
        let (app, machine) = build(&fly, "iad", "$argon2id$x", "Asia/Jerusalem", |_| {}).unwrap();
        assert!(app.starts_with("kestrel-") && machine == "m1");
        let log = log.lock().unwrap();
        let what: Vec<String> = log.iter().map(|(m, p, _)| format!("{m} {}", p.replace(&app, "APP"))).collect();
        assert_eq!(what, ["POST /v1/apps", "POST /v1/apps/APP/ip_assignments", "POST /v1/apps/APP/ip_assignments", "POST /v1/apps/APP/volumes", "POST /v1/apps/APP/machines", "GET /v1/apps/APP/machines/m1/wait?state=started&timeout=60"]);
        let c: Value = serde_json::from_str(&log[4].2).unwrap();
        assert_eq!(c["config"]["mounts"][0]["volume"], "vol_1");
        assert_eq!(c["config"]["services"][0]["autostop"], "off");
        assert!(!log[4].2.contains("fm2_"), "the token stays on this PC");
    }

    #[test]
    fn what_fails_is_cleaned_up() {
        let (fly, log) = pretend(|m, p| match (m, p.rsplit('/').next().unwrap()) {
            ("POST", "volumes") => (422, r#"{"error":"no room in this region"}"#),
            _ => (200, "{}"),
        });
        let e = format!("{:#}", build(&fly, "iad", "h", "", |_| {}).unwrap_err());
        assert!(e.contains("no room in this region") && e.contains("removed again"), "{e}");
        assert_eq!(log.lock().unwrap().last().unwrap().0, "DELETE");
        assert!(Fly::new(API, "hello there").is_err());
    }
}
