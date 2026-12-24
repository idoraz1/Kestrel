//! Automations: away messages, keyword auto-replies, AI replies, and scheduled
//! messages. Runs in the background next to the WhatsApp connection, so it works
//! whether or not the window is open.
//!
//! Safety: rules only answer fresh incoming messages (never history that syncs in
//! after a reconnect), never answer yourself, status, channels or broadcasts, wait a
//! cooldown per chat, and send as an agent, so the Agents settings (full control /
//! approve each send / read only) and the per-minute limit apply to them.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Timelike;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::core::{Actor, AppEvent, ConnState, Core};
use crate::store::Message;

/// One automation rule (stored in config.json).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    pub id: u64,
    pub name: String,
    pub enabled: bool,
    /// "private" (one-to-one chats), "all" (also groups) or "chats" (only `chats`).
    pub scope: String,
    pub chats: Vec<String>,
    /// Reply only when the message contains one of these (case-insensitive). Empty: any message.
    pub keywords: Vec<String>,
    /// "always", "away" (no keyboard/mouse on this PC for 10 minutes) or "hours".
    pub when: String,
    /// For "hours": active from this hour up to (not including) `to_hour`; may wrap past midnight.
    pub from_hour: u32,
    pub to_hour: u32,
    /// "reply" (send `text`) or "ai" (Claude writes the reply, following `text` as instructions).
    pub action: String,
    pub text: String,
    /// Minutes before the same rule answers the same chat again.
    pub cooldown_min: u32,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            enabled: false,
            scope: "private".into(),
            chats: Vec::new(),
            keywords: Vec::new(),
            when: "always".into(),
            from_hour: 18,
            to_hour: 9,
            action: "reply".into(),
            text: String::new(),
            cooldown_min: 60,
        }
    }
}

/// A message to send later (stored in config.json until it goes out).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Scheduled {
    pub id: u64,
    pub chat: String,
    pub chat_name: String,
    pub text: String,
    /// Unix seconds.
    pub at: i64,
}

/// Only messages this fresh trigger a rule: history synced after a reconnect never does.
const FRESH_SECS: i64 = 600;

pub async fn run(core: Arc<Core>) {
    let mut rx = core.events.subscribe();
    let last: Arc<std::sync::Mutex<HashMap<(u64, String), Instant>>> = Arc::default();
    let mut tick = tokio::time::interval(Duration::from_secs(15));
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                // your server answers: this Kestrel only shows it
                Ok(AppEvent::Message(_) | AppEvent::Vote { .. } | AppEvent::Call { .. }) if !core.runs_here() => {}
                Ok(AppEvent::Message(m)) => {
                    let (core, last) = (core.clone(), last.clone());
                    tokio::spawn(async move {
                        if m.from_me {
                            return crate::flowrun::own_message(&core, &m).await;
                        }
                        // a flow that takes the message leaves nothing for the rules
                        if crate::flowrun::message(&core, &m).await || crate::flowrun::opted_out(&core, &m.chat_jid) {
                            return;
                        }
                        if let Some((rule, reply_to)) = pick_rule(&core, &m, &last) {
                            act(&core, &rule, &reply_to).await;
                        }
                    });
                }
                Ok(AppEvent::Vote { chat, poll, voter, options }) => {
                    let core = core.clone();
                    tokio::spawn(async move { crate::flowrun::vote(&core, &chat, &poll, &voter, &options).await });
                }
                Ok(AppEvent::Call { jid, state }) if state == "missed" => {
                    let core = core.clone();
                    tokio::spawn(async move { crate::flowrun::missed_call(&core, &jid).await });
                }
                Err(broadcast::error::RecvError::Closed) => break,
                _ => {}
            },
            _ = tick.tick() => {
                for r in crate::desk::due(&core, chrono::Utc::now().timestamp()) {
                    core.emit(AppEvent::Reminder { chat: r.chat, name: r.chat_name, text: r.text });
                }
                if core.runs_here() {
                    crate::flowrun::tick(&core);
                    send_due(&core).await
                }
            }
        }
    }
}

fn connected(core: &Core) -> bool {
    matches!(core.conn_state(), ConnState::Connected { .. })
}

