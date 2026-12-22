//! New versions from GitHub. Kestrel asks for the latest release, downloads its installer in the
//! background and checks it against the release's SHA256SUMS.txt. Nothing installs until you
//! click "Restart and update". Copies that weren't installed with Setup (the zip, or a build from
//! source) only hear that a new version is out.
//!
//! The one thing sent is the request itself (GitHub sees your address and "Kestrel/<version>").

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::Value;
use sha2::Digest;

use crate::core::{AppEvent, Core};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const REPO: &str = "https://github.com/idoraz1/Kestrel";
/// The part of the README with the ways to give something back.
pub const SUPPORT: &str = "https://github.com/idoraz1/Kestrel#support-kestrel";
const LATEST: &str = "https://api.github.com/repos/idoraz1/Kestrel/releases/latest";
/// Written by Setup next to kestrel.exe; the same id as in installer/kestrel.iss.
const APP_ID: &str = "AAE66DE0-835D-4A67-A4E4-2D76E9F8D35A";
const MAX_SETUP: u64 = 300 * 1024 * 1024;

#[derive(Debug, Clone, Default, PartialEq)]
pub enum State {
    /// Not asked yet.
    #[default]
    Idle,
    Checking,
    /// This is the newest version.
    Latest,
    Downloading { version: String, percent: u8 },
    /// Downloaded and checked: installs when you say so.
    Ready { version: String, file: PathBuf, sha256: String },
    /// A newer version is out, but this copy can't replace itself.
    Available { version: String },
    Failed(String),
}

impl State {
    /// The new version to tell about, if there is one.
    pub fn news(&self) -> Option<&str> {
        match self {
            State::Ready { version, .. } | State::Available { version } => Some(version),
            _ => None,
        }
    }
}

static STATE: RwLock<State> = RwLock::new(State::Idle);
static BUSY: AtomicBool = AtomicBool::new(false);

pub fn state() -> State {
    STATE.read().unwrap().clone()
}

fn set(core: &Core, s: State) {
    *STATE.write().unwrap() = s;
    core.emit(AppEvent::Update);
}

/// Look for a new version soon after the start, then every six hours.
pub async fn run(core: Arc<Core>) {
    if cfg!(debug_assertions) {
        // development builds stay offline; screenshots can ask for a state
        if let Some(v) = std::env::var("KESTREL_FAKE_UPDATE").ok().filter(|v| !v.is_empty()) {
            let (kind, version) = v.split_once(':').unwrap_or((&v, "9.9.9"));
            let version = version.to_string();
            set(&core, match kind {
                "ready" => State::Ready { version, file: PathBuf::new(), sha256: String::new() },
                "downloading" => State::Downloading { version, percent: 42 },
                "available" => State::Available { version },
                "failed" => State::Failed("no connection".into()),
                _ => State::Latest,
            });
        }
        return;
    }
    tokio::time::sleep(Duration::from_secs(45)).await;
    loop {
        if core.cfg().auto_update {
            check(&core, false).await;
        }
        tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
    }
}

/// Ask GitHub now. `asked`: you clicked the button, so problems are shown too.
pub async fn check(core: &Arc<Core>, asked: bool) {
    if BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    let before = state();
    if asked && before.news().is_none() {
        set(core, State::Checking);
    }
    let c = core.clone();
    let found = tokio::task::spawn_blocking(move || {
        let dir = c.data_dir.join("updates");
        look(LATEST, &format!("{REPO}/releases/download"), VERSION, installed().then_some(dir.as_path()), &|version, percent| {
            set(&c, State::Downloading { version: version.to_string(), percent });
        })
    })
    .await
    .unwrap_or_else(|e| Err(anyhow::anyhow!("{e}")));
    match found {
        Ok(s) => {
            if let Some(v) = s.news() {
                log::info!("version {v} is out ({})", if matches!(s, State::Ready { .. }) { "downloaded" } else { "not installed by Setup" });
            }
            set(core, s);
        }
        Err(e) => {
            log::warn!("looking for updates: {e:#}");
            set(core, if before.news().is_some() || !asked { if before == State::Checking { State::Idle } else { before } } else { State::Failed(format!("{e}")) });
        }
    }
    BUSY.store(false, Ordering::Release);
}

/// Start the downloaded installer and close Kestrel; Setup waits for that and opens it again.
pub fn install(core: &Core) -> Result<()> {
    let State::Ready { file, sha256, .. } = state() else { bail!("no update is ready") };
    // checked again: the file may have been lying there for days
    if hash_file(&file).ok().as_deref() != Some(sha256.as_str()) {
        let _ = std::fs::remove_file(&file);
        set(core, State::Idle);
        bail!("The downloaded update was damaged. Check for updates again.");
    }
    std::process::Command::new(&file)
        .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-", "/CURRENTUSER", "/RELAUNCH"])
        .arg(format!("/LOG={}", core.data_dir.join("updates").join("setup.log").display()))
        .spawn()
        .context("starting the installer")?;
    crate::shell::QUIT.store(true, Ordering::Relaxed);
    Ok(())
}

