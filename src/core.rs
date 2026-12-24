//! Shared application core. The UI, the REST/WebSocket API and the MCP server
//! all go through the same `Core`, so humans and agents see one consistent
//! state and every action lands in the same audit log.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use crate::store::{Message, Store};
use crate::wa::{ChatAction, WaHandle};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentMode {
    /// Agents can read and act (send, react, mark read) directly.
    FullControl,
    /// Agents can read; anything they send waits for a human to approve it in the UI.
    Approve,
    /// Agents can only read.
    ReadOnly,
}

impl AgentMode {
    pub fn label(self) -> &'static str {
        match self {
            AgentMode::FullControl => "Full control",
            AgentMode::Approve => "Approve sends",
            AgentMode::ReadOnly => "Read only",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub api_port: u16,
    pub api_token: String,
    pub agent_mode: AgentMode,
    /// Max messages agents may send per minute. Protects the number from
    /// looking like spam to WhatsApp's automated ban systems.
    pub agent_sends_per_minute: u32,
    /// URLs that receive a POST with every new message (n8n, Zapier, your own service...).
    pub webhooks: Vec<String>,
    /// UI language and direction: "en" (left-to-right) or "he" (right-to-left).
    /// Independent of the phone's language.
    pub language: String,
    /// Download photos and stickers as soon as they are on screen.
    pub auto_download: bool,
    /// Enter sends; Shift+Enter makes a new line. Off: Ctrl+Enter sends.
    pub enter_sends: bool,
    /// "dark", "light" or "system".
    pub theme: String,
    /// "whatsapp" (familiar WhatsApp colours) or "kestrel" (neutral greys).
    pub style: String,
    /// Desktop notifications for new messages.
    pub notifications: bool,
    /// Include message text in notifications.
    pub notification_previews: bool,
    pub notify_groups: bool,
    /// Pop a toast for every message even when nobody is at the PC (off: one summary on return).
    pub notify_when_away: bool,
    /// Download videos, audio and documents automatically too (photos: `auto_download`).
    pub auto_download_other: bool,
    /// Show emoji-only messages large.
    pub big_emoji: bool,
    /// Show link previews in messages.
    pub link_previews: bool,
    /// Let others see "typing…" while you write.
    pub send_typing: bool,
    /// Claude API key for the AI features (empty: use ANTHROPIC_API_KEY or an `ant auth login` sign-in).
    pub ai_api_key: String,
    /// Claude model for the AI features.
    pub ai_model: String,
    /// Auto-reply rules (see `automation.rs`).
    pub automations: Vec<crate::automation::Rule>,
    /// Messages waiting to be sent at a set time.
    pub scheduled: Vec<crate::automation::Scheduled>,
    /// Send photos in HD by default (the HD switch on the send screen starts here).
    pub hd_photos: bool,
    /// Look for new versions on GitHub and download them (they install when you say so).
    pub auto_update: bool,
    /// Letters fitted to whole pixels (crisp), or drawn softer with more even spacing.
    pub sharp_text: bool,
    /// Chat wallpaper: a name from the wallpaper list ("" or "Default": the theme's own).
    pub wallpaper: String,
    /// Play the Windows notification sound with message toasts.
    pub notification_sound: bool,
    /// Toast when someone reacts to one of your messages.
    pub notify_reactions: bool,
    /// Default disappearing-message timer for new chats (seconds, 0 = off).
    pub default_timer: u32,
    /// App lock: "salt$hash" of the password ("" = off).
    pub app_lock: String,
    /// Lock again after this many idle minutes (0 = only when Kestrel starts).
    pub app_lock_minutes: u32,
    /// When the Calls and Status tabs were last opened: newer missed calls and
    /// status updates show a badge on the rail.
    pub calls_seen: i64,
    pub status_seen: i64,
    /// Groups set to "Notify for: Highlights": only mentions, replies to you
    /// and messages from your saved contacts notify.
    pub highlight_chats: Vec<String>,
    /// Ringtone for incoming calls: "classic", "chime", "pulse", "soft" or "off".
    pub ringtone: String,
    /// Show "Your security code with … changed" notices in chats.
    pub security_notices: bool,
    /// Turn typed emoticons like :) into emoji while you write.
    pub emoji_replace: bool,
    /// Underline misspelled words in the message box (Windows' own spell checker).
    pub spell_check: bool,
    /// Calls: camera, microphone and speakers to use ("" = Windows' default).
    pub call_camera: String,
    pub call_mic: String,
    pub call_speaker: String,
    /// The call window stays above other windows.
    pub call_on_top: bool,
    /// Closing the window leaves Kestrel running beside the clock.
    pub tray: bool,
    /// Emoji you used last, newest first.
    pub recent_emoji: Vec<String>,
    /// Offer matching quick replies above the message box (worked out on this PC).
    pub suggest_replies: bool,
    /// Message boxes may use WhatsApp Business buttons (experimental, see boxes).
    pub biz_buttons: bool,
    /// Flows, auto-replies and scheduled messages run in this Kestrel. Off on your PC while your
    /// always-on server does it, so people never get two answers.
    pub runs_here: bool,
    /// On a server: your time zone, like "Asia/Jerusalem".
    pub time_zone: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            api_port: 7777,
            api_token: random_token(),
            agent_mode: AgentMode::FullControl,
            agent_sends_per_minute: 20,
            webhooks: Vec::new(),
            language: "en".into(),
            auto_download: true,
            enter_sends: true,
            theme: "dark".into(),
            style: "whatsapp".into(),
            notifications: true,
            notification_previews: true,
            notify_groups: true,
            notify_when_away: false,
            auto_download_other: false,
            big_emoji: true,
            link_previews: true,
            send_typing: true,
            ai_api_key: String::new(),
            ai_model: crate::ai::DEFAULT_MODEL.into(),
            automations: Vec::new(),
            scheduled: Vec::new(),
            hd_photos: false,
            auto_update: true,
            sharp_text: true,
            wallpaper: String::new(),
            notification_sound: true,
            notify_reactions: true,
            default_timer: 0,
            app_lock: String::new(),
            app_lock_minutes: 15,
            calls_seen: 0,
            status_seen: 0,
            highlight_chats: Vec::new(),
            ringtone: "classic".into(),
            security_notices: true,
            emoji_replace: true,
            spell_check: true,
            call_camera: String::new(),
            call_on_top: false,
            tray: false,
            recent_emoji: Vec::new(),
            suggest_replies: true,
            biz_buttons: false,
            runs_here: true,
            time_zone: String::new(),
            call_mic: String::new(),
            call_speaker: String::new(),
        }
    }
}