/// The first enabled rule that should answer this message (and marks its cooldown).
fn pick_rule(core: &Core, m: &Message, last: &std::sync::Mutex<HashMap<(u64, String), Instant>>) -> Option<(Rule, Message)> {
    let chat = m.chat_jid.as_str();
    let person_or_group = chat.ends_with("@s.whatsapp.net") || chat.ends_with("@lid") || chat.ends_with("@g.us");
    if m.from_me || !person_or_group || matches!(m.kind.as_str(), "system" | "reaction" | "protocol") {
        return None;
    }
    if chrono::Utc::now().timestamp() - m.ts > FRESH_SECS || !connected(core) {
        return None;
    }
    let cfg = core.cfg();
    let is_group = chat.ends_with("@g.us");
    let text = m.text.to_lowercase();
    let hour = crate::clock::now().hour();
    for rule in cfg.automations.iter().filter(|r| r.enabled && !r.text.trim().is_empty()) {
        let in_scope = match rule.scope.as_str() {
            "all" => true,
            "chats" => rule.chats.iter().any(|c| c == chat),
            _ => !is_group,
        };
        let keyword_ok = rule.keywords.iter().all(|k| k.trim().is_empty())
            || rule.keywords.iter().any(|k| !k.trim().is_empty() && text.contains(&k.trim().to_lowercase()));
        let time_ok = match rule.when.as_str() {
            "away" => crate::away::away(),
            "hours" => in_hours(hour, rule.from_hour, rule.to_hour),
            _ => true,
        };
        if !(in_scope && keyword_ok && time_ok) {
            continue;
        }
        let key = (rule.id, chat.to_string());
        let cooldown = Duration::from_secs(u64::from(rule.cooldown_min.max(1)) * 60);
        let mut map = last.lock().unwrap();
        if map.get(&key).is_some_and(|t| t.elapsed() < cooldown) {
            continue;
        }
        map.insert(key, Instant::now());
        return Some((rule.clone(), m.clone()));
    }
    None
}

pub fn in_hours(hour: u32, from: u32, to: u32) -> bool {
    if from == to {
        true
    } else if from < to {
        hour >= from && hour < to
    } else {
        hour >= from || hour < to
    }
}

async fn act(core: &Core, rule: &Rule, m: &Message) {
    let actor = Actor::Agent(format!("automation: {}", rule.name));
    let chat_name = core.display_name(&m.chat_jid);
    let reply = match rule.action.as_str() {
        "ai" => {
            let history = core.store.messages(&m.chat_jid, 20, None).unwrap_or_default();
            match crate::ai::auto_reply(core, &rule.text, &chat_name, history).await {
                Ok(Some(r)) => r,
                Ok(None) => return,
                Err(e) => {
                    core.audit(&actor, "automation failed", &format!("{chat_name}: {e}"));
                    return;
                }
            }
        }
        _ => {
            let first = if m.sender_name.is_empty() { chat_name.clone() } else { m.sender_name.clone() };
            let first = first.split_whitespace().next().unwrap_or("").to_string();
            rule.text.replace("{name}", &first)
        }
    };
    if let Err(e) = core.send_text(actor.clone(), &m.chat_jid, &reply).await {
        core.audit(&actor, "automation failed", &format!("{chat_name}: {e}"));
    }
}

async fn send_due(core: &Core) {
    if !connected(core) {
        return;
    }
    let now = chrono::Utc::now().timestamp();
    let due: Vec<Scheduled> = core.cfg().scheduled.into_iter().filter(|s| s.at <= now).collect();
    for s in due {
        // Take it off the list first so a slow send can't go out twice.
        core.update_config(|c| c.scheduled.retain(|x| x.id != s.id));
        if let Err(e) = core.send_text(Actor::Human, &s.chat, &s.text).await {
            core.audit(&Actor::Human, "scheduled message failed", &format!("{}: {e}", s.chat_name));
        }
        core.emit(AppEvent::ChatsChanged);
    }
}

/// A new id: the time in milliseconds, or one more than the last when that's taken.
pub fn next_id() -> u64 {
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = chrono::Utc::now().timestamp_millis() as u64;
    let last = LAST.try_update(std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst, |l| Some(now.max(l + 1))).unwrap_or(0);
    now.max(last + 1)
}

#[cfg(test)]
mod tests {
    use super::in_hours;

    #[test]
    fn hours_wrap_past_midnight() {
        assert!(in_hours(23, 18, 9));
        assert!(in_hours(3, 18, 9));
        assert!(!in_hours(12, 18, 9));
        assert!(in_hours(10, 9, 17));
        assert!(!in_hours(17, 9, 17));
    }
}
