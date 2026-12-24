//! The agent API (bearer-token protected; on your PC only programs on the same PC reach it):
//!   REST      /api/...           plain JSON for scripts and workflow tools
//!   Tools     /api/tools         every MCP tool over REST: GET lists them,
//!                                POST /api/tools/{name} runs one (JSON arguments)
//!   WebSocket /api/events        live push of every AppEvent
//!   MCP       /mcp               Model Context Protocol (streamable HTTP) for AI agents
//!   Webhooks  config.webhooks    POST of every new message

use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::ws::{Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::core::{Actor, Core};
use crate::store::Message;

type S = State<Arc<Core>>;

pub async fn serve(core: Arc<Core>) {
    let addr = address(&core);
    match tokio::net::TcpListener::bind(addr).await {
        Ok(listener) => {
            log::info!("agent API and web page on http://{addr}");
            serve_on(core, listener).await;
        }
        Err(e) => log::error!("could not bind agent API on {addr}: {e}"),
    }
}

/// Your PC answers only itself. A server is there to be reached: KESTREL_LISTEN ("0.0.0.0:7777")
/// or PORT, which most hosts set, say where.
pub fn address(core: &Core) -> SocketAddr {
    let port = core.cfg().api_port;
    let set = |k: &str| std::env::var(k).ok();
    if let Some(a) = set("KESTREL_LISTEN").and_then(|a| a.parse().ok()) {
        return a;
    }
    if crate::web::is_server() {
        return SocketAddr::from(([0, 0, 0, 0], set("PORT").and_then(|p| p.parse().ok()).unwrap_or(port)));
    }
    SocketAddr::from(([127, 0, 0, 1], port))
}

pub async fn serve_on(core: Arc<Core>, listener: tokio::net::TcpListener) {
    let agents = Router::new()
        .route("/api/status", get(status))
        .route("/api/chats", get(chats))
        .route("/api/chats/{jid}/messages", get(messages))
        .route("/api/search", get(search))
        .route("/api/contacts", get(contacts))
        .route("/api/send", post(send))
        .route("/api/read", post(read))
        .route("/api/react", post(react))
        .route("/api/pending", get(pending))
        .route("/api/events", get(events_ws))
        .route("/api/tools", get(tool_list))
        .route("/api/tools/{name}", post(tool_call))
        .route("/mcp", post(crate::mcp::handle).get(mcp_get))
        .layer(middleware::from_fn_with_state(core.clone(), auth));
    let app = agents.merge(crate::web::routes(core.clone())).with_state(core);
    if let Err(e) = axum::serve(listener, app).await {
        log::error!("API server stopped: {e}");
    }
}

/// Compares the fingerprints, so how long it takes says nothing about the token.
fn same(a: &str, b: &str) -> bool {
    use sha2::Digest;
    sha2::Sha256::digest(a.as_bytes()) == sha2::Sha256::digest(b.as_bytes())
}

async fn auth(State(core): S, req: Request, next: Next) -> Response {
    let token = core.cfg().api_token;
    let header_ok = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|t| same(t, &token));
    // Browsers can't set headers on WebSocket upgrades, so allow ?token= there.
    let query_ok = req
        .uri()
        .query()
        .is_some_and(|q| q.split('&').filter_map(|kv| kv.strip_prefix("token=")).any(|t| same(t, &token)));
    if header_ok || query_ok {
        next.run(req).await
    } else {
        (StatusCode::UNAUTHORIZED, Json(json!({"error": "missing or wrong bearer token"}))).into_response()
    }
}

pub fn agent_name(headers: &HeaderMap, fallback: &str) -> String {
    headers
        .get("x-agent-name")
        .and_then(|v| v.to_str().ok())
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback)
        .chars()
        .take(40)
        .collect()
}

fn err(e: anyhow::Error) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({"error": e.to_string()}))).into_response()
}

async fn tool_list() -> Response {
    Json(crate::tools::definitions()).into_response()
}

