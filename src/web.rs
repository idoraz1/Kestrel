//! Kestrel in a browser, and the door to an always-on server.
//!
//! The page (web/) is part of the program and is served next to the agent API. Whoever signs in
//! with the password is you: they can read and send like in the app, approve what agents wrote and
//! change the agent mode. So this is kept apart from the agent token, which opens none of it.
//!
//! * The password is kept as an Argon2 hash, each sign-in as the SHA-256 of a random token.
//! * Browsers hold that token in a cookie scripts can't read and other sites can't use. Requests
//!   that change something also need a header another site can't send.
//! * Wrong passwords are answered slowly and only so many a minute.
//! * Locked chats stay shut until the password is typed once more, and shut again by themselves.
//!
//! The desktop app signs in the same way and then shares flows with this server (`sync.rs`).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use axum::body::Body;
use axum::extract::ws::{Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Digest;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use whatsapp_rust::prelude::*;

use crate::core::{Actor, AgentMode, AppEvent, ConnState, Core};
use crate::store::Message;

type S = State<Arc<Core>>;

const COOKIE: &str = "kestrel";
pub const MIN_PASSWORD: usize = 10;
/// Biggest file the page can send.
const MAX_UPLOAD: usize = 64 * 1024 * 1024;
/// A sign-in nobody used for this long is over.
const KEEP_DAYS: i64 = 60;
/// Locked chats shut this long after the password was typed for them.
const UNLOCKED_FOR: Duration = Duration::from_secs(600);

/// Who may come in (web.json).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Door {
    /// Argon2 hash; empty: the page is off (on a PC) or waits to be set up (on a server).
    pub password: String,
    pub sessions: Vec<Session>,
    /// What flows wanted to tell you while no desktop app was looking.
    pub notices: VecDeque<Notice>,
    /// Another number each time this Kestrel began without its files (`sync::began_empty`).
    pub era: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    /// SHA-256 of the token.
    pub hash: String,
    /// "Chrome on Android", or the name the desktop app gave.
    pub name: String,
    pub made: i64,
    pub used: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Notice {
    pub id: u64,
    pub ts: i64,
    pub chat: String,
    pub name: String,
    pub text: String,
}

/// This is the always-on kind, without a window.
pub const fn is_server() -> bool {
    cfg!(not(feature = "desktop"))
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn sha(text: &str) -> String {
    crate::sync::hex(&sha2::Sha256::digest(text.as_bytes()))
}

// ------------------------------------------------------------------ password

pub fn hash_password(password: &str) -> Result<String> {
    use argon2::password_hash::{PasswordHasher, SaltString};
    if password.chars().count() < MIN_PASSWORD {
        bail!("the password needs at least {MIN_PASSWORD} characters");
    }
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|e| anyhow!("{e}"))?;
    let salt = SaltString::encode_b64(&salt).map_err(|e| anyhow!("{e}"))?;
    Ok(argon2::Argon2::default().hash_password(password.as_bytes(), &salt).map_err(|e| anyhow!("{e}"))?.to_string())
}

pub fn check_password(password: &str, hash: &str) -> bool {
    use argon2::password_hash::{PasswordHash, PasswordVerifier};
    PasswordHash::new(hash).is_ok_and(|h| argon2::Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
}

/// The code from the server's log that lets the first visitor choose the password.
fn setup_code() -> &'static str {
    static CODE: OnceLock<String> = OnceLock::new();
    CODE.get_or_init(|| {
        const LETTERS: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
        let mut b = [0u8; 12];
        getrandom::fill(&mut b).expect("random numbers");
        b.iter().map(|x| LETTERS[*x as usize % LETTERS.len()] as char).collect()
    })
}

/// When a server starts: take the password from its settings, or say how to choose one.
pub fn prepare(core: &Arc<Core>) {
    let var = |k: &str| std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    if let Some(hash) = var("KESTREL_PASSWORD_HASH") {
        if core.web.get().password.is_empty() {
            core.web.change(|d| d.password = hash);
        }
    } else if let Some(p) = var("KESTREL_PASSWORD") {
        let known = core.web.get().password.clone();
        if known.is_empty() {
            match hash_password(&p) {
                Ok(h) => core.web.change(|d| d.password = h),
                Err(e) => println!("KESTREL_PASSWORD wasn't used: {e}"),
            }
        }
    }
    if is_server() && core.web.get().password.is_empty() {
        println!("Open the web page and choose a password. The setup code is: {}", setup_code());
    }
}

/// What a flow on this server has to tell you, until your PC asks for it.
pub fn keep_notice(core: &Core, chat: &str, name: &str, text: &str) {
    if is_server() {
        core.web.change(|d| {
            d.notices.push_back(Notice { id: crate::automation::next_id(), ts: now(), chat: chat.into(), name: name.into(), text: text.into() });
            while d.notices.len() > 50 {
                d.notices.pop_front();
            }
        });
    }
}

/// At most 12 wrong tries a minute, whoever they come from (behind a cloud's proxy everybody
/// has the same address, and the one it reports can be made up).
fn too_many(core: &Core) -> bool {
    let mut t = core.wrong_tries.lock().unwrap_or_else(|p| p.into_inner());
    t.retain(|x| x.elapsed() < Duration::from_secs(60));
    t.len() >= 12
}

fn failed_once(core: &Core) {
    core.wrong_tries.lock().unwrap_or_else(|p| p.into_inner()).push(Instant::now());
}

fn slow_down() -> Response {
    (StatusCode::TOO_MANY_REQUESTS, Json(json!({"error": "too many tries. Wait a minute"}))).into_response()
}

/// Hashing takes 19 MB and some time: one at a time.
static HASHING: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

/// None: too many wrong ones lately, so nobody looked at this one.
async fn password_ok(core: &Core, password: String) -> Option<bool> {
    let _one = HASHING.acquire().await.ok()?;
    // looked at here, in the queue's order: a hundred tries sent at once are still a hundred tries
    if too_many(core) {
        return None;
    }
    let hash = core.web.get().password.clone();
    let ok = !hash.is_empty() && tokio::task::spawn_blocking(move || check_password(&password, &hash)).await.unwrap_or(false);
    if !ok {
        failed_once(core);
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    Some(ok)
}

/// A new sign-in. Returns the token; only its hash is kept.
fn let_in(core: &Core, name: &str) -> String {
    let token = crate::core::random_token();
    let s = Session { hash: sha(&token), name: name.chars().take(60).collect(), made: now(), used: now() };
    core.web.change(|d| {
        d.sessions.retain(|s| now() - s.used < KEEP_DAYS * 86400);
        d.sessions.push(s);
        let n = d.sessions.len();
        d.sessions.drain(..n.saturating_sub(30));
    });
    token
}

fn token_in(h: &HeaderMap) -> Option<(String, bool)> {
    if let Some(t) = h.get("authorization").and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")) {
        return Some((t.to_string(), false));
    }
    let all = h.get_all(header::COOKIE);
    let t = all.iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).find_map(|c| c.trim().strip_prefix(COOKIE)?.strip_prefix('='))?;
    Some((t.to_string(), true))
}

fn session_of(core: &Core, token: &str) -> Option<Session> {
    let h = sha(token);
    let s = core.web.get().sessions.iter().find(|s| s.hash == h && now() - s.used < KEEP_DAYS * 86400).cloned()?;
    if now() - s.used > 3600 {
        core.web.change(|d| d.sessions.iter_mut().filter(|x| x.hash == h).for_each(|x| x.used = now()));
    }
    Some(s)
}

/// The page that asks is ours, not another site's.
fn same_place(h: &HeaderMap) -> bool {
    let host = h.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    match h.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        Some(o) => o.split("://").nth(1).is_some_and(|o| o.eq_ignore_ascii_case(host)),
        None => false,
    }
}

async fn guard(State(core): S, mut req: Request, next: Next) -> Response {
    let Some((token, cookie)) = token_in(req.headers()) else { return no("sign in first") };
    let Some(s) = session_of(&core, &token) else { return no("sign in first") };
    if cookie {
        let changes = !matches!(*req.method(), Method::GET | Method::HEAD);
        let socket = req.headers().contains_key(header::UPGRADE);
        if (changes && !req.headers().contains_key("x-kestrel")) || (socket && !same_place(req.headers())) {
            return (StatusCode::FORBIDDEN, Json(json!({"error": "this didn't come from Kestrel's own page"}))).into_response();
        }
    }
    let open = unlocked(&s.hash);
    req.extensions_mut().insert(s);
    UNLOCKED.scope(open, next.run(req)).await
}

tokio::task_local! {
    /// Whoever asks typed the password again a moment ago: locked chats open for them.
    static UNLOCKED: bool;
}

/// Sign-ins that may see locked chats, and since when. Never on the disk.
static SHOWN: std::sync::Mutex<Vec<(String, Instant)>> = std::sync::Mutex::new(Vec::new());

fn unlocked(session: &str) -> bool {
    let mut all = SHOWN.lock().unwrap_or_else(|p| p.into_inner());
    all.retain(|(_, t)| t.elapsed() < UNLOCKED_FOR);
    all.iter().any(|(s, _)| s == session)
}

fn set_unlocked(session: &str, on: bool) {
    let mut all = SHOWN.lock().unwrap_or_else(|p| p.into_inner());
    all.retain(|(s, _)| s != session);
    if on {
        all.push((session.to_string(), Instant::now()));
    }
}

#[derive(Deserialize)]
struct UnlockB {
    /// Empty: shut them again.
    #[serde(default)]
    password: String,
}

async fn unlock(State(core): S, axum::Extension(me): axum::Extension<Session>, Json(b): Json<UnlockB>) -> Out {
    if !b.password.is_empty() {
        match password_ok(&core, b.password).await {
            Some(true) => {}
            Some(false) => return Err(anyhow!("wrong password").into()),
            None => return Err(anyhow!("too many tries. Wait a minute").into()),
        }
        set_unlocked(&me.hash, true);
        core.audit(&Actor::Human, "opened locked chats", &me.name);
    } else {
        set_unlocked(&me.hash, false);
    }
    Ok(Json(json!({"ok": true})))
}