pub fn random_token() -> String {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).expect("the system's random numbers");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl Config {
    pub fn load_or_create(path: &Path) -> Result<Self> {
        if let Ok(raw) = std::fs::read_to_string(path) {
            return Ok(serde_json::from_str(&raw)?);
        }
        let cfg = Config::default();
        cfg.save(path)?;
        Ok(cfg)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        // through a second file, so a crash half way never leaves a broken one
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ConnState {
    Starting,
    /// Waiting for the user to scan this QR payload with their phone.
    Qr { code: String },
    Connecting,
    Connected { me: String },
    LoggedOut,
}

/// Events pushed to the UI, WebSocket clients and webhooks.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AppEvent {
    Connection(ConnState),
    Message(Message),
    ChatsChanged,
    Typing { chat: String, who: String, typing: bool },
    Presence { jid: String, online: bool, last_seen: i64 },
    PendingChanged,
    Audit,
    /// Someone reacted to one of your messages.
    Reaction { chat: String, sender: String, emoji: String, text: String },
    /// A voice call changed: ringing, calling, connected, declined, missed or ended.
    Call { jid: String, state: String },
    /// Someone voted in a poll (their choices now).
    Vote { chat: String, poll: String, voter: String, options: Vec<String> },
    /// A reminder you (or a flow) set for a chat came up, or a flow wants your attention.
    Reminder { chat: String, name: String, text: String },
    /// Something changed about a new version of Kestrel (see `update.rs`).
    Update,
}

/// Approvals that wait on your server have ids from here on.
#[cfg(feature = "desktop")]
pub const FAR: u64 = 1 << 52;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingSend {
    pub id: u64,
    pub to: String,
    pub to_name: String,
    pub text: String,
    pub agent: String,
    pub created: i64,
    /// Sent as a reply to this message (id in `to`), when set.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub reply_to: Option<String>,
}

/// Who is performing an action. Humans bypass agent policy.
#[derive(Debug, Clone)]
pub enum Actor {
    Human,
    Agent(String),
    /// A flow you allowed to send by itself.
    Flow(String),
}

impl Actor {
    fn name(&self) -> String {
        match self {
            Actor::Human => "you".into(),
            Actor::Agent(a) => format!("agent:{a}"),
            Actor::Flow(f) => format!("flow:{f}"),
        }
    }
}

pub struct Core {
    pub store: Store,
    /// Quick replies, message boxes, notes, the board and reminders.
    pub desk: crate::desk::Saved<crate::desk::Desk>,
    /// The flows you built, and the chats they're running in.
    pub flows: crate::desk::Saved<crate::flowrun::Flows>,
    pub runs: crate::desk::Saved<crate::flowrun::Runs>,
    /// The web page's password, who signed in, and news for your PC.
    pub web: crate::desk::Saved<crate::web::Door>,
    /// When someone last typed a wrong password there.
    pub wrong_tries: Mutex<Vec<std::time::Instant>>,
    /// Your always-on server, if you have one (see `link.rs`).
    pub link: crate::desk::Saved<crate::sync::Link>,
    /// Messages that wait for your approval on that server. Their ids start at `FAR`.
    pub far_pending: Mutex<Vec<PendingSend>>,
    pub data_dir: PathBuf,
    pub events: broadcast::Sender<AppEvent>,
    pub config: RwLock<Config>,
    pub conn: RwLock<ConnState>,
    pub wa: WaHandle,
    pub rt: tokio::runtime::Handle,
    pending: Mutex<Vec<PendingSend>>,
    next_pending: Mutex<u64>,
    agent_sends: Mutex<VecDeque<Instant>>,
    /// Hidden ID (LID) -> phone-number JID. Everything is stored under the phone JID when known.
    lids: RwLock<HashMap<String, String>>,
    /// Who people are, until a name changes (`Store::names_rev`).
    people: RwLock<(u64, HashMap<String, Person>)>,
    /// Itself, for work that goes on in the background.
    me: std::sync::Weak<Core>,
}

/// Who someone is, as far as we know.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Person {
    /// The name you saved, or else the one they gave themselves; can be empty.
    pub name: String,
    pub saved: bool,
    /// Digits only; empty when WhatsApp hides the number.
    pub phone: String,
}