/// This copy was put here by Kestrel's Setup, and runs the ordinary way (Setup can only open it
/// again without a `--data-dir`).
fn installed() -> bool {
    let marked = std::env::current_exe()
        .ok()
        .and_then(|exe| std::fs::read_to_string(exe.with_file_name("install.ini")).ok())
        .is_some_and(|s| s.contains(APP_ID));
    marked && std::env::args().len() == 1
}

/// "New issue" on GitHub with the versions filled in.
pub fn issue_url(bug: bool) -> String {
    if !bug {
        return format!("{REPO}/issues/new?template=feature_request.yml");
    }
    let w = windows_version::OsVersion::current();
    let name = if w.build >= 22000 { 11 } else { 10 };
    format!("{REPO}/issues/new?template=bug_report.yml&version={VERSION}&windows=Windows%20{name}%20(build%20{})", w.build)
}

pub fn release_url(version: &str) -> String {
    format!("{REPO}/releases/tag/v{version}")
}

// ---------- the work, without the app around it ----------

/// "1.2.3" or "v1.2.3". Anything else (a test version, say) isn't offered.
fn parse(v: &str) -> Option<[u32; 3]> {
    let mut parts = v.trim().trim_start_matches('v').split('.').map(|p| p.parse::<u32>().ok());
    let out = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(out)
}

fn agent(whole: Option<Duration>) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(whole)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .user_agent(format!("Kestrel/{VERSION}"))
        .build()
        .into()
}

/// What the release page has for a copy at version `mine`. `dir`: where to put the installer
/// (none: only say that there's a new version).
fn look(latest: &str, files: &str, mine: &str, dir: Option<&Path>, progress: &dyn Fn(&str, u8)) -> Result<State> {
    let quick = agent(Some(Duration::from_secs(40)));
    let mut resp = match quick.get(latest).header("Accept", "application/vnd.github+json").call() {
        Err(ureq::Error::StatusCode(404)) => return Ok(State::Latest), // nothing released yet
        r => r.context("GitHub didn't answer")?,
    };
    let release: Value = serde_json::from_str(&resp.body_mut().with_config().limit(2 * 1024 * 1024).read_to_string()?)?;
    let tag = release["tag_name"].as_str().unwrap_or("");
    let (Some(new), Some(old)) = (parse(tag), parse(mine)) else { bail!("unknown version {tag:?}") };
    if new <= old {
        if let Some(dir) = dir {
            sweep(dir, ""); // the installer of the version you're on
        }
        return Ok(State::Latest);
    }
    let version = format!("{}.{}.{}", new[0], new[1], new[2]);
    let Some(dir) = dir else { return Ok(State::Available { version }) };

    let name = format!("Kestrel-{version}-Setup.exe");
    let has = |n: &str| release["assets"].as_array().is_some_and(|a| a.iter().any(|x| x["name"] == n));
    if !has(&name) || !has("SHA256SUMS.txt") {
        return Ok(State::Available { version }); // no installer in this one: the page has the details
    }
    // The addresses are built here, never taken from the answer.
    let base = format!("{files}/v{version}");
    let sums = quick.get(format!("{base}/SHA256SUMS.txt")).call()?.body_mut().with_config().limit(64 * 1024).read_to_string()?;
    let want = checksum(&sums, &name).with_context(|| format!("{name} has no checksum"))?;
    std::fs::create_dir_all(dir)?;
    let file = dir.join(&name);
    if !(file.exists() && hash_file(&file)? == want) {
        sweep(dir, "");
        download(&format!("{base}/{name}"), &file, &want, &|p| progress(&version, p))?;
    }
    sweep(dir, &name);
    Ok(State::Ready { version, file, sha256: want })
}

/// The checksum of `name` in `sha256sum`'s format.
fn checksum(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let (hash, n) = l.trim().split_once(char::is_whitespace)?;
        let ok = n.trim().trim_start_matches('*') == name && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
        ok.then(|| hash.to_lowercase())
    })
}