fn no(why: &str) -> Response {
    (StatusCode::UNAUTHORIZED, Json(json!({"error": why}))).into_response()
}

struct Oops(anyhow::Error);
impl<E: Into<anyhow::Error>> From<E> for Oops {
    fn from(e: E) -> Self {
        Self(e.into())
    }
}
impl IntoResponse for Oops {
    fn into_response(self) -> Response {
        (StatusCode::BAD_REQUEST, Json(json!({"error": format!("{:#}", self.0)}))).into_response()
    }
}
type Out = Result<Json<Value>, Oops>;

pub fn routes(core: Arc<Core>) -> Router<Arc<Core>> {
    let inside = Router::new()
        .route("/state", get(state))
        .route("/chats", get(chats))
        .route("/messages", get(messages))
        .route("/find", get(find))
        .route("/media/{chat}/{id}", get(media))
        .route("/avatar/{jid}", get(avatar))
        .route("/upload", post(upload).layer(DefaultBodyLimit::disable()))
        .route("/tool/{name}", post(tool))
        .route("/do/{name}", post(more))
        .route("/unlock", post(unlock))
        .route("/automations", get(automations))
        .route("/quick", get(quick))
        .route("/rule/{id}", post(rule))
        .route("/flow/start", post(flow_start))
        .route("/flow/stop", post(flow_stop))
        .route("/pending", get(pending))
        .route("/pending/{id}", post(answer_pending))
        .route("/log", get(log))
        .route("/settings", post(settings))
        .route("/token", get(token).post(new_token))
        .route("/devices", get(devices))
        .route("/devices/{id}", axum::routing::delete(drop_device))
        .route("/password", post(password))
        .route("/logout", post(logout))
        .route("/link", post(link))
        .route("/unlink", post(unlink))
        .route("/here", post(here))
        .route("/run", post(run))
        .route("/sync", get(sync_get).put(sync_put).layer(DefaultBodyLimit::max(32 * 1024 * 1024)))
        .route("/file/{sha}", put(file_put).get(file_get).layer(DefaultBodyLimit::disable()))
        .route("/events", get(events))
        .layer(middleware::from_fn_with_state(core, guard));
    Router::new()
        .route("/", get(|h: HeaderMap| page(Path("index.html".into()), h)))
        .route("/{file}", get(page))
        .route("/icon.png", get(|| async { ([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "public, max-age=86400")], include_bytes!("../assets/kestrel.png").as_slice()) }))
        .route("/health", get(|| async { "ok" }))
        .route("/web/hello", get(hello))
        .route("/web/login", post(login))
        .route("/web/setup", post(setup))
        .nest("/web/api", inside)
        .layer(middleware::from_fn(careful))
}

/// What browsers should be strict about.
async fn careful(req: Request, next: Next) -> Response {
    let mut r = next.run(req).await;
    let h = r.headers_mut();
    let mut set = |k: header::HeaderName, v: &'static str| {
        h.entry(k).or_insert(HeaderValue::from_static(v));
    };
    set(
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob: data:; media-src 'self' blob:; connect-src 'self'; manifest-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
    );
    set(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    set(header::REFERRER_POLICY, "no-referrer");
    set(header::X_FRAME_OPTIONS, "DENY");
    set(header::CACHE_CONTROL, "no-store");
    r
}

macro_rules! files {
    ($($name:literal: $kind:literal),* $(,)?) => {
        /// The page: plain files, as they are in web/.
        const FILES: &[(&str, &str, &str)] = &[$(($name, $kind, include_str!(concat!("../web/", $name)))),*];
    };
}
files! {
    "index.html": "text/html; charset=utf-8",
    "manifest.webmanifest": "application/manifest+json",
    "app.css": "text/css; charset=utf-8",
    "base.js": "text/javascript; charset=utf-8",
    "he.js": "text/javascript; charset=utf-8",
    "emoji.js": "text/javascript; charset=utf-8",
    "app.js": "text/javascript; charset=utf-8",
    "list.js": "text/javascript; charset=utf-8",
    "chat.js": "text/javascript; charset=utf-8",
    "compose.js": "text/javascript; charset=utf-8",
    "media.js": "text/javascript; charset=utf-8",
    "info.js": "text/javascript; charset=utf-8",
    "pages.js": "text/javascript; charset=utf-8",
    "ai.js": "text/javascript; charset=utf-8",
    "flow.js": "text/javascript; charset=utf-8",
    "settings.js": "text/javascript; charset=utf-8",
}

/// Browsers ask each time whether a file changed; when it didn't, that's the whole answer.
async fn page(Path(name): Path<String>, headers: HeaderMap) -> Response {
    static TAGS: OnceLock<Vec<String>> = OnceLock::new();
    let tags = TAGS.get_or_init(|| FILES.iter().map(|f| format!("\"{}\"", &sha(f.2)[..16])).collect());
    if name == "icon.svg" {
        return ([(header::CONTENT_TYPE, "image/svg+xml"), (header::CACHE_CONTROL, "public, max-age=86400")], include_str!("../assets/kestrel.svg")).into_response();
    }
    let Some(i) = FILES.iter().position(|f| f.0 == name) else { return StatusCode::NOT_FOUND.into_response() };
    let head = [(header::CONTENT_TYPE, FILES[i].1), (header::CACHE_CONTROL, "no-cache"), (header::ETAG, tags[i].as_str())];
    if headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()).is_some_and(|t| t.split(',').any(|t| t.trim().trim_start_matches("W/") == tags[i])) {
        return (StatusCode::NOT_MODIFIED, head).into_response();
    }
    (head, FILES[i].2).into_response()
}

// ------------------------------------------------------------------ coming in

/// Before signing in: only whether there's anything to sign in to.
async fn hello(State(core): S, headers: HeaderMap) -> Json<Value> {
    let set = !core.web.get().password.is_empty();
    let inside = token_in(&headers).is_some_and(|(t, _)| session_of(&core, &t).is_some());
    Json(json!({
        "needs": if inside { "nothing" } else if set { "password" } else if is_server() { "setup" } else { "off" },
        "language": core.cfg().language,
    }))
}

#[derive(Deserialize)]
struct LoginB {
    password: String,
    #[serde(default)]
    name: String,
    /// The desktop app: it wants the token itself, not a cookie.
    #[serde(default)]
    app: bool,
}

async fn login(State(core): S, headers: HeaderMap, Json(b): Json<LoginB>) -> Response {
    if !b.app && !same_place(&headers) {
        return (StatusCode::FORBIDDEN, Json(json!({"error": "this didn't come from Kestrel's own page"}))).into_response();
    }
    if core.web.get().password.is_empty() {
        return no("no password is set yet");
    }
    match password_ok(&core, b.password).await {
        Some(true) => welcome(&core, &headers, &b.name, b.app),
        Some(false) => no("wrong password"),
        None => slow_down(),
    }
}

fn welcome(core: &Core, headers: &HeaderMap, name: &str, app: bool) -> Response {
    let name = if name.trim().is_empty() { browser(headers) } else { name.trim().to_string() };
    let token = let_in(core, &name);
    core.audit(&Actor::Human, "signed in", &name);
    if app {
        return Json(json!({"token": token, "version": env!("CARGO_PKG_VERSION"), "server": is_server()})).into_response();
    }
    let mut r = Json(json!({"ok": true})).into_response();
    if let Ok(v) = HeaderValue::from_str(&cookie(headers, &token, KEEP_DAYS * 86400)) {
        r.headers_mut().insert(header::SET_COOKIE, v);
    }
    r
}

fn cookie(headers: &HeaderMap, value: &str, secs: i64) -> String {
    let https = headers.get("x-forwarded-proto").and_then(|v| v.to_str().ok()).is_some_and(|p| p.starts_with("https"));
    format!("{COOKIE}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={secs}{}", if https { "; Secure" } else { "" })
}

