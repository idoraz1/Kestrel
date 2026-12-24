//! Calls on a server: nobody can pick up there. It only notices the ones nobody answered,
//! because a missed call can start a flow. (The desktop app has `calls.rs` in this place.)

use std::sync::Mutex;

use anyhow::{Result, anyhow};
use whatsapp_rust::voip::CallLinkMedia;
use whatsapp_rust::wacore::types::call::{CallAction, IncomingCall};

use crate::core::{AppEvent, Core};

/// Calls ringing now: their id and chat.
static RINGING: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

fn take(call_id: &str) -> Option<String> {
    let mut r = RINGING.lock().ok()?;
    let i = r.iter().position(|x| x.0 == call_id)?;
    Some(r.remove(i).1)
}

pub fn on_signal(core: &Core, c: &IncomingCall) {
    match &c.action {
        CallAction::Offer { call_id, group_jid, .. } => {
            // old offers replayed from the offline queue aren't ringing anymore
            if c.offline || c.call_ended {
                return;
            }
            let jid = group_jid.as_ref().map(|g| g.to_non_ad_string()).unwrap_or_else(|| core.canon(&c.from.to_non_ad_string()));
            if let Ok(mut r) = RINGING.lock() {
                r.retain(|x| x.0 != *call_id);
                r.push((call_id.clone(), jid.clone()));
                let n = r.len();
                r.drain(..n.saturating_sub(50));
            }
            core.emit(AppEvent::Call { jid, state: "ringing".into() });
        }
        CallAction::Terminate { .. } | CallAction::Reject { .. } => {
            if let Some(jid) = take(c.action.call_id()) {
                core.emit(AppEvent::Call { jid, state: "missed".into() });
            }
        }
        _ => {}
    }
}

/// Answered or declined on another device.
pub fn on_elsewhere(core: &Core, call_id: &str) {
    if let Some(jid) = take(call_id) {
        core.emit(AppEvent::Call { jid, state: "elsewhere".into() });
    }
}

/// Make a link anyone can join the call with.
pub async fn create_link(core: &Core, with_video: bool) -> Result<String> {
    let client = core.wa.client()?;
    let media = if with_video { CallLinkMedia::Video } else { CallLinkMedia::Audio };
    Ok(client.voip().create_call_link(media).await.map_err(|e| anyhow!("{e}"))?.url())
}
