//! Minimal, dependency-free MCP server (JSON-RPC 2.0 over streamable HTTP).
//! Every response is returned inline as JSON, which the spec allows.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{Value, json};

use crate::core::{Actor, Core};

const PROTOCOL_VERSION: &str = "2025-06-18";

const INSTRUCTIONS: &str = "Kestrel gives you the user's real WhatsApp account: read and search \
every chat, send text, files, polls, locations, contacts and events, reply, forward, react, edit, \
delete, star and pin messages, manage chats (archive, mute, pin, lists), groups, status, channels \
and the profile. You can also send message boxes with options, use the user's quick replies, private \
notes, board and reminders, and build flows (automatic conversations made of blocks). Chats and recipients can be given as a JID (e.g. 15551234567@s.whatsapp.net, \
1203...@g.us), a phone number, or a chat/contact name. Timestamps are Unix seconds. \
You are acting as the user: messages you send go out under their name, so be careful and \
never send anything they did not ask for. Check whatsapp_status for the agent mode: \
'read_only' (nothing can change), 'approve' (text waits for the user's approval; other sends \
and destructive actions are refused) or 'full_control' (within a per-minute send limit).";

fn sessions() -> &'static Mutex<HashMap<String, String>> {
    static S: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

pub async fn handle(State(core): State<Arc<Core>>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    let session = headers.get("mcp-session-id").and_then(|v| v.to_str().ok()).map(str::to_string);
    let fallback = session
        .as_ref()
        .and_then(|s| sessions().lock().unwrap().get(s).cloned())
        .unwrap_or_else(|| "mcp".into());
    let agent = crate::api::agent_name(&headers, &fallback);

    let mut new_session = None;
    let reply = if let Value::Array(items) = body {
        let mut out = Vec::new();
        for item in items {
            if let Some(r) = dispatch(&core, &agent, item, &mut new_session).await {
                out.push(r);
            }
        }
        if out.is_empty() { None } else { Some(Value::Array(out)) }
    } else {
        dispatch(&core, &agent, body, &mut new_session).await
    };

    let mut resp = match reply {
        Some(v) => Json(v).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    };
    if let Some(id) = new_session {
        if let Ok(v) = HeaderValue::from_str(&id) {
            resp.headers_mut().insert("mcp-session-id", v);
        }
    }
    resp
}

async fn dispatch(core: &Arc<Core>, agent: &str, req: Value, new_session: &mut Option<String>) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or_default();
    let params = req.get("params").cloned().unwrap_or(Value::Null);
    // Notifications have no id and get no response.
    let id = id?;

    let result: Result<Value, (i64, String)> = match method {
        "initialize" => {
            let client = params.pointer("/clientInfo/name").and_then(Value::as_str).unwrap_or("mcp").to_string();
            let sid = format!("{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
            sessions().lock().unwrap().insert(sid.clone(), client);
            *new_session = Some(sid);
            let version = params.get("protocolVersion").and_then(Value::as_str).unwrap_or(PROTOCOL_VERSION);
            Ok(json!({
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "kestrel", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS,
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            let res = call_tool(core, agent, name, &args).await;
            Ok(match res {
                Ok(v) => json!({ "content": [{ "type": "text", "text": pretty(&v) }], "structuredContent": wrap(v), "isError": false }),
                Err(e) => json!({ "content": [{ "type": "text", "text": format!("Error: {e}") }], "isError": true }),
            })
        }
        _ => Err((-32601, format!("method not found: {method}"))),
    };

    Some(match result {
        Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
        Err((code, msg)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": msg } }),
    })
}

fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

/// structuredContent must be an object.
fn wrap(v: Value) -> Value {
    if v.is_object() { v } else { json!({ "result": v }) }
}

fn tools() -> Value {
    crate::tools::definitions()
}

async fn call_tool(core: &Arc<Core>, agent: &str, name: &str, args: &Value) -> anyhow::Result<Value> {
    crate::tools::call(core, &Actor::Agent(agent.to_string()), name, args).await
}