/// "Firefox on Windows", for the list of devices.
fn browser(h: &HeaderMap) -> String {
    let ua = h.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("");
    let has = |v: &[(&str, &'static str)]| v.iter().find(|(k, _)| ua.contains(k)).map(|(_, n)| *n);
    let app = has(&[("Edg", "Edge"), ("OPR", "Opera"), ("Firefox", "Firefox"), ("Chrome", "Chrome"), ("CriOS", "Chrome"), ("Safari", "Safari")]).unwrap_or("Browser");
    match has(&[("Android", "Android"), ("iPhone", "iPhone"), ("iPad", "iPad"), ("Windows", "Windows"), ("Mac OS", "Mac"), ("Linux", "Linux")]) {
        Some(os) => format!("{app} on {os}"),
        None => app.into(),
    }
}

#[derive(Deserialize)]
struct SetupB {
    code: String,
    password: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    app: bool,
}

async fn setup(State(core): S, headers: HeaderMap, Json(b): Json<SetupB>) -> Response {
    if !is_server() || !core.web.get().password.is_empty() {
        return no("this Kestrel is already set up");
    }
    if too_many(&core) {
        return slow_down();
    }
    if sha(b.code.trim().to_uppercase().as_str()) != sha(setup_code()) {
        failed_once(&core);
        return no("that isn't the setup code from the server's log");
    }
    let made = tokio::task::spawn_blocking(move || hash_password(&b.password)).await;
    match made {
        Ok(Ok(h)) => {
            let first = core.web.change(|d| {
                let first = d.password.is_empty();
                if first {
                    d.password = h;
                }
                first
            });
            if first { welcome(&core, &headers, &b.name, b.app) } else { no("this Kestrel is already set up") }
        }
        Ok(Err(e)) => Oops(e).into_response(),
        Err(e) => Oops(anyhow!("{e}")).into_response(),
    }
}

async fn logout(State(core): S, axum::Extension(me): axum::Extension<Session>, headers: HeaderMap) -> Response {
    core.web.change(|d| d.sessions.retain(|s| s.hash != me.hash));
    let mut r = Json(json!({"ok": true})).into_response();
    if let Ok(v) = HeaderValue::from_str(&cookie(&headers, "", 0)) {
        r.headers_mut().insert(header::SET_COOKIE, v);
    }
    r
}

async fn devices(State(core): S, axum::Extension(me): axum::Extension<Session>) -> Json<Value> {
    let d = core.web.get();
    Json(json!(d.sessions.iter().rev().map(|s| json!({"id": &s.hash[..16.min(s.hash.len())], "name": s.name, "made": s.made, "used": s.used, "me": s.hash == me.hash})).collect::<Vec<_>>()))
}

async fn drop_device(State(core): S, Path(id): Path<String>) -> Out {
    if id.len() < 16 {
        return Err(anyhow!("no such device").into());
    }
    core.web.change(|d| d.sessions.retain(|s| !s.hash.starts_with(&id)));
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct PasswordB {
    old: String,
    new: String,
}

/// A new password signs every other device out.
async fn password(State(core): S, axum::Extension(me): axum::Extension<Session>, Json(b): Json<PasswordB>) -> Out {
    match password_ok(&core, b.old).await {
        Some(true) => {}
        Some(false) => return Err(anyhow!("the current password is wrong").into()),
        None => return Err(anyhow!("too many tries. Wait a minute").into()),
    }
    let h = tokio::task::spawn_blocking(move || hash_password(&b.new)).await??;
    core.web.change(|d| {
        d.password = h;
        d.sessions.retain(|s| s.hash == me.hash);
    });
    core.audit(&Actor::Human, "new web password", "");
    Ok(Json(json!({"ok": true})))
}

// ------------------------------------------------------------------ what's there

fn connection(core: &Core) -> Value {
    match core.conn_state() {
        ConnState::Qr { code } => match qrcode::QrCode::new(code.as_bytes()) {
            Ok(q) => {
                let bits: String = q.to_colors().iter().map(|c| if *c == qrcode::Color::Dark { '1' } else { '0' }).collect();
                json!({"state": "qr", "size": q.width(), "bits": bits})
            }
            Err(_) => json!({"state": "connecting"}),
        },
        ConnState::Connected { .. } => json!({"state": "connected"}),
        ConnState::LoggedOut => json!({"state": "logged_out"}),
        ConnState::Starting | ConnState::Connecting => json!({"state": "connecting"}),
    }
}

async fn state(State(core): S, axum::Extension(me): axum::Extension<Session>) -> Out {
    let cfg = core.cfg();
    let (_, _, unread) = core.store.stats()?;
    Ok(Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "server": is_server(),
        "connection": connection(&core),
        "me": core.wa.me(),
        "name": core.wa.my_name(),
        "language": cfg.language,
        "agent_mode": cfg.agent_mode,
        "sends": cfg.agent_sends_per_minute,
        "webhooks": cfg.webhooks,
        "ai_key": !cfg.ai_api_key.is_empty(),
        "runs_here": cfg.runs_here,
        "pending": open_pending(&core).len(),
        "unread": unread,
        "time_zone": crate::clock::zone(),
        "unlocked": unlocked(&me.hash),
        "options": crate::webmore::options(&core),
    })))
}

#[derive(Deserialize)]
struct ChatsQ {
    #[serde(default)]
    q: String,
    /// "" (the inbox), unread, favorites, groups, archived, waiting (for your answer), chats
    /// (those in `only`), any (the archive too) or locked.
    #[serde(default)]
    show: String,
    /// Only these, with commas: one of your lists.
    #[serde(default)]
    only: String,
    limit: Option<usize>,
}

pub fn show_chat(core: &Core, c: crate::store::Chat) -> Value {
    let p = core.person(&c.jid);
    let group = c.jid.ends_with("@g.us");
    let title = if group || p.saved || p.name.is_empty() { c.name.clone() } else { format!("~{}", p.name) };
    let waits = crate::desk::needs_reply(&c, now());
    let last = if crate::notice::is_line(&c.last_preview) { in_words(core, &c.last_preview) } else { c.last_preview.clone() };
    let mut v = json!({
        "jid": c.jid, "name": title, "group": group, "phone": p.phone, "ts": c.last_ts, "last": last, "unread": c.unread, "saved": p.saved,
        "archived": c.archived, "pinned": c.pinned, "muted": c.is_muted(), "favorite": c.favorite, "blocked": c.blocked, "status": c.last_status, "waits": waits, "timer": c.ephemeral,
    });
    if c.locked {
        v["locked"] = json!(true);
    }
    if let Some(m) = Some(&c.pinned_msg).filter(|p| !p.is_empty()).and_then(|p| core.store.find_message(&c.jid, p).ok().flatten()).filter(|m| !m.deleted) {
        v["pin"] = json!({"id": m.id, "kind": m.kind, "text": if m.text.is_empty() { m.kind.clone() } else { m.text.chars().take(200).collect() }});
    }
    v
}

/// "Dana added ~Noa" in your language.
fn in_words(core: &Core, text: &str) -> String {
    line_of(core, text).iter().map(|p| p["text"].as_str().or(p["name"].as_str()).unwrap_or("").to_string()).collect()
}

/// The same with the people in it apart, so they can be clicked.
fn line_of(core: &Core, text: &str) -> Vec<Value> {
    let mine = core.wa.my_ids();
    crate::notice::said(text, core.cfg().language == "he", &|j| mine.iter().any(|m| *m == j || *m == core.canon(j)))
        .into_iter()
        .map(|p| match p {
            crate::notice::Part::Text(t) => json!({"text": t}),
            crate::notice::Part::Person(j) => who(core, &core.canon(&j)),
        })
        .collect()
}

async fn chats(State(core): S, Query(q): Query<ChatsQ>) -> Out {
    let limit = q.limit.unwrap_or(200).min(3000);
    let mut v = match q.show.as_str() {
        "favorites" => core.store.favorite_chats(limit)?,
        "locked" if may_open(true) => core.store.list_chats_ext(&q.q, false, false, None, 5000)?,
        "locked" => return Err(anyhow!("this chat is locked").into()),
        // the others are picked from all of them
        "waiting" | "chats" => core.store.list_chats_ext(&q.q, false, false, None, 5000)?,
        show => core.store.list_chats_ext(&q.q, show == "unread", show == "groups", Some(show == "archived").filter(|_| q.q.is_empty() && show != "any"), limit)?,
    };
    let only: Vec<&str> = q.only.split(',').filter(|j| !j.is_empty()).collect();
    v.retain(|c| c.locked == (q.show == "locked") && (only.is_empty() || only.contains(&c.jid.as_str())) && (q.show != "waiting" || crate::desk::needs_reply(c, now())));
    v.truncate(limit);
    let marks = crate::webmore::Marks::read(&core);
    let out: Vec<Value> = v
        .into_iter()
        .map(|c| {
            let mut v = show_chat(&core, c);
            marks.put(&mut v);
            v
        })
        .collect();
    Ok(Json(json!(out)))
}

fn may_open(locked: bool) -> bool {
    !locked || UNLOCKED.try_with(|u| *u).unwrap_or(false)
}

/// The chat's id, unless it's locked and the password wasn't typed again for it.
pub fn open_chat(core: &Core, chat: &str) -> Result<String> {
    let jid = core.canon(chat);
    if !may_open(core.store.get_chat(&jid)?.is_some_and(|c| c.locked)) {
        bail!("this chat is locked");
    }
    Ok(jid)
}

pub fn who(core: &Core, jid: &str) -> Value {
    let p = core.person(&core.canon(jid));
    json!({"jid": jid, "name": if p.saved || p.name.is_empty() { p.short() } else { format!("~{}", p.name) }, "phone": p.phone, "saved": p.saved})
}