impl Person {
    /// For agents and exports: "Dana", "~Dana (+972501234567)" or "+972501234567".
    pub fn plain(&self) -> String {
        match (self.saved || self.name.starts_with('+'), self.name.is_empty(), self.phone.is_empty()) {
            (_, true, _) => self.short(),
            (true, ..) => self.name.clone(),
            (false, _, true) => format!("~{}", self.name),
            (false, _, false) => format!("~{} (+{})", self.name, self.phone),
        }
    }

    /// Just a name, or the number if there's none.
    pub fn short(&self) -> String {
        if !self.name.is_empty() {
            self.name.clone()
        } else if !self.phone.is_empty() {
            format!("+{}", self.phone)
        } else {
            "Unknown contact".into()
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SendOutcome {
    Sent { id: String, to: String },
    PendingApproval { pending_id: u64 },
}

impl Core {
    pub fn new(data_dir: PathBuf, rt: tokio::runtime::Handle) -> Result<Arc<Self>> {
        std::fs::create_dir_all(&data_dir)?;
        let store = Store::open(&data_dir.join("kestrel.db"))?;
        let no_config = !data_dir.join("config.json").exists();
        let config = Config::load_or_create(&data_dir.join("config.json"))?;
        let (events, _) = broadcast::channel(4096);
        let lids = store.lid_map()?.into_iter().collect();
        let core = Arc::new_cyclic(|me| Self {
            me: me.clone(),
            store,
            desk: crate::desk::Saved::open(data_dir.join("desk.json")),
            flows: crate::desk::Saved::open(data_dir.join("flows.json")),
            runs: crate::desk::Saved::open(data_dir.join("flow_runs.json")),
            web: crate::desk::Saved::open(data_dir.join("web.json")),
            wrong_tries: Mutex::new(Vec::new()),
            link: crate::desk::Saved::open(data_dir.join("server.json")),
            far_pending: Mutex::new(Vec::new()),
            data_dir,
            events,
            config: RwLock::new(config),
            conn: RwLock::new(ConnState::Starting),
            wa: WaHandle::default(),
            rt,
            pending: Mutex::new(Vec::new()),
            next_pending: Mutex::new(1),
            agent_sends: Mutex::new(VecDeque::new()),
            lids: RwLock::new(lids),
            people: Default::default(),
        });
        if no_config || core.desk.fresh || core.flows.fresh {
            crate::sync::began_empty(&core, no_config);
        }
        Ok(core)
    }

    pub fn me(&self) -> Option<Arc<Self>> {
        self.me.upgrade()
    }

    /// Map a hidden ID to its phone-number JID when we know it.
    pub fn canon(&self, jid: &str) -> String {
        if jid.ends_with("@lid") {
            if let Some(pn) = self.lids.read().unwrap().get(jid) {
                return pn.clone();
            }
        }
        jid.to_string()
    }

    /// The private (LID) id we know for a phone-number jid, if any.
    pub fn lid_for(&self, pn: &str) -> Option<String> {
        self.lids.read().unwrap().iter().find(|(_, p)| p.as_str() == pn).map(|(l, _)| l.clone())
    }

    /// Learn LID -> phone pairs. New ones are persisted and existing data is merged.
    pub fn learn_lids(&self, pairs: impl IntoIterator<Item = (String, String)>) -> usize {
        let fresh: Vec<(String, String)> = {
            let known = self.lids.read().unwrap();
            pairs
                .into_iter()
                .filter(|(l, p)| l.ends_with("@lid") && p.ends_with("@s.whatsapp.net") && known.get(l) != Some(p))
                .collect()
        };
        if fresh.is_empty() {
            return 0;
        }
        if let Err(e) = self.store.merge_lids(&fresh) {
            log::error!("merging contacts: {e}");
            return 0;
        }
        let n = fresh.len();
        self.lids.write().unwrap().extend(fresh);
        self.emit(AppEvent::ChatsChanged);
        n
    }

    pub fn agent_sends_last_minute(&self) -> usize {
        let q = self.agent_sends.lock().unwrap();
        q.iter().filter(|t| t.elapsed() < Duration::from_secs(60)).count()
    }

    pub fn emit(&self, ev: AppEvent) {
        let _ = self.events.send(ev);
    }

    pub fn set_conn(&self, state: ConnState) {
        // who's me is known only once connected
        self.store.names_changed();
        *self.conn.write().unwrap() = state.clone();
        self.emit(AppEvent::Connection(state));
    }

    pub fn conn_state(&self) -> ConnState {
        self.conn.read().unwrap().clone()
    }

    pub fn cfg(&self) -> Config {
        self.config.read().unwrap().clone()
    }

    /// Whether flows, rules and scheduled messages run in this Kestrel.
    pub fn runs_here(&self) -> bool {
        self.config.read().unwrap().runs_here
    }

    pub fn update_config(&self, f: impl FnOnce(&mut Config)) {
        let mut cfg = self.config.write().unwrap();
        f(&mut cfg);
        if let Err(e) = cfg.save(&self.data_dir.join("config.json")) {
            log::error!("saving config: {e}");
        }
    }

    pub fn audit(&self, actor: &Actor, action: &str, detail: &str) {
        self.store.audit(&actor.name(), action, detail);
        self.emit(AppEvent::Audit);
    }

    // ---------- policy ----------

    pub(crate) fn check_agent_can_act(&self, actor: &Actor) -> Result<()> {
        if let Actor::Agent(_) = actor {
            if self.cfg().agent_mode == AgentMode::ReadOnly {
                bail!("agent mode is read-only: the user has not allowed agents to act");
            }
        }
        Ok(())
    }

    /// Anything an agent sends that other people see, apart from plain text
    /// (which can wait for approval): allowed only in full-control mode, and
    /// counted against the send limit.
    pub(crate) fn agent_send_gate(&self, actor: &Actor, what: &str) -> Result<()> {
        self.check_agent_can_act(actor)?;
        if let Actor::Agent(_) = actor {
            if self.cfg().agent_mode == AgentMode::Approve {
                bail!("agent mode is 'approve sends': only text messages can wait for the user's approval. Ask the user to {what} in Kestrel, or to switch agents to full control");
            }
            self.take_agent_send_slot()?;
        }
        Ok(())
    }

    /// Hard-to-undo actions (delete, leave, block, remove people): full control only.
    pub(crate) fn agent_risky_gate(&self, actor: &Actor, what: &str) -> Result<()> {
        self.check_agent_can_act(actor)?;
        if let Actor::Agent(_) = actor {
            if self.cfg().agent_mode != AgentMode::FullControl {
                bail!("'{what}' needs full control. The user has agents on 'approve sends'; ask them to do it in Kestrel");
            }
        }
        Ok(())
    }

    pub(crate) fn take_agent_send_slot(&self) -> Result<()> {
        let limit = self.cfg().agent_sends_per_minute.max(1) as usize;
        let mut q = self.agent_sends.lock().unwrap();
        let now = Instant::now();
        while q.front().is_some_and(|t| now.duration_since(*t) > Duration::from_secs(60)) {
            q.pop_front();
        }
        if q.len() >= limit {
            bail!("rate limit: agents may send at most {limit} messages per minute (protects the number from spam bans)");
        }
        q.push_back(now);
        Ok(())
    }

    // ---------- recipient resolution ----------

    /// Accepts a JID, a phone number (any formatting) or a chat/contact name.
    pub fn resolve_recipient(&self, to: &str) -> Result<String> {
        let to = to.trim();
        if to.contains('@') {
            return Ok(to.to_string());
        }
        let digits: String = to.chars().filter(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() && digits.len() >= 7 && to.chars().all(|c| c.is_ascii_digit() || " +-()".contains(c)) {
            return Ok(format!("{digits}@s.whatsapp.net"));
        }
        let chats = self.store.list_chats(to, false, false, 10)?;
        let exact: Vec<_> = chats.iter().filter(|c| c.name.eq_ignore_ascii_case(to)).collect();
        match (exact.len(), chats.len()) {
            (1, _) => Ok(exact[0].jid.clone()),
            (0, 1) => Ok(chats[0].jid.clone()),
            (0, 0) => {
                let contacts = self.store.find_contacts(to, 5)?;
                match contacts.len() {
                    1 => Ok(contacts[0].jid.clone()),
                    0 => Err(anyhow!("no chat or contact matches '{to}'")),
                    _ => Err(anyhow!(
                        "'{to}' is ambiguous; candidates: {}",
                        contacts.iter().map(|c| format!("{} ({})", c.name, c.jid)).collect::<Vec<_>>().join(", ")
                    )),
                }
            }
            _ => Err(anyhow!(
                "'{to}' is ambiguous; candidates: {}",
                chats.iter().map(|c| format!("{} ({})", c.name, c.jid)).collect::<Vec<_>>().join(", ")
            )),
        }
    }

    /// Who `jid` is. Kept in memory: every row and bubble asks, on every frame.
    pub fn person(&self, jid: &str) -> Person {
        let rev = self.store.names_rev();
        {
            let kept = self.people.read().unwrap();
            if kept.0 == rev {
                if let Some(p) = kept.1.get(jid) {
                    return p.clone();
                }
            }
        }
        let named = |s: &str| s.chars().any(|c| !(c.is_ascii_digit() || matches!(c, '+' | ' ' | '-' | '(' | ')')));
        let (saved, own, chat) = self.store.names_of(jid);
        let phone = jid.strip_suffix("@s.whatsapp.net").map(|u| u.split(':').next().unwrap_or(u).to_string()).unwrap_or_default();
        let me = self.wa.me().is_some_and(|m| m == jid);
        let p = if !saved.is_empty() {
            Person { name: saved, saved: true, phone }
        } else if named(&chat) {
            Person { name: chat, saved: true, phone }
        } else if named(&own) && !(own.starts_with('+') && !phone.is_empty()) {
            Person { name: own, saved: me, phone }
        } else {
            Person { name: String::new(), saved: false, phone }
        };
        let mut kept = self.people.write().unwrap();
        if kept.0 != rev {
            *kept = (rev, HashMap::new());
        }
        kept.1.insert(jid.to_string(), p.clone());
        p
    }

    pub fn display_name(&self, jid: &str) -> String {
        self.store
            .get_chat(jid)
            .ok()
            .flatten()
            .map(|c| c.name)
            .or_else(|| self.store.contact_name(jid))
            .unwrap_or_else(|| jid.split('@').next().unwrap_or(jid).to_string())
    }

    // ---------- actions ----------

    pub async fn send_text(&self, actor: Actor, to: &str, text: &str) -> Result<SendOutcome> {
        self.send_text_reply(actor, to, text, None).await
    }

    /// Text, optionally as a reply to `reply_to` (a message id in that chat).
    pub async fn send_text_reply(&self, actor: Actor, to: &str, text: &str, reply_to: Option<&str>) -> Result<SendOutcome> {
        if text.trim().is_empty() {
            bail!("message text is empty");
        }
        self.check_agent_can_act(&actor)?;
        let jid = self.resolve_recipient(to)?;
        if let Actor::Agent(agent) = &actor {
            if self.cfg().agent_mode == AgentMode::Approve {
                let id = {
                    let mut n = self.next_pending.lock().unwrap();
                    let id = *n;
                    *n += 1;
                    id
                };
                self.pending.lock().unwrap().push(PendingSend {
                    id,
                    to: jid.clone(),
                    to_name: self.display_name(&jid),
                    text: text.to_string(),
                    agent: agent.clone(),
                    created: chrono::Utc::now().timestamp(),
                    reply_to: reply_to.map(str::to_string),
                });
                self.audit(&actor, "draft", &format!("to {}: {}", self.display_name(&jid), clip(text)));
                self.emit(AppEvent::PendingChanged);
                return Ok(SendOutcome::PendingApproval { pending_id: id });
            }
            self.take_agent_send_slot()?;
        }
        let id = match reply_to {
            Some(q) => {
                let quoted = self.message(&jid, q)?;
                self.wa.reply(self, &quoted, text).await?
            }
            None => self.wa.send_text(self, &jid, text).await?,
        };
        self.audit(&actor, if reply_to.is_some() { "reply" } else { "send" }, &format!("to {}: {}", self.display_name(&jid), clip(text)));
        Ok(SendOutcome::Sent { id, to: jid })
    }

    /// An answer you wrote, sent to the chat you wrote it in. With "Reply privately" that isn't
    /// the chat the quoted message is from.
    pub async fn answer(&self, to: &str, quoted: &Message, text: &str, mentions: &[String]) -> Result<String> {
        let id = self.wa.reply_to(self, quoted, to, text, mentions).await?;
        self.audit(&Actor::Human, "reply", &format!("to {}: {}", self.display_name(to), clip(text)));
        Ok(id)
    }

    pub fn pending(&self) -> Vec<PendingSend> {
        let mut v = self.pending.lock().unwrap().clone();
        v.extend(self.far_pending.lock().unwrap().iter().cloned());
        v
    }

    pub async fn resolve_pending(&self, id: u64, approve: bool) -> Result<()> {
        #[cfg(feature = "desktop")]
        if id >= FAR {
            crate::link::answer_pending(self, id - FAR, approve).await?;
            self.far_pending.lock().unwrap().retain(|p| p.id != id);
            self.emit(AppEvent::PendingChanged);
            return Ok(());
        }
        let item = {
            let mut p = self.pending.lock().unwrap();
            let idx = p.iter().position(|x| x.id == id).ok_or_else(|| anyhow!("no pending message {id}"))?;
            p.remove(idx)
        };
        self.emit(AppEvent::PendingChanged);
        if approve {
            match item.reply_to.as_deref().and_then(|q| self.store.find_message(&item.to, q).ok().flatten()) {
                Some(quoted) => {
                    self.wa.reply(self, &quoted, &item.text).await?;
                }
                None => {
                    self.wa.send_text(self, &item.to, &item.text).await?;
                }
            }
            self.audit(&Actor::Human, "approve", &format!("{}'s message to {}: {}", item.agent, item.to_name, clip(&item.text)));
        } else {
            self.audit(&Actor::Human, "reject", &format!("{}'s message to {}", item.agent, item.to_name));
        }
        Ok(())
    }

    pub async fn mark_read(&self, actor: Actor, chat: &str) -> Result<usize> {
        self.check_agent_can_act(&actor)?;
        let jid = self.resolve_recipient(chat)?;
        let n = self.wa.mark_read(self, &jid).await?;
        self.store.set_unread(&jid, 0)?;
        self.emit(AppEvent::ChatsChanged);
        if matches!(actor, Actor::Agent(_)) {
            self.audit(&actor, "mark_read", &self.display_name(&jid));
        }
        Ok(n)
    }

    /// Favorites are WhatsApp's own: shown at once here, and put back if WhatsApp didn't take it.
    pub async fn set_favorite(&self, actor: Actor, chat: &str, on: bool) -> Result<()> {
        self.check_agent_can_act(&actor)?;
        let jid = self.resolve_recipient(chat)?;
        self.store.set_chat_flag(&jid, "favorite", on as i64)?;
        self.emit(AppEvent::ChatsChanged);
        if let Err(e) = self.wa.set_favorite(self, &jid, on).await {
            self.store.set_chat_flag(&jid, "favorite", !on as i64)?;
            self.emit(AppEvent::ChatsChanged);
            return Err(e);
        }
        if matches!(actor, Actor::Agent(_)) {
            self.audit(&actor, if on { "add favorite" } else { "remove favorite" }, &self.display_name(&jid));
        }
        Ok(())
    }

    pub async fn react(&self, actor: Actor, chat: &str, message_id: &str, emoji: &str) -> Result<()> {
        self.check_agent_can_act(&actor)?;
        let jid = self.resolve_recipient(chat)?;
        let msg = self
            .store
            .find_message(&jid, message_id)?
            .ok_or_else(|| anyhow!("message {message_id} not found in {jid}"))?;
        self.wa.react(&msg, emoji).await?;
        self.audit(&actor, "react", &format!("{emoji} on a message in {}", self.display_name(&jid)));
        Ok(())
    }

    pub(crate) fn message(&self, chat: &str, id: &str) -> Result<Message> {
        self.store.find_message(chat, id)?.ok_or_else(|| anyhow!("message {id} not found in {chat}"))
    }

    pub async fn forward(&self, actor: Actor, chat: &str, message_id: &str, to: &[String]) -> Result<()> {
        self.check_agent_can_act(&actor)?;
        let msg = self.message(chat, message_id)?;
        for t in to {
            self.agent_send_gate(&actor, "forward this message")?;
            let jid = self.resolve_recipient(t)?;
            self.wa.forward(self, &msg, &jid).await?;
            self.audit(&actor, "forward", &format!("to {}: {}", self.display_name(&jid), clip(&msg.text)));
        }
        Ok(())
    }

    pub async fn edit(&self, actor: Actor, chat: &str, message_id: &str, text: &str) -> Result<()> {
        self.check_agent_can_act(&actor)?;
        let msg = self.message(chat, message_id)?;
        if !msg.from_me {
            bail!("only your own messages can be edited");
        }
        self.wa.edit(self, &msg, text).await?;
        self.audit(&actor, "edit", &format!("in {}: {}", self.display_name(chat), clip(text)));
        self.emit(AppEvent::ChatsChanged);
        Ok(())
    }

    /// `everyone`: revoke for all participants (own messages), else delete only here.
    pub async fn delete_message(&self, actor: Actor, chat: &str, message_id: &str, everyone: bool) -> Result<()> {
        self.agent_risky_gate(&actor, "delete a message")?;
        let msg = self.message(chat, message_id)?;
        if everyone {
            self.wa.revoke(self, &msg).await?;
        } else {
            self.wa.delete_for_me(self, &msg).await?;
        }
        self.audit(&actor, if everyone { "delete for everyone" } else { "delete for me" }, &self.display_name(chat));
        self.emit(AppEvent::ChatsChanged);
        Ok(())
    }

    pub async fn star(&self, actor: Actor, chat: &str, message_id: &str, on: bool) -> Result<()> {
        self.check_agent_can_act(&actor)?;
        let msg = self.message(chat, message_id)?;
        self.wa.star(self, &msg, on).await?;
        self.emit(AppEvent::ChatsChanged);
        Ok(())
    }

    pub async fn pin_message(&self, actor: Actor, chat: &str, message_id: &str, on: bool) -> Result<()> {
        self.check_agent_can_act(&actor)?;
        let msg = self.message(chat, message_id)?;
        self.wa.pin_message(&msg, on).await?;
        self.audit(&actor, if on { "pin message" } else { "unpin message" }, &self.display_name(chat));
        Ok(())
    }

    pub async fn chat_action(&self, actor: Actor, chat: &str, action: ChatAction) -> Result<()> {
        if matches!(action, ChatAction::Clear | ChatAction::Delete | ChatAction::Block(true) | ChatAction::Leave) {
            self.agent_risky_gate(&actor, &format!("{action:?}").to_lowercase())?;
        }
        self.check_agent_can_act(&actor)?;
        let jid = self.resolve_recipient(chat)?;
        self.wa.chat_action(self, &jid, action).await?;
        self.audit(&actor, &format!("{action:?}").to_lowercase(), &self.display_name(&jid));
        Ok(())
    }

    pub async fn download(&self, chat: &str, message_id: &str) -> Result<PathBuf> {
        let msg = self.message(chat, message_id)?;
        let p = self.wa.download(self, &msg).await?;
        self.emit(AppEvent::ChatsChanged);
        Ok(p)
    }

    pub async fn send_file(&self, actor: Actor, chat: &str, path: &Path, caption: &str) -> Result<String> {
        let opts = crate::wa::SendOpts { hd: self.cfg().hd_photos, ..Default::default() };
        self.send_file_opts(actor, chat, path, caption, opts).await
    }

    pub async fn sticker_sound(&self, chat: &str, message_id: &str) -> Result<PathBuf> {
        let msg = self.message(chat, message_id)?;
        self.wa.sticker_sound(self, &msg).await
    }

    /// Listened to an incoming voice message: blue microphone for the sender, and here.
    pub async fn mark_played(&self, chat: &str, message_id: &str) -> Result<()> {
        let msg = self.message(chat, message_id)?;
        if msg.from_me || msg.status >= 4 {
            return Ok(());
        }
        self.store.set_status(chat, &[message_id.to_string()], 4)?;
        self.wa.mark_played(&msg).await
    }

    pub async fn send_file_opts(&self, actor: Actor, chat: &str, path: &Path, caption: &str, opts: crate::wa::SendOpts) -> Result<String> {
        self.agent_send_gate(&actor, "send this file")?;
        let jid = self.resolve_recipient(chat)?;
        let voice = opts.voice;
        let id = self.wa.send_file(self, &jid, path, caption, opts).await?;
        if voice {
            self.audit(&actor, "send voice message", &format!("to {}", self.display_name(&jid)));
            return Ok(id);
        }
        self.audit(&actor, "send file", &format!("to {}: {}", self.display_name(&jid), path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()));
        Ok(id)
    }

    pub async fn logout(&self) -> Result<()> {
        self.wa.logout().await;
        self.audit(&Actor::Human, "logout", "unlinked this device");
        Ok(())
    }
}

pub fn clip(s: &str) -> String {
    let mut out: String = s.chars().take(80).collect();
    if s.chars().count() > 80 {
        out.push('…');
    }
    out.replace('\n', " ")
}