/// Any agent tool, with the same arguments and permissions as over MCP.
async fn tool_call(State(core): S, headers: HeaderMap, Path(name): Path<String>, body: Option<Json<Value>>) -> Response {
    let actor = Actor::Agent(agent_name(&headers, "rest"));
    let args = body.map(|Json(v)| v).unwrap_or_else(|| json!({}));
    match crate::tools::call(&core, &actor, &name, &args).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

async fn status(State(core): S) -> Response {
    let (chats, messages, unread) = core.store.stats().unwrap_or_default();
    Json(json!({
        "connection": core.conn_state(),
        "agent_mode": core.cfg().agent_mode,
        "chats": chats, "messages": messages, "unread": unread,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct ChatsQ {
    #[serde(default)]
    q: String,
    #[serde(default)]
    unread: bool,
    #[serde(default)]
    groups: bool,
    limit: Option<usize>,
}

async fn chats(State(core): S, Query(p): Query<ChatsQ>) -> Response {
    match core.store.list_chats(&p.q, p.unread, p.groups, p.limit.unwrap_or(50).min(1000)) {
        Ok(v) => Json(crate::notice::readable_chats(&core, v)).into_response(),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
struct MsgsQ {
    limit: Option<usize>,
    before: Option<i64>,
}

async fn messages(State(core): S, Path(jid): Path<String>, Query(p): Query<MsgsQ>) -> Response {
    let jid = match core.resolve_recipient(&jid) {
        Ok(j) => j,
        Err(e) => return err(e),
    };
    match core.store.messages(&jid, p.limit.unwrap_or(50).min(1000), p.before) {
        Ok(v) => Json(crate::notice::readable(&core, v)).into_response(),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
struct SearchQ {
    q: String,
    chat: Option<String>,
    limit: Option<usize>,
}

async fn search(State(core): S, Query(p): Query<SearchQ>) -> Response {
    match core.store.search(&p.q, p.chat.as_deref(), p.limit.unwrap_or(50).min(500)) {
        Ok(v) => Json(crate::notice::readable(&core, v)).into_response(),
        Err(e) => err(e),
    }
}

async fn contacts(State(core): S, Query(p): Query<ChatsQ>) -> Response {
    match core.store.find_contacts(&p.q, p.limit.unwrap_or(50).min(1000)) {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
struct SendB {
    to: String,
    text: String,
}

async fn send(State(core): S, headers: HeaderMap, Json(b): Json<SendB>) -> Response {
    let actor = Actor::Agent(agent_name(&headers, "rest"));
    match core.send_text(actor, &b.to, &b.text).await {
        Ok(o) => Json(o).into_response(),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
struct ReadB {
    chat: String,
}

async fn read(State(core): S, headers: HeaderMap, Json(b): Json<ReadB>) -> Response {
    match core.mark_read(Actor::Agent(agent_name(&headers, "rest")), &b.chat).await {
        Ok(n) => Json(json!({"marked": n})).into_response(),
        Err(e) => err(e),
    }
}

#[derive(Deserialize)]
struct ReactB {
    chat: String,
    message_id: String,
    emoji: String,
}

async fn react(State(core): S, headers: HeaderMap, Json(b): Json<ReactB>) -> Response {
    match core.react(Actor::Agent(agent_name(&headers, "rest")), &b.chat, &b.message_id, &b.emoji).await {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => err(e),
    }
}

async fn pending(State(core): S) -> Response {
    Json(core.pending()).into_response()
}

async fn mcp_get() -> Response {
    // We answer every MCP request inline; no server-initiated SSE stream.
    StatusCode::METHOD_NOT_ALLOWED.into_response()
}

async fn events_ws(State(core): S, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| pump_events(core, socket))
}

async fn pump_events(core: Arc<Core>, mut socket: WebSocket) {
    let mut rx = core.events.subscribe();
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(ev) => {
                    let Ok(txt) = serde_json::to_string(&ev) else { continue };
                    if socket.send(WsMessage::Text(txt.into())).await.is_err() { break }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            },
            incoming = socket.recv() => match incoming {
                Some(Ok(WsMessage::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            }
        }
    }
}

/// POST each new message to every configured webhook URL (fire and forget).
pub fn fire_webhooks(core: &Core, msg: &Message) {
    let mut hooks = core.cfg().webhooks;
    if !core.runs_here() {
        // your server calls the others; only this PC reaches the ones at home
        hooks.retain(|u| crate::net::at_home(u));
    }
    if hooks.is_empty() {
        return;
    }
    let body: Value = json!({"type": "message", "message": msg, "chat_name": core.display_name(&msg.chat_jid)});
    let body = body.to_string();
    core.rt.spawn_blocking(move || {
        let agent = crate::net::agent(20);
        for url in hooks {
            if let Err(e) = agent.post(&url).header("content-type", "application/json").send(&body) {
                log::warn!("webhook {url} failed: {e}");
            }
        }
    });
}