/// A message the way the page shows it.
pub fn show(core: &Core, m: &Message) -> Value {
    let raw = crate::wa::decode_raw(m);
    let base = raw.as_ref().map(|r| r.get_base_message());
    let mut v = json!({
        "id": m.id, "chat": m.chat_jid, "me": m.from_me, "ts": m.ts, "kind": m.kind, "text": m.text, "status": m.status,
        "starred": m.starred, "edited": m.edited, "deleted": m.deleted, "forwarded": m.forwarded,
    });
    if !m.reactions.is_empty() {
        let mine = core.wa.my_ids();
        let by = core.store.reactions_for(&m.chat_jid, &m.id).unwrap_or_default();
        v["reactions"] = json!(by.into_iter().map(|(w, emoji)| { let me = w == "me" || mine.contains(&w); json!({"emoji": emoji, "mine": me, "who": if me { Value::Null } else { who(core, &w) }}) }).collect::<Vec<_>>());
    }
    if m.kind == "system" {
        let line = line_of(core, &m.text);
        v["text"] = json!(line.iter().map(|p| p["text"].as_str().or(p["name"].as_str()).unwrap_or("")).collect::<String>());
        v["line"] = json!(line);
    } else if !m.from_me {
        v["who"] = who(core, &m.sender);
    }
    if !m.quoted_id.is_empty() {
        // the store gives a name when it knows one, else the id
        let by = &m.quoted_sender;
        let by = if by == "You" || core.wa.my_ids().contains(by) {
            Value::Null
        } else if by.contains('@') {
            who(core, by)
        } else {
            json!({"jid": "", "name": by, "phone": "", "saved": true})
        };
        v["quote"] = json!({"id": m.quoted_id, "text": m.quoted_text, "who": by, "tags": tagged(core, &m.quoted_text)});
        if !m.chat_jid.ends_with("@g.us") {
            // "Reply privately" quotes a message from a group
            if let Some(from) = core.store.chat_of(&m.quoted_id).filter(|c| *c != m.chat_jid) {
                v["quote"]["chat"] = json!(from);
            }
        }
    }
    let Some(b) = base.filter(|_| !m.deleted) else { return v };
    // opened once on the phone: linked devices don't get what's in it
    if b.view_once_message.as_option().is_some() || b.view_once_message_v2.as_option().is_some() {
        v["once"] = json!(true);
        return v;
    }
    let names = tagged(core, &m.text);
    if !names.is_empty() {
        v["tags"] = Value::Object(names);
    }
    if matches!(m.kind.as_str(), "image" | "video" | "document") {
        v["text"] = json!(b.get_caption().unwrap_or_default());
    }
    let thumb = |t: &Option<Vec<u8>>| t.as_ref().filter(|t| !t.is_empty() && t.len() < 60_000).map(|t| base64(t)).unwrap_or_default();
    if let Some(x) = b.image_message.as_option() {
        v["media"] = json!({"w": x.width, "h": x.height, "size": x.file_length, "thumb": thumb(&x.jpeg_thumbnail)});
    } else if let Some(x) = b.video_message.as_option() {
        v["media"] = json!({"w": x.width, "h": x.height, "size": x.file_length, "secs": x.seconds, "gif": x.gif_playback, "thumb": thumb(&x.jpeg_thumbnail)});
    } else if let Some(x) = b.audio_message.as_option() {
        v["media"] = json!({"secs": x.seconds, "voice": x.ptt, "size": x.file_length, "wave": x.waveform});
    } else if let Some(x) = b.document_message.as_option() {
        v["media"] = json!({"name": x.file_name.as_ref().or(x.title.as_ref()), "size": x.file_length, "pages": x.page_count, "mime": x.mimetype});
    } else if let Some(x) = b.sticker_message.as_option() {
        v["media"] = json!({"w": x.width, "h": x.height, "sound": x.audio.is_some()});
    } else if let Some(x) = b.location_message.as_option() {
        v["place"] = json!({"lat": x.degrees_latitude, "lon": x.degrees_longitude, "name": x.name, "address": x.address, "thumb": thumb(&x.jpeg_thumbnail)});
    } else if let Some(x) = b.live_location_message.as_option() {
        v["place"] = json!({"lat": x.degrees_latitude, "lon": x.degrees_longitude, "live": true, "thumb": thumb(&x.jpeg_thumbnail)});
    } else if let Some(x) = b.contact_message.as_option() {
        let n: String = x.vcard.as_deref().unwrap_or("").split("waid=").nth(1).unwrap_or("").chars().take_while(char::is_ascii_digit).collect();
        v["contact"] = json!({"name": x.display_name, "jid": if n.is_empty() { Value::Null } else { json!(format!("{n}@s.whatsapp.net")) }});
    } else if let Some(e) = b.event_message.as_option() {
        let l = e.location.as_option();
        let place = [l.and_then(|l| l.name.as_deref()), l.and_then(|l| l.address.as_deref())].into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
        let at = l.and_then(|l| Some((l.degrees_latitude?, l.degrees_longitude?))).filter(|(a, b)| *a != 0.0 || *b != 0.0);
        v["event"] = json!({
            "name": e.name, "description": e.description, "start": e.start_time, "end": e.end_time, "canceled": e.is_canceled, "place": place,
            "at": at.map(|(a, b)| json!([a, b])), "link": e.join_link.as_ref().filter(|l| l.starts_with("https://")),
        });
    } else if let Some(e) = b.extended_text_message.as_option().filter(|e| [&e.title, &e.description].iter().any(|t| t.as_ref().is_some_and(|t| !t.trim().is_empty()))) {
        // the card the sender's phone made: Kestrel never opens the link by itself
        v["card"] = json!({"title": e.title, "description": e.description.as_ref().map(|d| d.chars().take(300).collect::<String>()), "url": e.matched_text, "thumb": thumb(&e.jpeg_thumbnail)});
    } else if m.kind == "poll" {
        let votes = core.store.votes(&m.chat_jid, &m.id).unwrap_or_default();
        let me = core.wa.my_ids();
        let opts: Vec<Value> = crate::features::poll_options(b)
            .into_iter()
            .map(|o| {
                let by: Vec<&String> = votes.iter().filter(|(_, v)| v.contains(&o)).map(|(w, _)| w).collect();
                let names: Vec<Value> = by.iter().map(|w| if *w == "me" || me.contains(*w) { Value::Null } else { who(core, w) }).collect();
                json!({"text": o, "votes": by.len(), "mine": names.iter().any(Value::is_null), "by": names})
            })
            .collect();
        let q = [b.poll_creation_message.as_option(), b.poll_creation_message_v2.as_option(), b.poll_creation_message_v3.as_option()].into_iter().flatten().next();
        v["poll"] = json!({"question": q.and_then(|q| q.name.clone()), "one": q.is_some_and(|q| q.selectable_options_count == Some(1)), "options": opts});
    } else if m.kind == "buttons" {
        if let Some(c) = raw.as_ref().and_then(crate::boxes::choices) {
            v["box"] = json!({"title": c.title, "body": c.body, "footer": c.footer, "options": c.taps.iter().map(|t| t.0.clone()).collect::<Vec<_>>()});
        }
    }
    v
}

/// "@972501234567" in a text → who that is.
fn tagged(core: &Core, text: &str) -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    for part in text.split('@').skip(1) {
        let n: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
        if (6..=20).contains(&n.len()) && out.len() < 50 {
            let phone = core.person(&format!("{n}@s.whatsapp.net"));
            let p = if phone.name.is_empty() { core.person(&core.canon(&format!("{n}@lid"))) } else { phone };
            if !p.name.is_empty() {
                out.insert(n, json!(p.name));
            }
        }
    }
    out
}