/// Into `<file>.part` first; it only gets its real name once the checksum is right.
fn download(url: &str, file: &Path, want: &str, progress: &dyn Fn(u8)) -> Result<()> {
    let mut resp = agent(Some(Duration::from_secs(30 * 60))).get(url).call()?;
    let total = resp.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse::<u64>().ok()).unwrap_or(0);
    if total > MAX_SETUP {
        bail!("the installer is too big ({total} bytes)");
    }
    let part = file.with_extension("part");
    let result = (|| -> Result<()> {
        let mut out = std::fs::File::create(&part)?;
        let mut body = resp.body_mut().with_config().limit(MAX_SETUP).reader();
        let (mut hash, mut buf, mut got, mut shown) = (sha2::Sha256::new(), vec![0u8; 64 * 1024], 0u64, 255u8);
        loop {
            let n = body.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
            out.write_all(&buf[..n])?;
            got += n as u64;
            let p = (got * 100).checked_div(total).unwrap_or(0).min(100) as u8;
            if p != shown {
                shown = p;
                progress(p);
            }
        }
        out.sync_all()?;
        if hex(&hash.finalize()) != want {
            bail!("the download doesn't match its checksum");
        }
        Ok(())
    })();
    match result {
        Ok(()) => Ok(std::fs::rename(&part, file)?),
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

/// Delete installers Kestrel downloaded earlier, except `keep`.
fn sweep(dir: &Path, keep: &str) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n != keep && n.starts_with("Kestrel-") && (n.ends_with("-Setup.exe") || n.ends_with("-Setup.part")) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn hash_file(file: &Path) -> Result<String> {
    let mut f = std::fs::File::open(file)?;
    let (mut hash, mut buf) = (sha2::Sha256::new(), vec![0u8; 64 * 1024]);
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok(hex(&hash.finalize()));
        }
        hash.update(&buf[..n]);
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};

    /// A tiny web server that answers from a list of (path, body); anything else is a 404.
    fn serve(pages: Vec<(String, Vec<u8>)>) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { break };
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut first = String::new();
                let _ = r.read_line(&mut first);
                let mut line = String::new();
                while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                    line.clear();
                }
                let path = first.split(' ').nth(1).unwrap_or("").to_string();
                let (code, body) = pages.iter().find(|p| p.0 == path).map_or(("404 Not Found", &b""[..]), |p| ("200 OK", &p.1[..]));
                let _ = write!(s, "HTTP/1.1 {code}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
                let _ = s.write_all(body);
            }
        });
        at
    }

    fn release(version: &str, setup: &[u8], sum: &str) -> Vec<(String, Vec<u8>)> {
        let name = format!("Kestrel-{version}-Setup.exe");
        let json = serde_json::json!({"tag_name": format!("v{version}"), "assets": [{"name": name}, {"name": "SHA256SUMS.txt"}]});
        vec![
            ("/latest".into(), json.to_string().into_bytes()),
            (format!("/dl/v{version}/SHA256SUMS.txt"), format!("{}  other.zip\n{sum} *{name}\n", "0".repeat(64)).into_bytes()),
            (format!("/dl/v{version}/{name}"), setup.to_vec()),
        ]
    }

    fn ask(at: &str, mine: &str, dir: Option<&Path>) -> Result<State> {
        look(&format!("{at}/latest"), &format!("{at}/dl"), mine, dir, &|_, _| {})
    }

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kestrel-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(parse("v0.10.0") > parse("0.9.9"));
        assert!(parse("1.0.0") > parse("0.99.0"));
        for bad in ["", "v1", "1.2", "1.2.3.4", "1.2.3-beta", "1.2.x", "nightly"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_good_update_is_downloaded_once_and_old_ones_go() {
        let setup = vec![7u8; 300_000];
        let sum = hex(&sha2::Sha256::digest(&setup));
        let at = serve(release("1.2.0", &setup, &sum));
        let dir = folder("good");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Kestrel-1.1.0-Setup.exe"), b"old").unwrap();
        std::fs::write(dir.join("my notes.txt"), b"keep").unwrap();
        let State::Ready { version, file, sha256 } = ask(&at, "1.1.0", Some(&dir)).unwrap() else { panic!("not ready") };
        assert_eq!((version.as_str(), sha256.as_str()), ("1.2.0", sum.as_str()));
        assert_eq!(std::fs::read(&file).unwrap(), setup);
        assert!(!dir.join("Kestrel-1.1.0-Setup.exe").exists() && dir.join("my notes.txt").exists());
        // asked again: the file on disk is used as it is
        let written = std::fs::metadata(&file).unwrap().modified().unwrap();
        assert!(matches!(ask(&at, "1.1.0", Some(&dir)).unwrap(), State::Ready { .. }));
        assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), written);
        // once you're on it, there's nothing new and the installer is cleaned up
        assert_eq!(ask(&at, "1.2.0", Some(&dir)).unwrap(), State::Latest);
        assert!(!file.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_wrong_or_missing_checksum_installs_nothing() {
        for (i, sum) in ["f".repeat(64), "nonsense".into()].into_iter().enumerate() {
            let at = serve(release("2.0.0", b"tampered", &sum));
            let dir = folder(&format!("bad{i}"));
            assert!(ask(&at, "1.0.0", Some(&dir)).is_err());
            let left = std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(0);
            assert_eq!(left, 0, "nothing stays behind");
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn copies_without_setup_only_hear_about_it() {
        let at = serve(release("2.0.0", b"x", &"0".repeat(64)));
        assert_eq!(ask(&at, "1.0.0", None).unwrap(), State::Available { version: "2.0.0".into() });
        assert_eq!(ask(&at, "3.0.0", None).unwrap(), State::Latest);
        // no release yet
        assert_eq!(ask(&serve(vec![]), "0.1.0", None).unwrap(), State::Latest);
    }

    /// Against the real release page: `cargo test live_release -- --ignored`
    #[test]
    #[ignore]
    fn live_release() {
        let dir = folder("live");
        let got = look(LATEST, &format!("{REPO}/releases/download"), "0.0.1", Some(&dir), &|_, _| {}).unwrap();
        let State::Ready { version, file, .. } = got else { panic!("{got:?}") };
        println!("version {version}, {} bytes, checksum right", std::fs::metadata(file).unwrap().len());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