pub fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= c.len() { T[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

#[derive(Deserialize)]
struct MessagesQ {
    chat: String,
    before: Option<i64>,
    limit: Option<usize>,
}

async fn messages(State(core): S, Query(q): Query<MessagesQ>) -> Out {
    let jid = open_chat(&core, &q.chat)?;
    let mut v = core.store.messages(&jid, q.limit.unwrap_or(60).min(3000), q.before)?;
    if !core.cfg().security_notices {
        v.retain(|m| !m.id.starts_with("idchg-"));
    }
    let running = core.runs.get().runs.get(&jid).and_then(|r| core.flows.get().get(r.flow).map(|f| f.name.clone()));
    let c = core.store.get_chat(&jid)?.unwrap_or_else(|| crate::store::Chat { jid: jid.clone(), name: core.display_name(&jid), ..Default::default() });
    let mut chat = show_chat(&core, c);
    crate::webmore::Marks::read(&core).put(&mut chat);
    Ok(Json(json!({
        "labels": if jid.ends_with("@g.us") { core.store.member_labels(&jid) } else { Default::default() },
        "chat": chat, "messages": v.iter().map(|m| show(&core, m)).collect::<Vec<_>>(),
        "flow": running, "opted_out": crate::flowrun::opted_out(&core, &jid),
        "stages": core.desk.get().stages,
    })))
}

#[derive(Deserialize)]
struct FindQ {
    q: String,
    chat: Option<String>,
}

async fn find(State(core): S, Query(q): Query<FindQ>) -> Out {
    let locked = locked(&core)?;
    let inside = q.chat.as_deref().map(|c| open_chat(&core, c)).transpose()?;
    let v = core.store.search(&q.q, inside.as_deref(), if inside.is_some() { 200 } else { 60 })?.into_iter().filter(|m| inside.is_some() || !locked.contains(&m.chat_jid)).collect();
    let found: Vec<Message> = v;
    let people = if q.chat.is_some() { Vec::new() } else { core.store.find_contacts(&q.q, 12)? };
    Ok(Json(json!({
        "messages": found.iter().map(|m| { let mut v = show(&core, m); v["chat_name"] = json!(core.display_name(&m.chat_jid)); v }).collect::<Vec<_>>(),
        "people": people.iter().filter(|c| !locked.contains(&c.jid)).map(|c| who(&core, &c.jid)).collect::<Vec<_>>(),
    })))
}

// ------------------------------------------------------------------ files

/// What a browser may show by itself. Everything else is only offered as a download, so a page
/// or a drawing somebody sends you never runs here.
fn kind_of(path: &std::path::Path) -> (&'static str, bool) {
    match path.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref().unwrap_or("") {
        "jpg" | "jpeg" => ("image/jpeg", true),
        "png" => ("image/png", true),
        "webp" => ("image/webp", true),
        "gif" => ("image/gif", true),
        "mp4" | "m4v" => ("video/mp4", true),
        "3gp" => ("video/3gpp", true),
        "ogg" | "opus" => ("audio/ogg", true),
        "mp3" => ("audio/mpeg", true),
        "m4a" | "aac" => ("audio/mp4", true),
        "wav" => ("audio/wav", true),
        "pdf" => ("application/pdf", false),
        _ => ("application/octet-stream", false),
    }
}

/// The part of a file the browser asked for (players jump around in long ones).
async fn give(path: PathBuf, headers: &HeaderMap, name: Option<String>) -> Result<Response, Oops> {
    let mut f = tokio::fs::File::open(&path).await?;
    let len = f.metadata().await?.len();
    let (kind, shown) = kind_of(&path);
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).and_then(|r| part(r, len));
    let (from, to) = range.unwrap_or((0, len.saturating_sub(1)));
    let n = if len == 0 { 0 } else { to - from + 1 };
    f.seek(std::io::SeekFrom::Start(from)).await?;
    let mut r = Response::builder()
        .status(if range.is_some() { StatusCode::PARTIAL_CONTENT } else { StatusCode::OK })
        .header(header::CONTENT_TYPE, kind)
        .header(header::CONTENT_LENGTH, n)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, "private, max-age=86400");
    if range.is_some() {
        r = r.header(header::CONTENT_RANGE, format!("bytes {from}-{to}/{len}"));
    }
    if !shown || name.is_some() {
        let n = name.unwrap_or_else(|| path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        let enc: String = n.bytes().map(|b| if b.is_ascii_alphanumeric() || b".-_".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        r = r.header(header::CONTENT_DISPOSITION, format!("attachment; filename*=UTF-8''{enc}"));
    }
    let parts = futures::stream::try_unfold((f, n), |(mut f, left)| async move {
        if left == 0 {
            return Ok::<_, std::io::Error>(None);
        }
        let mut buf = vec![0u8; left.min(64 * 1024) as usize];
        let got = f.read(&mut buf).await?;
        if got == 0 {
            return Ok(None);
        }
        buf.truncate(got);
        Ok(Some((buf, (f, left - got as u64))))
    });
    Ok(r.body(Body::from_stream(parts))?)
}

/// "bytes=100-" → from, to (both included).
fn part(r: &str, len: u64) -> Option<(u64, u64)> {
    let (a, b) = r.strip_prefix("bytes=")?.split(',').next()?.split_once('-')?;
    if len == 0 {
        return None;
    }
    let (from, to) = match (a.trim(), b.trim()) {
        ("", n) => (len.saturating_sub(n.parse().ok()?), len - 1),
        (a, "") => (a.parse().ok()?, len - 1),
        (a, b) => (a.parse().ok()?, b.parse::<u64>().ok()?.min(len - 1)),
    };
    (from <= to && from < len).then_some((from, to))
}

#[derive(Deserialize)]
struct MediaQ {
    #[serde(default)]
    save: bool,
    #[serde(default)]
    sound: bool,
    /// A PDF, in the browser's own viewer (which runs nothing of the file as part of this page).
    #[serde(default)]
    view: bool,
}

async fn media(State(core): S, Path((chat, id)): Path<(String, String)>, Query(q): Query<MediaQ>, headers: HeaderMap) -> Result<Response, Oops> {
    let jid = open_chat(&core, &chat)?;
    let path = if q.sound { core.sticker_sound(&jid, &id).await? } else { core.download(&jid, &id).await? };
    if q.view && kind_of(&path).0 == "application/pdf" {
        let mut r = give(path, &headers, None).await?;
        r.headers_mut().remove(header::CONTENT_DISPOSITION);
        r.headers_mut().insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; object-src 'self'; style-src 'unsafe-inline'; img-src data:; frame-ancestors 'none'"));
        return Ok(r);
    }
    let name = if q.save || !kind_of(&path).1 {
        let m = core.message(&jid, &id)?;
        let own = crate::wa::decode_raw(&m).and_then(|r| r.get_base_message().document_message.as_option().and_then(|d| d.file_name.clone().or_else(|| d.title.clone())));
        Some(own.map(|n| crate::sync::safe_name(&n)).unwrap_or_else(|| path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))
    } else {
        None
    };
    give(path, &headers, name).await
}

async fn avatar(State(core): S, Path(jid): Path<String>, headers: HeaderMap) -> Response {
    let jid = if jid == "me" { core.wa.me().unwrap_or_default() } else { core.canon(&jid) };
    match core.wa.avatar(&core, &jid).await {
        Some(p) => give(p, &headers, None).await.unwrap_or_else(|e| e.into_response()),
        None => (StatusCode::NOT_FOUND, [(header::CACHE_CONTROL, "private, max-age=3600")]).into_response(),
    }
}

/// Write what arrives to a file, piece by piece, up to `max` bytes. Returns its SHA-256.
async fn take_in(body: Body, path: &std::path::Path, max: u64) -> Result<String> {
    let mut f = tokio::fs::File::create(path).await?;
    let (mut n, mut h) = (0u64, sha2::Sha256::new());
    let mut s = body.into_data_stream();
    while let Some(chunk) = s.next().await {
        let chunk = chunk.map_err(|e| anyhow!("the upload stopped: {e}"))?;
        n += chunk.len() as u64;
        if n > max {
            drop(f);
            let _ = tokio::fs::remove_file(path).await;
            bail!("the file is too big (up to {} MB)", max / 1024 / 1024);
        }
        h.update(&chunk);
        f.write_all(&chunk).await?;
    }
    f.flush().await?;
    Ok(crate::sync::hex(&h.finalize()))
}

#[derive(Deserialize)]
struct UploadQ {
    chat: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    caption: String,
    #[serde(default)]
    reply_to: String,
    /// "" (what it is), "voice" (48 kHz mono 16-bit samples), "sticker", "status" (a photo or
    /// video for your status), "photo" (the picture of a group, a channel or you: `chat` is "me")
    /// or "keep" (a file for a flow or a quick reply; nothing is sent).
    #[serde(default)]
    r#as: String,
    #[serde(default)]
    hd: bool,
    #[serde(default)]
    w: u32,
    #[serde(default)]
    h: u32,
    #[serde(default)]
    secs: u32,
}

async fn upload(State(core): S, Query(q): Query<UploadQ>, headers: HeaderMap, body: Body) -> Out {
    let jid = if matches!(q.r#as.as_str(), "status" | "keep") || q.chat == "me" { String::new() } else { open_chat(&core, &q.chat)? };
    let dir = core.data_dir.join("outgoing");
    std::fs::create_dir_all(&dir)?;
    // a folder of its own, so the other person sees the file's real name
    let dir = dir.join(crate::automation::next_id().to_string());
    std::fs::create_dir_all(&dir)?;
    let name = if q.r#as == "voice" { "voice.pcm".to_string() } else { crate::sync::safe_name(&q.name) };
    let mut path = dir.join(name);
    let sent = async {
        let sha = take_in(body, &path, MAX_UPLOAD as u64).await?;
        match q.r#as.as_str() {
            "keep" => {
                let to = crate::sync::copy_of(&sha).ok_or_else(|| anyhow!("no place to keep files"))?;
                std::fs::create_dir_all(to.parent().unwrap_or(&dir))?;
                if !to.exists() {
                    std::fs::copy(&path, &to)?;
                }
                return Ok(format!("kestrel-file:{sha}/{}", crate::sync::safe_name(&q.name)));
            }
            "status" => {
                core.wa.post_media_status(&core, &path, &q.caption).await?;
                core.audit(&Actor::Human, "post status", "");
                return Ok(String::new());
            }
            "photo" => {
                match q.chat.as_str() {
                    "me" => core.wa.set_photo(&core, &path).await?,
                    j if j.ends_with("@g.us") => core.wa.set_group_photo(&core, &jid, Some(&path)).await?,
                    j if j.ends_with("@newsletter") => core.wa.set_channel_photo(&core, &jid, Some(&path)).await?,
                    _ => bail!("that photo isn't yours to change"),
                }
                return Ok(String::new());
            }
            _ => {}
        }
        let mut opts = crate::wa::SendOpts { hd: q.hd, sticker: q.r#as == "sticker", ..Default::default() };
        if !q.reply_to.is_empty() {
            opts.quote = Some(Box::new(core.message(&jid, &q.reply_to)?));
        }
        if q.r#as == "voice" {
            let ogg = dir.join("voice.ogg");
            let (from, to) = (path.clone(), ogg.clone());
            let (secs, wave) = tokio::task::spawn_blocking(move || -> Result<(u32, Vec<u8>)> {
                let pcm: Vec<i16> = std::fs::read(from)?.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
                if pcm.len() < crate::av::RATE as usize / 2 {
                    bail!("that recording is too short");
                }
                std::fs::write(to, crate::av::encode_voice(&pcm)?)?;
                Ok((pcm.len() as u32 / crate::av::RATE, crate::av::waveform(&pcm)))
            })
            .await??;
            (opts.voice, opts.seconds, opts.waveform) = (true, secs, wave);
            path = ogg;
        } else if q.w > 0 && q.h > 0 {
            let thumb = headers.get("x-thumb").and_then(|v| v.to_str().ok()).and_then(crate::tools::base64_decode).filter(|t| t.starts_with(&[0xFF, 0xD8]) && t.len() < 40_000).unwrap_or_default();
            opts.video = Some(crate::av::VideoInfo { width: q.w.min(10_000), height: q.h.min(10_000), seconds: q.secs, thumb });
        }
        core.send_file_opts(Actor::Human, &jid, &path, &q.caption, opts).await
    }
    .await;
    // what was sent is kept with the chat's other files
    let _ = std::fs::remove_dir_all(&dir);
    Ok(Json(json!({"id": sent?})))
}

// ------------------------------------------------------------------ doing things

/// What the page does with chats, by the names the agent tools have. Not all of them: some would
/// list chats this page doesn't know.
const TOOLS: [&str; 42] = [
    "send_message", "react", "forward", "edit_message", "delete_message", "star_message", "pin_message", "mark_read", "chat_action", "vote_poll",
    "tap_button", "set_typing", "schedule_message", "cancel_scheduled", "get_chat_card", "update_chat_card", "add_reminder", "finish_reminder", "set_flow", "get_older_messages",
    "send_poll", "send_location", "send_contact", "send_event", "respond_event", "send_box", "check_number", "find_username", "save_contact", "create_group",
    "update_group", "group_members", "group_requests", "group_settings", "group_invite_link", "set_disappearing", "update_channel", "follow_channel", "unfollow_channel", "react_channel",
    "join_community_group", "set_profile",
];

async fn tool(State(core): S, Path(name): Path<String>, Json(args): Json<Value>) -> Out {
    if !TOOLS.contains(&name.as_str()) {
        return Err(anyhow!("the page can't do '{name}'").into());
    }
    let to = args["to"].as_array().cloned().unwrap_or_default();
    for c in [&args["chat"], &args["to"]].into_iter().chain(&to).filter_map(Value::as_str) {
        open_chat(&core, &core.resolve_recipient(c)?)?;
    }
    Ok(Json(crate::tools::call(&core, &Actor::Human, &name, &args).await?))
}

/// What the agent tools don't cover (webmore.rs).
async fn more(State(core): S, axum::Extension(me): axum::Extension<Session>, Path(name): Path<String>, Json(args): Json<Value>) -> Out {
    Ok(Json(crate::webmore::ask(&core, &me.hash, &name, &args).await?))
}

async fn automations(State(core): S) -> Out {
    let locked = locked(&core)?;
    let (cfg, flows, runs, desk) = (core.cfg(), core.flows.get().clone(), core.runs.get().clone(), core.desk.get().clone());
    let names = |j: &String| json!({"jid": j, "name": core.display_name(j)});
    Ok(Json(json!({
        "runs_here": cfg.runs_here,
        "flows": flows.flows.iter().map(|f| json!({
            "id": f.id.to_string(), "name": f.name, "enabled": f.enabled, "trigger": f.trigger, "scope": f.scope, "blocks": blocks(&f.steps),
            "missing": f.problems().first().map(|p| p.1), "started": runs.count.get(&f.id).map_or(0, |c| c.0), "finished": runs.count.get(&f.id).map_or(0, |c| c.1),
            "running": runs.runs.iter().filter(|(c, r)| r.flow == f.id && !locked.contains(*c)).map(|(c, _)| names(c)).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "rules": cfg.automations.iter().map(|r| json!({"id": r.id.to_string(), "name": r.name, "enabled": r.enabled, "when": r.when, "from_hour": r.from_hour, "to_hour": r.to_hour, "action": r.action, "text": r.text, "keywords": r.keywords, "scope": r.scope, "chats": r.chats.iter().filter(|c| !locked.contains(*c)).map(names).collect::<Vec<_>>(), "cooldown_min": r.cooldown_min})).collect::<Vec<_>>(),
        "scheduled": cfg.scheduled.iter().filter(|s| !locked.contains(&s.chat)).map(|s| json!({"id": s.id.to_string(), "chat": s.chat, "name": s.chat_name, "text": s.text, "at": s.at})).collect::<Vec<_>>(),
        "reminders": desk.reminders.iter().filter(|r| !locked.contains(&r.chat)).map(|r| json!({"id": r.id.to_string(), "chat": r.chat, "name": r.chat_name, "text": r.text, "at": r.at, "due": r.due || r.at <= now()})).collect::<Vec<_>>(),
        "quick": desk.quick.iter().map(|q| json!({"id": q.id.to_string(), "shortcut": q.shortcut, "text": q.text, "file": q.file, "file_name": if q.file.is_empty() { String::new() } else { crate::sync::safe_name(&q.file) }})).collect::<Vec<_>>(),
        "boxes": desk.boxes.iter().map(|b| { let mut v = json!(b); v["id"] = json!(b.id.to_string()); v }).collect::<Vec<_>>(),
        "stages": desk.stages,
    })))
}

/// The chats no list on this page shows.
pub fn locked(core: &Core) -> Result<std::collections::HashSet<String>> {
    Ok(core.store.locked_chats()?.into_iter().collect())
}

#[derive(Deserialize)]
struct QuickQ {
    chat: String,
}

/// Your saved answers, filled in for this chat.
async fn quick(State(core): S, Query(q): Query<QuickQ>) -> Out {
    let jid = open_chat(&core, &q.chat)?;
    let list = core.desk.get().quick.clone();
    // the ones that fit what they last wrote are offered above the message box
    let last = core.store.messages(&jid, 1, None)?.pop().filter(|m| !m.from_me && m.kind == "text").map(|m| m.text).unwrap_or_default();
    let fits: Vec<u64> = if core.cfg().suggest_replies { crate::desk::suggest(&list, &last).into_iter().take(3).map(|q| q.id).collect() } else { Vec::new() };
    let one = |q: &crate::desk::QuickReply| json!({"id": q.id.to_string(), "shortcut": q.shortcut, "text": crate::desk::fill(&q.text, &core, &jid), "file": if q.file.is_empty() { String::new() } else { crate::sync::safe_name(&q.file) }, "fits": fits.contains(&q.id)});
    Ok(Json(json!(list.iter().map(one).collect::<Vec<_>>())))
}

fn blocks(steps: &[crate::flows::Step]) -> usize {
    let mut n = 0;
    crate::flows::walk(steps, &mut |_| n += 1);
    n
}

#[derive(Deserialize)]
struct OnB {
    on: bool,
}

async fn rule(State(core): S, Path(id): Path<u64>, Json(b): Json<OnB>) -> Out {
    core.update_config(|c| c.automations.iter_mut().filter(|r| r.id == id).for_each(|r| r.enabled = b.on));
    core.emit(AppEvent::ChatsChanged);
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct FlowStartB {
    /// As text: JavaScript can't hold every number a Kestrel id can be.
    id: Value,
    chat: String,
    /// An agent on your PC asked, not you.
    #[serde(default)]
    by_agent: bool,
    #[serde(default)]
    answers: std::collections::BTreeMap<String, String>,
}

async fn flow_start(State(core): S, Json(b): Json<FlowStartB>) -> Out {
    let id = b.id.as_u64().or_else(|| b.id.as_str().and_then(|s| s.parse().ok())).ok_or_else(|| anyhow!("no such flow"))?;
    let jid = open_chat(&core, &b.chat)?;
    crate::flowrun::start(&core, id, &jid, !b.by_agent, b.answers)?;
    core.audit(&Actor::Human, "start flow", &core.display_name(&jid));
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct FlowStopB {
    chat: String,
    /// They once wrote "stop": let flows write to them again.
    #[serde(default)]
    allow_again: bool,
}

async fn flow_stop(State(core): S, Json(b): Json<FlowStopB>) -> Out {
    let jid = open_chat(&core, &b.chat)?;
    if b.allow_again {
        crate::flowrun::allow_again(&core, &jid);
        return Ok(Json(json!({"ok": true})));
    }
    Ok(Json(json!({"ok": crate::flowrun::stop(&core, &jid)})))
}

/// What waits for your OK, without the locked chats.
fn open_pending(core: &Core) -> Vec<crate::core::PendingSend> {
    let locked = locked(core).unwrap_or_default();
    core.pending().into_iter().filter(|p| !locked.contains(&p.to)).collect()
}

async fn pending(State(core): S) -> Json<Value> {
    Json(json!(open_pending(&core)))
}

#[derive(Deserialize)]
struct ApproveB {
    approve: bool,
}

async fn answer_pending(State(core): S, Path(id): Path<u64>, Json(b): Json<ApproveB>) -> Out {
    core.resolve_pending(id, b.approve).await?;
    Ok(Json(json!({"ok": true})))
}

async fn log(State(core): S) -> Out {
    // it only has names, so a locked chat's name is what gives it away
    let locked: Vec<String> = locked(&core)?.iter().map(|j| core.display_name(j)).filter(|n| !n.is_empty()).collect();
    let list = core.store.recent_audit(200)?;
    Ok(Json(json!(list.iter().filter(|a| !locked.iter().any(|n| a.detail.contains(n))).collect::<Vec<_>>())))
}

#[derive(Deserialize)]
struct SettingsB {
    language: Option<String>,
    agent_mode: Option<AgentMode>,
    sends: Option<u32>,
    webhooks: Option<Vec<String>>,
    /// "" removes it. It's never sent back.
    ai_key: Option<String>,
}

async fn settings(State(core): S, Json(b): Json<SettingsB>) -> Out {
    if let Some(bad) = b.webhooks.iter().flatten().find(|u| !(u.starts_with("https://") || u.starts_with("http://"))) {
        return Err(anyhow!("'{bad}' must start with https://").into());
    }
    core.update_config(|c| {
        if let Some(l) = b.language.filter(|l| l == "en" || l == "he") {
            c.language = l;
        }
        if let Some(m) = b.agent_mode {
            c.agent_mode = m;
        }
        if let Some(n) = b.sends {
            c.agent_sends_per_minute = n.clamp(1, 1000);
        }
        if let Some(w) = b.webhooks {
            c.webhooks = w;
        }
        if let Some(k) = b.ai_key {
            c.ai_api_key = k.trim().to_string();
        }
    });
    core.audit(&Actor::Human, "changed settings", "on the web page");
    Ok(Json(json!({"ok": true})))
}

async fn token(State(core): S) -> Json<Value> {
    Json(json!({"token": core.cfg().api_token}))
}

async fn new_token(State(core): S) -> Json<Value> {
    core.update_config(|c| c.api_token = crate::core::random_token());
    core.audit(&Actor::Human, "new agent token", "");
    token(State(core)).await
}

#[derive(Deserialize)]
struct LinkB {
    /// Digits with the country code.
    phone: String,
}

/// Link by phone number: the code to type on the phone, for when there's no second screen to scan.
async fn link(State(core): S, Json(b): Json<LinkB>) -> Out {
    Ok(Json(json!({"code": core.wa.link_by_phone(&b.phone).await?})))
}

async fn unlink(State(core): S) -> Out {
    core.logout().await?;
    Ok(Json(json!({"ok": true})))
}

// ------------------------------------------------------------------ the desktop app

#[derive(Deserialize)]
struct HereB {
    /// Seconds since you last touched that device.
    idle: u64,
}

async fn here(Json(b): Json<HereB>) -> Json<Value> {
    crate::away::seen(b.idle);
    Json(json!({"ok": true}))
}

#[derive(Deserialize)]
struct RunB {
    on: bool,
    /// The conversations flows are in right now, so they go on where they were.
    runs: Option<crate::flowrun::Runs>,
}

/// Flows run in one place at a time: the desktop app hands them over, or takes them back.
async fn run(State(core): S, Json(b): Json<RunB>) -> Out {
    if b.on {
        if !matches!(core.conn_state(), ConnState::Connected { .. }) {
            return Err(anyhow!("this server isn't linked to WhatsApp yet").into());
        }
        if let Some(r) = b.runs {
            core.runs.change(|x| *x = r);
        }
    }
    core.update_config(|c| c.runs_here = b.on);
    core.audit(&Actor::Human, if b.on { "flows run on the server" } else { "flows don't run on the server" }, "");
    Ok(Json(json!({"runs_here": b.on, "runs": core.runs.get().clone()})))
}

#[derive(Deserialize)]
struct SyncQ {
    #[serde(default)]
    rev: String,
    /// The last notice the app has shown.
    #[serde(default)]
    seen: u64,
    /// It keeps your Claude key here too.
    #[serde(default)]
    key: bool,
    /// Seconds since you last touched that PC.
    idle: Option<u64>,
}

async fn sync_get(State(core): S, Query(q): Query<SyncQ>) -> Json<Value> {
    if let Some(ago) = q.idle {
        crate::away::seen(ago);
    }
    let items = crate::sync::gather(&core, q.key);
    let rev = crate::sync::rev(&items);
    let news: Vec<Notice> = core.web.get().notices.iter().filter(|n| n.id > q.seen).cloned().collect();
    Json(json!({
        "format": crate::sync::FORMAT, "version": env!("CARGO_PKG_VERSION"), "era": core.web.get().era,
        "items": if rev == q.rev { Value::Null } else { json!(items) }, "rev": rev,
        "connection": connection(&core), "runs_here": core.cfg().runs_here, "runs": core.runs.get().clone(), "notices": news, "pending": core.pending(), "missing": crate::sync::missing(&items),
    }))
}

#[derive(Deserialize)]
struct SyncB {
    format: u32,
    /// What the list looked like when the app read it.
    if_rev: String,
    #[serde(default)]
    key: bool,
    items: crate::sync::Items,
}

async fn sync_put(State(core): S, Json(b): Json<SyncB>) -> Response {
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = ONE.lock().await;
    if b.format != crate::sync::FORMAT {
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"error": "other version", "format": crate::sync::FORMAT}))).into_response();
    }
    let rev = crate::sync::rev(&crate::sync::gather(&core, b.key));
    if rev != b.if_rev {
        return (StatusCode::CONFLICT, Json(json!({"error": "it changed in the meantime", "rev": rev}))).into_response();
    }
    if let Err(e) = crate::sync::apply(&core, &b.items) {
        return Oops(e).into_response();
    }
    let items = crate::sync::gather(&core, b.key);
    Json(json!({"rev": crate::sync::rev(&items), "missing": crate::sync::missing(&items)})).into_response()
}

/// A file one of your flows sends.
async fn file_get(State(core): S, Path(sha): Path<String>, headers: HeaderMap) -> Result<Response, Oops> {
    let path = crate::sync::local_file(&crate::sync::gather(&core, false), &sha).ok_or_else(|| anyhow!("no such file"))?;
    give(path, &headers, Some("file".into())).await
}

async fn file_put(State(core): S, Path(sha): Path<String>, body: Body) -> Out {
    let Some(to) = crate::sync::copy_of(&sha) else { return Err(anyhow!("not a fingerprint").into()) };
    let dir = core.data_dir.join("files");
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!("{}.part", crate::automation::next_id()));
    let got = take_in(body, &tmp, crate::sync::MAX_FILE).await?;
    if got != sha {
        let _ = std::fs::remove_file(&tmp);
        return Err(anyhow!("the file arrived damaged").into());
    }
    std::fs::rename(&tmp, &to)?;
    Ok(Json(json!({"ok": true})))
}

// ------------------------------------------------------------------ live

async fn events(State(core): S, axum::Extension(me): axum::Extension<Session>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |s| pump(core, me, s))
}

async fn pump(core: Arc<Core>, me: Session, mut socket: WebSocket) {
    use tokio::sync::broadcast::error::RecvError;
    let mut rx = core.events.subscribe();
    let mut beat = tokio::time::interval(Duration::from_secs(25));
    loop {
        tokio::select! {
            ev = rx.recv() => {
                let open = unlocked(&me.hash);
                let v = UNLOCKED.sync_scope(open, || Some(match ev {
                    Ok(AppEvent::Message(m)) if open_chat(&core, &m.chat_jid).is_ok() => json!({"type": "message", "message": show(&core, &m), "chat_name": core.display_name(&m.chat_jid), "tell": crate::webmore::worth_telling(&core, &m)}),
                    Ok(AppEvent::Connection(_)) => json!({"type": "connection", "connection": connection(&core)}),
                    Ok(AppEvent::Typing { chat, who: w, typing }) if open_chat(&core, &chat).is_ok() => json!({"type": "typing", "chat": chat, "who": who(&core, &w)["name"], "typing": typing}),
                    Ok(AppEvent::Message(_) | AppEvent::Typing { .. } | AppEvent::Audit | AppEvent::Update) => return None,
                    Ok(ev) => {
                        let v = json!(ev);
                        if [&v["chat"], &v["jid"]].iter().filter_map(|c| c.as_str()).any(|c| open_chat(&core, c).is_err()) { return None }
                        v
                    }
                    // more than it could follow: the page reads everything again
                    Err(RecvError::Lagged(_)) => json!({"type": "chats_changed"}),
                    Err(RecvError::Closed) => Value::Null,
                }));
                let Some(v) = v else { continue };
                if v.is_null() { break }
                if socket.send(WsMessage::Text(v.to_string().into())).await.is_err() { break }
            }
            _ = beat.tick() => {
                // signed out from another device
                if !core.web.get().sessions.iter().any(|s| s.hash == me.hash) { break }
                if socket.send(WsMessage::Ping(Default::default())).await.is_err() { break }
            }
            m = socket.recv() => match m {
                Some(Ok(WsMessage::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            }
        }
    }
    crate::webmore::unfollow(&me.hash);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(part("bytes=0-99", 1000), Some((0, 99)));
        assert_eq!(part("bytes=900-", 1000), Some((900, 999)));
        assert_eq!(part("bytes=-100", 1000), Some((900, 999)));
        assert_eq!(part("bytes=0-99999", 1000), Some((0, 999)));
        assert_eq!(part("bytes=1000-", 1000), None);
        assert_eq!(part("bytes=5-2", 1000), None);
        assert_eq!(part("bytes=0-", 0), None);
    }

    #[test]
    fn base64_is_the_ordinary_kind() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(crate::tools::base64_decode(&base64(&[0, 255, 7, 200])).unwrap(), [0, 255, 7, 200]);
    }

    #[test]
    fn passwords() {
        let h = hash_password("correct horse").unwrap();
        assert!(h.starts_with("$argon2id$") && check_password("correct horse", &h));
        assert!(!check_password("correct horsf", &h) && !check_password("", &h) && !check_password("x", ""));
        assert!(hash_password("short").is_err());
    }

    /// Every file the page loads is served, and every text it shows has its Hebrew.
    #[test]
    fn the_page_is_whole() {
        let file = |name: &str| FILES.iter().find(|f| f.0 == name).unwrap_or_else(|| panic!("{name} isn't served")).2;
        let scripts: Vec<&str> = file("index.html").split("<script src=\"/").skip(1).map(|s| s.split('"').next().unwrap()).collect();
        assert!(scripts.last() == Some(&"app.js") && scripts.len() == FILES.iter().filter(|f| f.0.ends_with(".js")).count());
        let hebrew = file("he.js");
        for name in scripts.into_iter().filter(|n| !matches!(*n, "he.js" | "emoji.js")) {
            for call in ["T(\"", "N(\""] {
                let code = file(name);
                for (at, _) in code.match_indices(call) {
                    if code[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_') { continue }
                    let text = code[at + 3..].split('"').next().unwrap();
                    if text.ends_with('\\') { continue } // it goes on after a quote mark
                    assert!(!text.contains(char::is_alphabetic) || hebrew.contains(&format!("\"{text}\":")), "{name}: no Hebrew for {text:?} (run tools/web_texts.py)");
                }
            }
        }
    }

    fn ask(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String, String) {
        use std::io::{Read, Write};
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let mut req = format!("{method} {path} HTTP/1.1\r\nHost: k.test\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
        if !body.is_empty() && !headers.iter().any(|h| h.0.eq_ignore_ascii_case("content-type")) {
            req.push_str("Content-Type: application/json\r\n");
        }
        headers.iter().for_each(|(k, v)| req.push_str(&format!("{k}: {v}\r\n")));
        s.write_all(format!("{req}\r\n{body}").as_bytes()).unwrap();
        let mut out = Vec::new();
        s.read_to_end(&mut out).unwrap();
        let out = String::from_utf8_lossy(&out).into_owned();
        let (head, body) = out.split_once("\r\n\r\n").unwrap_or((&out, ""));
        (head[9..12].parse().unwrap(), head.to_lowercase(), body.to_string())
    }

    /// The door from outside: what opens it, what doesn't, and what two Kestrels say to each other.
    #[test]
    fn only_you_come_in() {
        let dir = std::env::temp_dir().join(format!("kestrel-web-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let core = Core::new(dir.clone(), rt.handle().clone()).unwrap();
        let hidden = "15550001111@s.whatsapp.net";
        let row = |chat: &'static str, id: &'static str, text: &'static str| crate::store::NewMessage { chat_jid: chat, id, sender: chat, sender_name: "Dana", ts: 1_760_000_000, kind: "text", text, ..Default::default() };
        core.store.insert_messages(&[row("15550002222@s.whatsapp.net", "M1", "lunch <b>today</b>?"), row(hidden, "M2", "lunch secret")], true).unwrap();
        core.store.set_chat_flag(hidden, "locked", 1).unwrap();
        let listener = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let port = listener.local_addr().unwrap().port();
        rt.spawn(crate::api::serve_on(core.clone(), listener));
        let get = |path: &str, h: &[(&str, &str)]| ask(port, "GET", path, h, "");

        // without a password there's nothing to try
        assert_eq!(ask(port, "POST", "/web/login", &[("Origin", "http://k.test")], r#"{"password":""}"#).0, 401);
        core.web.change(|d| d.password = hash_password("correct horse").unwrap());
        let (code, head, page) = get("/", &[]);
        assert!(code == 200 && head.contains("frame-ancestors 'none'") && page.contains("app.js"));
        for p in ["/web/api/state", "/web/api/chats", "/web/api/token", "/web/api/sync", "/web/api/media/a/b"] {
            assert_eq!(get(p, &[]).0, 401, "{p}");
        }
        // the agents' token doesn't open your side, nor yours theirs
        let agents = format!("Bearer {}", core.cfg().api_token);
        assert_eq!(get("/api/status", &[("Authorization", &agents)]).0, 200);
        assert_eq!(get("/web/api/state", &[("Authorization", &agents)]).0, 401);

        assert_eq!(ask(port, "POST", "/web/login", &[("Origin", "http://k.test")], r#"{"password":"wrong password"}"#).0, 401);
        assert_eq!(ask(port, "POST", "/web/login", &[("Origin", "http://evil.test")], r#"{"password":"correct horse"}"#).0, 403);
        let (code, head, _) = ask(port, "POST", "/web/login", &[("Origin", "http://k.test"), ("X-Forwarded-Proto", "https"), ("User-Agent", "Mozilla/5.0 (Linux; Android 16) Chrome/140")], r#"{"password":"correct horse"}"#);
        let cookie = head.lines().find_map(|l| l.strip_prefix("set-cookie: ")).unwrap().to_string();
        assert!(code == 200 && ["httponly", "samesite=strict", "secure"].iter().all(|w| cookie.contains(w)), "{cookie}");
        let c = cookie.split(';').next().unwrap();
        assert!(!std::fs::read_to_string(dir.join("web.json")).unwrap().contains(c.split('=').nth(1).unwrap()), "only its hash is on the disk");
        assert_eq!(core.web.get().sessions[0].name, "Chrome on Android");
        assert_eq!(get("/web/api/state", &[("Cookie", c)]).0, 200);
        assert_eq!(get("/api/status", &[("Cookie", c)]).0, 401);

        // another site can make your browser send the cookie, but not our header
        assert_eq!(ask(port, "POST", "/web/api/token", &[("Cookie", c)], "{}").0, 403);
        let old = core.cfg().api_token;
        assert_eq!(ask(port, "POST", "/web/api/token", &[("Cookie", c), ("X-Kestrel", "1")], "{}").0, 200);
        assert_ne!(core.cfg().api_token, old);

        // the locked chat isn't there, however you ask
        let list = get("/web/api/chats", &[("Cookie", c)]).2;
        assert!(list.contains("15550002222") && !list.contains("15550001111"));
        assert!(!get("/web/api/find?q=lunch", &[("Cookie", c)]).2.contains("secret"));
        assert_eq!(get(&format!("/web/api/messages?chat={hidden}"), &[("Cookie", c)]).0, 400);
        assert_eq!(ask(port, "POST", "/web/api/tool/get_board", &[("Cookie", c), ("X-Kestrel", "1")], "{}").0, 400);
        assert_eq!(ask(port, "POST", "/web/api/tool/get_chat_card", &[("Cookie", c), ("X-Kestrel", "1")], &format!(r#"{{"chat":"{hidden}"}}"#)).0, 400);
        assert!(get("/web/api/messages?chat=15550002222@s.whatsapp.net", &[("Cookie", c)]).2.contains("lunch <b>today"));

        // nor through anything else the page can ask for
        let more = |name: &str, body: &str| ask(port, "POST", &format!("/web/api/do/{name}"), &[("Cookie", c), ("X-Kestrel", "1")], body);
        assert_eq!(ask(port, "POST", "/web/api/do/marks", &[("Cookie", c)], "{}").0, 403, "without our header");
        assert_eq!(more("no_such_thing", "{}").0, 400);
        for name in ["info", "common", "files", "follow", "receipts", "played", "pin_for", "report_admins", "group_label", "group_reported", "highlight", "report", "fact_delete", "ai"] {
            let (code, _, body) = more(name, &format!(r#"{{"chat":"{hidden}","id":"M2","what":"summary","key":"x","label":"x","days":1,"on":true}}"#));
            assert!(code == 400 && body.contains("locked"), "{name}: {code} {body}");
        }
        let (code, _, body) = more("send", &format!(r#"{{"to":"{hidden}","text":"x"}}"#));
        assert!(code == 400 && body.contains("locked"), "send: {code} {body}");
        // both chats have a star, a card and a call: the open one's show, the locked one's don't
        for (i, (chat, id)) in [("15550002222@s.whatsapp.net", "M1"), (hidden, "M2")].into_iter().enumerate() {
            core.store.set_starred(chat, id, true).unwrap();
            core.store.add_call(&crate::store::Call { id: format!("C{i}"), jid: chat.into(), name: String::new(), ts: 1_760_000_000, missed: false, video: false, from_me: false, secs: 0 }).unwrap();
            core.desk.change(|d| d.cards.insert(chat.into(), crate::desk::Card { note: "about secret".into(), stage: "New".into(), ..Default::default() }));
        }
        for name in ["board", "calls", "starred"] {
            let (code, _, body) = more(name, "{}");
            assert!(code == 200 && body.contains("15550002222") && !body.contains("15550001111") && !body.contains("lunch secret"), "{name}: {code} {body}");
        }
        core.desk.change(|d| d.cards.clear());

        // your password opens them for this sign-in, and they shut again
        let unlock = |password: &str| ask(port, "POST", "/web/api/unlock", &[("Cookie", c), ("X-Kestrel", "1")], &json!({"password": password}).to_string()).0;
        let sees = || get(&format!("/web/api/messages?chat={hidden}"), &[("Cookie", c)]).0;
        assert_eq!((unlock("correct horsf"), sees()), (400, 400));
        assert_eq!((unlock("correct horse"), sees()), (200, 200));
        let other = ask(port, "POST", "/web/login", &[("Origin", "http://k.test")], r#"{"password":"correct horse"}"#).1;
        let other = other.lines().find_map(|l| l.strip_prefix("set-cookie: ")).unwrap().split(';').next().unwrap().to_string();
        assert_eq!(get(&format!("/web/api/messages?chat={hidden}"), &[("Cookie", &other)]).0, 400, "only where you typed it");
        assert_eq!((unlock(""), sees()), (200, 400));

        // a file that didn't change isn't sent again
        let (code, head, _) = get("/base.js", &[]);
        let tag = head.lines().find_map(|l| l.strip_prefix("etag: ")).unwrap().to_string();
        assert_eq!(code, 200);
        let (code, _, body) = get("/base.js", &[("If-None-Match", &tag)]);
        assert!(code == 304 && body.is_empty());

        // the desktop app
        let (_, _, body) = ask(port, "POST", "/web/login", &[], r#"{"password":"correct horse","app":true,"name":"My PC"}"#);
        let bearer = format!("Bearer {}", serde_json::from_str::<Value>(&body).unwrap()["token"].as_str().unwrap());
        let app = [("Authorization", bearer.as_str())];
        let v: Value = serde_json::from_str(&get("/web/api/sync", &app).2).unwrap();
        let rev = v["rev"].as_str().unwrap().to_string();
        let mut items: crate::sync::Items = serde_json::from_value(v["items"].clone()).unwrap();
        assert!(serde_json::from_str::<Value>(&get(&format!("/web/api/sync?rev={rev}"), &app).2).unwrap()["items"].is_null(), "nothing new, nothing sent");
        items.insert("card/15550002222@s.whatsapp.net".into(), json!({"note": "from the PC"}));
        let put = |if_rev: &str, format: u32, items: &crate::sync::Items| ask(port, "PUT", "/web/api/sync", &app, &json!({"format": format, "if_rev": if_rev, "items": items}).to_string());
        assert_eq!(put("something else", crate::sync::FORMAT, &items).0, 409);
        assert_eq!(put(&rev, 999, &items).0, 422);
        assert_eq!(put(&rev, crate::sync::FORMAT, &items).0, 200);
        assert_eq!(core.desk.get().card("15550002222@s.whatsapp.net").note, "from the PC");
        // it isn't linked, so it can't take the flows over
        assert_eq!(ask(port, "POST", "/web/api/run", &app, r#"{"on":true}"#).0, 400);
        assert_eq!(ask(port, "PUT", &format!("/web/api/file/{}", "a".repeat(64)), &app, "not what it says").0, 400);
        assert_eq!(ask(port, "PUT", "/web/api/file/..%2F..%2Fconfig.json", &app, "x").0, 400);

        // a new password signs the others out
        assert_eq!(ask(port, "POST", "/web/api/password", &[("Cookie", c), ("X-Kestrel", "1")], r#"{"old":"correct horse","new":"battery staple"}"#).0, 200);
        assert_eq!(get("/web/api/state", &app).0, 401);
        assert_eq!(get("/web/api/state", &[("Cookie", c)]).0, 200);
        // and guessing is slow
        let mut last = 0;
        for _ in 0..14 {
            last = ask(port, "POST", "/web/login", &[], r#"{"password":"guess guess","app":true}"#).0;
            if last == 429 { break }
        }
        assert_eq!(last, 429);
        // also when they all come at once
        core.wrong_tries.lock().unwrap().clear();
        let all: Vec<_> = (0..30).map(|_| std::thread::spawn(move || ask(port, "POST", "/web/login", &[], r#"{"password":"guess guess","app":true}"#).0)).collect();
        let seen = all.into_iter().map(|t| t.join().unwrap()).filter(|c| *c == 401).count();
        assert_eq!(seen, 12);
        drop(core);
        rt.shutdown_background();
        let _ = std::fs::remove_dir_all(dir);
    }
}
