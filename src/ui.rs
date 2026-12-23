//! Native desktop UI (egui). Reads straight from the local store, so the chat
//! list and history render instantly; network work runs on Tokio.
//!
//! Layout follows WhatsApp Web: a slim rail, the chat list, the conversation,
//! plus Kestrel's Agents page and Settings. English or Hebrew is chosen in
//! Settings (not taken from the phone) and mirrors the whole layout.
//! Palette: neutral greys and one accent. Nothing else.

mod adminui;
mod aiui;
mod avui;
mod boxui;
mod deskui;
mod flowui;
mod moreui;
mod callui;
mod devinput;
mod editbox;
mod cameraui;
mod chanui;
mod callspage;
mod commpage;
mod extra;
mod i18n;
mod icons;
mod media;
mod pdfview;
mod people;
mod rich;
mod sendmedia;
mod smallui;
pub(crate) mod text;
mod windows;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, TimeZone, Timelike};
use crate::wake::Wake;
use egui::{
    Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Galley, Id, Key, Layout, Margin, Modifiers, Painter,
    Pos2, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Vec2,
};
use tokio::sync::broadcast;

use crate::core::{Actor, AgentMode, AppEvent, ConnState, Core, PendingSend, SendOutcome};
use crate::store::{AuditEntry, Chat, Message};
use crate::wa::ChatAction;
use i18n::{he, tr};
use media::{MediaCache, MediaInfo, MediaKind, Tex, human_size, media_info, open_with_system};
use editbox::{edit_box, Lines};
use people::{chat_who, who_galleys, who_label};
use text::{line_galley, rtl_galley, truncated};
use extra::{Dialog, Left, LinkCard, Right, Special, link_card_ui, special};

// ---------------------------------------------------------------- palette
static LIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn light() -> bool {
    LIGHT.load(std::sync::atomic::Ordering::Relaxed)
}



// Two looks, each with a dark and a light variant: "whatsapp" (the familiar
// WhatsApp colours: deep blue-greys, green outgoing bubbles) and "kestrel"
// (neutral greys with one green accent).
static WA_STYLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Crisp letters (Settings › Chats › Sharper text).
static SHARP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

fn wa() -> bool {
    WA_STYLE.load(std::sync::atomic::Ordering::Relaxed)
}

/// (kestrel dark, kestrel light, whatsapp dark, whatsapp light)
fn pal4(kd: u32, kl: u32, wd: u32, wl: u32) -> Color32 {
    let v = match (wa(), light()) {
        (false, false) => kd,
        (false, true) => kl,
        (true, false) => wd,
        (true, true) => wl,
    };
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

#[allow(non_snake_case)]
fn BG() -> Color32 { pal4(0x101113, 0xF0F2F4, 0x0B141A, 0xEFEAE2) } // conversation / page
#[allow(non_snake_case)]
fn SURFACE() -> Color32 { pal4(0x17191C, 0xFFFFFF, 0x111B21, 0xFFFFFF) } // rail, list, bars
#[allow(non_snake_case)]
fn RAISED() -> Color32 { pal4(0x212428, 0xE8EAED, 0x202C33, 0xF0F2F5) } // hover, inputs, headers
#[allow(non_snake_case)]
fn INCOMING() -> Color32 { pal4(0x212428, 0xE8EAED, 0x202C33, 0xFFFFFF) } // incoming bubble
#[allow(non_snake_case)]
fn HOVER() -> Color32 { pal4(0x1C1F22, 0xF3F4F6, 0x202C33, 0xF5F6F6) }
#[allow(non_snake_case)]
fn LINE() -> Color32 { pal4(0x2A2E33, 0xD9DCE0, 0x222D34, 0xE9EDEF) }
#[allow(non_snake_case)]
pub fn TEXT() -> Color32 { pal4(0xFFFFFF, 0x14171A, 0xFFFFFF, 0x111B21) }
#[allow(non_snake_case)]
fn MUTED() -> Color32 { pal4(0xAEB4BA, 0x5F6770, 0xA3B0B8, 0x667781) }
#[allow(non_snake_case)]
fn MINE() -> Color32 { pal4(0x1E3B30, 0xD6F2E4, 0x005C4B, 0xD9FDD3) } // outgoing bubble
#[allow(non_snake_case)]
fn MINE_MUTED() -> Color32 { pal4(0xA3C9B8, 0x4A6E5E, 0xB3D3CC, 0x667781) }
#[allow(non_snake_case)]
fn ACCENT() -> Color32 { pal4(0x3DBE8B, 0x3DBE8B, 0x00A884, 0x00A884) }
#[allow(non_snake_case)]
fn ON_ACCENT() -> Color32 { pal4(0x0B1A13, 0x0B1A13, 0x111B21, 0xFFFFFF) }
const DANGER: Color32 = Color32::from_rgb(0xE5, 0x6B, 0x63);
#[allow(non_snake_case)]
fn LINK() -> Color32 { pal4(0x53BDEB, 0x027EB5, 0x53BDEB, 0x027EB5) } // links and buttons in messages

const COMPOSER: &str = "composer";
const SEARCH: &str = "search";

thread_local! {
    /// Which window is being drawn (0: the main one), so fixed widget ids
    /// don't clash when a chat is open in its own window.
    static WINDOW: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// Some text of the message being drawn was double-clicked.
    static TWICE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A fixed widget id, unique to the window being drawn.
fn uid(source: impl std::hash::Hash + std::fmt::Debug) -> Id {
    Id::unique((WINDOW.get(), source))
}

/// Settings sections: icon, title, what's inside.
const SETTINGS_SECTIONS: [(Icon, &str, &str); 11] = [
    (Icon::Status, "Profile", "Name, about, photo"),
    (Icon::Key, "Account", "Linked device, security notifications, contacts"),
    (Icon::Lock, "Privacy", "Blocked contacts, disappearing messages, app lock"),
    (Icon::Chat, "Chats", "Theme, wallpaper, spell check, emoji"),
    (Icon::Bell, "Notifications", "Messages, groups, sounds, ringtone"),
    (Icon::Video, "Video & voice", "Camera, microphone and speakers for calls"),
    (Icon::Download, "Storage and data", "Automatic downloads, upload quality"),
    (Icon::Sparkle, "AI", "Claude: summaries, replies, translation"),
    (Icon::Globe, "Language", "English, עברית"),
    (Icon::Keyboard, "Keyboard shortcuts", "Quick actions"),
    (Icon::Info, "Help", "Updates, report a bug, support Kestrel"),
];

const QUICK_REACTIONS: [&str; 6] = ["👍", "❤️", "😂", "😮", "😢", "🙏"];

#[derive(PartialEq, Clone, Copy)]
enum View {
    Chats,
    Starred,
    Status,
    Channels,
    Communities,
    Calls,
    Agents,
    Automations,
    Settings,
}

#[derive(PartialEq, Clone, Copy)]
enum Filter {
    All,
    Unread,
    Favorites,
    Groups,
    /// People whose last message you haven't answered.
    Waiting,
    Archived,
    Locked,
    /// One of your lists (`more.cur_list`).
    List,
}

/// Something done to one message from its menu.
#[derive(Clone)]
enum MsgAction {
    Reply,
    React(&'static str),
    Copy,
    CopyImage,
    CopyLink,
    Forward,
    SaveAs,
    Open,
    View,
    Star(bool),
    PinFor(u32),
    Unpin,
    Edit,
    Delete,
    ReplyPrivately,
    Info,
    Select,
    Report,
    ReportToAdmins,
    Vote(Vec<String>),
    OpenUrl(String),
    OpenChat(String),
    Jump(String),
    Translate,
    /// Start an @mention of this person.
    Mention(String),
    /// Call them (true: video).
    Call(String, bool),
    AddContact(String),
    /// Answer a business message: which button or list row.
    Tap { how: crate::boxes::Answer, index: u32, title: String, small: String, id: String },
    /// Unfold a long message.
    Expand,
}

/// Something done to a whole chat from its menu or a shortcut.
#[derive(Clone, Copy)]
enum ChatMenu {
    Act(ChatAction),
    MarkRead,
    AskClear,
    AskDelete,
    AskBlock,
    AskLeave,
    Close,
    /// Open it in its own window.
    Window,
    Info,
    Search,
    /// Your note, reminders and board column for this chat.
    Desk,
    Select,
    Favorite(bool),
    Report,
    /// Put the chat in (true) or take it out of (false) list number n.
    List(usize, bool),
}

enum Confirm {
    DeleteMsg(Message),
    ClearChat(String, String),
    DeleteChat(String, String),
    Block(String, String),
    Leave(String, String),
    Logout,
    /// A new token for the agent API.
    NewToken,
    DeleteMany(Vec<Message>),
    ClearCalls,
    /// Community JID and name.
    ExitCommunity(String, String),
    DeactivateCommunity(String, String),
    /// A channel you own: its JID and name.
    DeleteChannel(String, String),
}

struct Forward {
    msgs: Vec<Message>,
    query: String,
    results: Vec<Chat>,
    picked: Vec<(String, String)>,
    dirty: bool,
}

pub struct KestrelApp {
    core: Arc<Core>,
    rx: broadcast::Receiver<AppEvent>,
    conn: ConnState,
    view: View,

    chats: Vec<Chat>,
    archived_count: usize,
    locked_count: usize,
    total_unread: i64,
    chats_dirty: bool,
    filter: Filter,
    search: String,
    search_results: Vec<Message>,
    last_search: String,
    starred: Vec<Message>,

    selected: Option<String>,
    messages: Vec<Message>,
    msgs_dirty: bool,
    history_limit: usize,
    composer: String,
    drafts: HashMap<String, String>,
    /// The message each chat's unsent answer is to.
    replies: HashMap<String, Message>,
    typing: HashMap<String, (String, Instant)>,
    reply_to: Option<Message>,
    editing: Option<Message>,
    jump_to: Option<String>,
    /// Where you were when you followed a quote: the arrow down goes back there first.
    came_from: Option<String>,

    media: MediaCache,
    viewer: Option<Message>,
    forward: Option<Forward>,
    confirm: Option<Confirm>,

    audit: Vec<AuditEntry>,
    pending: Vec<PendingSend>,
    agents_dirty: bool,
    webhook_input: String,

    small: smallui::SmallState,
    /// Notes, the board, quick replies and flows.
    tools: deskui::Tools,
    /// Quit was picked beside the clock: closing the window really closes it.
    quitting: bool,
    toast: Option<(String, Color32, Instant)>,
    frames: u64,
    errors_tx: mpsc::Sender<String>,
    errors_rx: mpsc::Receiver<String>,

    left: Left,
    right: Right,
    flash: Option<(String, Instant)>,
    presence: HashMap<String, (bool, i64)>,
    admin: adminui::AdminState,
    /// Members' tags in the open group.
    labels: HashMap<String, String>,
    groups: HashMap<String, crate::features::GroupInfo>,
    group_loading: std::collections::HashSet<String>,
    abouts: HashMap<String, String>,
    /// Link previews the sender attached to their message, by "chat|id".
    link_cards: HashMap<String, Option<LinkCard>>,
    /// Filter for the group info member list.
    member_search: String,
    info_tab: u8,
    chat_search: String,
    chat_search_results: Vec<Message>,
    focus_chat_search: bool,
    selecting: bool,
    picked_msgs: Vec<Message>,
    /// The message picked last: Shift+click picks everything from there.
    pick_from: Option<String>,
    picked_chats: Option<Vec<String>>,
    /// (chat, the first message that was unread when it was opened, how many there were)
    unread_marker: Option<(String, String, i64)>,
    scroll: ChatScroll,
    gaps: Gaps,
    new_below: usize,
    at_bottom: bool,
    scroll_bottom: bool,
    typing_sent: Option<Instant>,
    /// Desktop-notification bookkeeping (dedupe, rate limit, away summary).
    notif: NotifState,
    /// Claude features and the Automations editor.
    ai: aiui::AiState,
    /// Ctrl+Alt+E: open the emoji panel on the next frame.
    open_emoji: bool,
    mentions: Vec<(String, String)>,
    dialog: Option<Dialog>,
    viewer_zoom: f32,
    viewer_nav: Option<Message>,
    viewer_pan: Vec2,
    /// The in-app PDF viewer.
    pdf: Option<pdfview::PdfView>,
    /// The send-photos-and-files screen (with photo editing).
    send_media: Option<sendmedia::SendMedia>,
    /// Voice messages, videos and GIFs playing, and the voice recorder.
    av: avui::AvState,
    more: moreui::MoreState,
    chan: chanui::ChanState,
    calls_ui: callspage::CallsState,
    call_ui: callui::CallUi,
    /// The call's own window (main window only).
    call_win: Option<windows::CallWindow>,
    /// The "take a photo" screen; the camera is on only while this is Some.
    camera: Option<cameraui::CameraView>,
    comm: commpage::CommState,
    egui_ctx: egui::Context,
    statuses: Vec<Message>,
    status_dirty: bool,
    status_view: Option<(String, usize, Instant)>,
    /// Status updates I've opened (ids).
    status_viewed: std::collections::HashSet<String>,
    status_reply: String,
    status_reply_focus: bool,
    channels: Vec<crate::features::Channel>,
    channels_loaded: bool,
    communities: Vec<crate::features::Community>,
    communities_loaded: bool,
    profile_loaded: bool,
    /// Open settings section (index into SETTINGS_SECTIONS) and the search box.
    set_sec: u8,
    set_query: String,
    my_about: String,
    privacy: Vec<(String, String)>,
    blocked: Vec<Chat>,
    new_chat_query: String,
    new_chat_people: Vec<crate::store::Contact>,
    new_chat_dirty: bool,
    new_group_members: Vec<(String, String)>,
    new_group_name: String,
    copy_later: Option<String>,
    copy_image: Option<egui::ColorImage>,
    keep_archived: bool,
    focused: bool,
    theme_applied: String,
    done_tx: mpsc::Sender<extra::Done>,
    done_rx: mpsc::Receiver<extra::Done>,
    /// 0 for the main window; chat windows count from 1.
    window: u32,
    /// Repaints this window from background work.
    wake: Wake,
    /// Set in a chat window: the one chat it shows.
    solo: Option<String>,
    /// Chats open in their own windows (main window only).
    windows: Vec<windows::ChatWindow>,
    window_count: u32,
    /// Dropped with this window; its event listener stops then.
    _alive: Arc<()>,
}

impl KestrelApp {
    pub fn new(cc: &eframe::CreationContext<'_>, core: Arc<Core>) -> Self {
        setup_style(&cc.egui_ctx);
        if cfg!(debug_assertions) {
            if let Ok(lang) = std::env::var("KESTREL_LANG") {
                core.config.write().unwrap().language = lang;
            }
        }
        i18n::set_lang(&core.cfg().language);
        Self::build(cc.egui_ctx.clone(), core, 0, egui::ViewportId::ROOT)
    }

    /// The state behind one window: the main one, or a chat in its own.
    fn build(egui_ctx: egui::Context, core: Arc<Core>, window: u32, id: egui::ViewportId) -> Self {
        // Wake the window whenever anything happens in the core.
        let wake = Wake::window(&egui_ctx, id);
        let alive = Arc::new(());
        let (w, still_open) = (wake.clone(), Arc::downgrade(&alive));
        let mut events = core.events.subscribe();
        core.rt.spawn(async move {
            loop {
                match events.recv().await {
                    _ if still_open.strong_count() == 0 => break,
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => w.request_repaint(),
                    Err(_) => break,
                }
            }
        });

        let (errors_tx, errors_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        Self {
            rx: core.events.subscribe(),
            conn: core.conn_state(),
            core,
            view: View::Chats,
            chats: Vec::new(),
            archived_count: 0,
            locked_count: 0,
            total_unread: 0,
            chats_dirty: true,
            filter: Filter::All,
            search: String::new(),
            search_results: Vec::new(),
            last_search: String::new(),
            starred: Vec::new(),
            selected: None,
            messages: Vec::new(),
            msgs_dirty: false,
            history_limit: 200,
            composer: String::new(),
            drafts: HashMap::new(),
            replies: HashMap::new(),
            typing: HashMap::new(),
            reply_to: None,
            editing: None,
            jump_to: None,
            came_from: None,
            media: MediaCache::new(),
            viewer: None,
            forward: None,
            confirm: None,
            audit: Vec::new(),
            pending: Vec::new(),
            agents_dirty: true,
            webhook_input: String::new(),
            small: Default::default(),
            tools: Default::default(),
            quitting: false,
            toast: None,
            frames: 0,
            errors_tx,
            errors_rx,
            left: Left::Chats,
            right: Right::None,
            flash: None,
            presence: HashMap::new(),
            admin: Default::default(),
            labels: HashMap::new(),
            groups: HashMap::new(),
            group_loading: Default::default(),
            abouts: HashMap::new(),
            info_tab: 0,
            chat_search: String::new(),
            chat_search_results: Vec::new(),
            focus_chat_search: false,
            selecting: false,
            picked_msgs: Vec::new(),
            pick_from: None,
            picked_chats: None,
            unread_marker: None,
            scroll: ChatScroll::default(),
            gaps: Gaps::default(),
            new_below: 0,
            at_bottom: true,
            scroll_bottom: false,
            typing_sent: None,
            notif: NotifState::default(),
            ai: aiui::AiState::default(),
            link_cards: HashMap::new(),
            member_search: String::new(),
            open_emoji: false,
            mentions: Vec::new(),
            dialog: None,
            viewer_zoom: 1.0,
            viewer_nav: None,
            viewer_pan: Vec2::ZERO,
            pdf: None,
            send_media: None,
            av: Default::default(),
            more: Default::default(),
            chan: Default::default(),
            calls_ui: Default::default(),
            call_ui: Default::default(),
            call_win: None,
            camera: None,
            comm: Default::default(),
            egui_ctx,
            statuses: Vec::new(),
            status_dirty: true,
            status_view: None,
            status_viewed: Default::default(),
            status_reply: String::new(),
            status_reply_focus: false,
            channels: Vec::new(),
            channels_loaded: false,
            communities: Vec::new(),
            communities_loaded: false,
            profile_loaded: false,
            set_sec: 0,
            set_query: String::new(),
            my_about: String::new(),
            privacy: Vec::new(),
            blocked: Vec::new(),
            new_chat_query: String::new(),
            new_chat_people: Vec::new(),
            new_chat_dirty: true,
            new_group_members: Vec::new(),
            new_group_name: String::new(),
            copy_later: None,
            copy_image: None,
            keep_archived: true,
            focused: true,
            theme_applied: String::new(),
            done_tx,
            done_rx,
            window,
            wake,
            solo: None,
            windows: Vec::new(),
            window_count: 0,
            _alive: alive,
        }
    }

    fn drain_events(&mut self) {
        loop {
            match self.rx.try_recv() {
                Ok(ev) => match ev {
                    AppEvent::Connection(c) => {
                        self.conn = c;
                        self.chats_dirty = true;
                        // read while offline: tell the phone now
                        if matches!(self.conn, ConnState::Connected { .. }) {
                            self.gaps.asked.clear();
                            if self.focused {
                                self.mark_read_selected();
                            }
                            if let Some(j) = self.selected.clone() {
                                self.load_group(&j, false);
                            }
                        }
                    }
                    AppEvent::Message(m) => {
                        let open = self.selected.as_deref() == Some(m.chat_jid.as_str());
                        if open {
                            self.msgs_dirty = true;
                            if m.from_me && self.scroll.follow.take().is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
                                self.scroll_bottom = true;
                            }
                            if !m.from_me {
                                if self.focused {
                                    self.mark_read_selected();
                                }
                                if !self.at_bottom {
                                    self.new_below += 1;
                                }
                            }
                        }
                        if m.chat_jid == "status@broadcast" {
                            self.status_dirty = true;
                        } else if !m.from_me && !(open && self.focused) && self.solo.is_none() && !windows::watching(&m.chat_jid) {
                            self.notify_desktop(&m);
                        }
                        self.typing.remove(&m.chat_jid);
                        self.chats_dirty = true;
                    }
                    AppEvent::Presence { jid, online, last_seen } => {
                        let prev = self.presence.get(&jid).map(|p| p.1).unwrap_or(0);
                        self.presence.insert(jid, (online, if last_seen > 0 { last_seen } else if !online { chrono::Utc::now().timestamp() } else { prev }));
                    }
                    AppEvent::ChatsChanged => {
                        self.chats_dirty = true;
                        self.msgs_dirty = true;
                        self.status_dirty = true;
                    }
                    AppEvent::Typing { chat, who, typing } => {
                        if typing {
                            self.typing.insert(chat, (who, Instant::now()));
                        } else {
                            self.typing.remove(&chat);
                        }
                    }
                    AppEvent::PendingChanged | AppEvent::Audit => self.agents_dirty = true,
                    // one window rings and notifies: the main one
                    AppEvent::Reaction { .. } | AppEvent::Call { .. } | AppEvent::Reminder { .. } if self.solo.is_some() => self.msgs_dirty = true,
                    AppEvent::Reminder { chat, name, text } => self.on_reminder(chat, name, text),
                    AppEvent::Reaction { chat, sender, emoji, text } => self.on_reaction(&chat, &sender, &emoji, &text),
                    AppEvent::Call { jid, state } => self.on_call_event(&jid, &state),
                    AppEvent::Vote { .. } => self.msgs_dirty = true,
                    AppEvent::Update => {} // the window repaints on every event
                },
                Err(broadcast::error::TryRecvError::Lagged(_)) => {
                    self.chats_dirty = true;
                    self.msgs_dirty = true;
                    self.agents_dirty = true;
                }
                Err(_) => break,
            }
        }
        while let Ok(e) = self.errors_rx.try_recv() {
            if let Some(ok) = e.strip_prefix("\u{1}") {
                self.toast = Some((ok.to_string(), ACCENT(), Instant::now()));
            } else {
                self.toast = Some((e, DANGER, Instant::now()));
            }
        }
        self.typing.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(8));
        if self.solo.is_none() {
            self.away_summary();
        }
        while let Ok(f) = self.done_rx.try_recv() {
            f(self);
        }
    }

    /// A Windows notification for a new message (respecting mute and settings).
    /// Old messages (the backlog that arrives after sleep or a reconnect), repeats,
    /// bursts and messages that arrive while you are away do not each pop a toast.
    fn notify_desktop(&mut self, m: &Message) {
        let cfg = self.core.cfg();
        if !cfg.notifications || m.kind == "system" || m.kind == "reaction" {
            return;
        }
        let chat = self.core.store.get_chat(&m.chat_jid).ok().flatten();
        if chat.as_ref().is_some_and(|c| c.is_muted() || c.archived) || (m.chat_jid.ends_with("@g.us") && !cfg.notify_groups) {
            return;
        }
        // "Notify for: Highlights" (groups): only mentions, replies to you and saved contacts.
        if cfg.highlight_chats.iter().any(|j| j == &m.chat_jid) && !self.is_highlight(m) {
            return;
        }
        // Backlog: anything older than 90 s is history, not news.
        if chrono::Utc::now().timestamp() - m.ts > 90 {
            return;
        }
        let n = &mut self.notif;
        if !n.seen.insert(format!("{}|{}", m.chat_jid, m.id)) {
            return;
        }
        if n.seen.len() > 2000 {
            n.seen.clear();
        }
        // Away (no keyboard or mouse for 3 minutes, or the screen is locked):
        // count it and show one summary when you are back.
        if !cfg.notify_when_away && idle_secs() >= 180 {
            n.away_msgs += 1;
            n.away_chats.insert(m.chat_jid.clone());
            return;
        }
        let now = Instant::now();
        // One toast per chat every 15 s, and at most 5 a minute overall.
        if n.per_chat.get(&m.chat_jid).is_some_and(|t| now.duration_since(*t) < Duration::from_secs(15)) {
            return;
        }
        n.recent.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
        if n.recent.len() >= 5 {
            n.away_msgs += 1;
            n.away_chats.insert(m.chat_jid.clone());
            return;
        }
        n.recent.push(now);
        n.per_chat.insert(m.chat_jid.clone(), now);
        if n.per_chat.len() > 500 {
            n.per_chat.retain(|_, t| now.duration_since(*t) < Duration::from_secs(60));
        }
        let title = chat.map(|c| c.name).filter(|n| !n.is_empty()).unwrap_or_else(|| self.core.display_name(&m.chat_jid));
        let body = if !cfg.notification_previews {
            tr("New message").to_string()
        } else if m.chat_jid.ends_with("@g.us") {
            format!("{}: {}", self.core.person(&m.sender).title(), m.text)
        } else {
            m.text.clone()
        };
        show_toast(title, body, cfg.notification_sound);
    }

    /// When you come back (or a burst has calmed down), one toast for what was held back.
    fn away_summary(&mut self) {
        let n = &mut self.notif;
        if n.away_msgs == 0 || idle_secs() > 5 {
            return;
        }
        let now = Instant::now();
        n.recent.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
        if n.recent.len() >= 5 {
            return;
        }
        n.recent.push(now);
        let body = if n.away_chats.len() == 1 {
            format!("{} {}", n.away_msgs, tr("new messages"))
        } else {
            format!("{} {} · {} {}", n.away_msgs, tr("new messages"), n.away_chats.len(), tr("chats"))
        };
        n.away_msgs = 0;
        n.away_chats.clear();
        show_toast("Kestrel".into(), body, self.core.cfg().notification_sound);
    }

    fn refresh(&mut self) {
        let q = self.search.trim().to_string();
        if q != self.last_search {
            self.last_search = q.clone();
            self.search_results = if q.chars().count() >= 2 { self.core.store.search(&q, None, 60).unwrap_or_default() } else { Vec::new() };
            self.chats_dirty = true;
        }
        if let (true, Some(jid)) = (self.chats_dirty, &self.solo) {
            self.chats_dirty = false;
            self.chats = self.core.store.get_chat(jid).ok().flatten().into_iter().collect();
        }
        if self.chats_dirty {
            self.chats_dirty = false;
            let core = self.core.clone();
            let store = &core.store;
            let (unread, groups, archived) = match self.filter {
                Filter::All => (false, false, Some(false)),
                Filter::Unread => (true, false, None),
                Filter::Favorites => (false, false, None),
                Filter::Groups => (false, true, Some(false)),
                Filter::Archived => (false, false, Some(true)),
                Filter::Locked => (false, false, None),
                Filter::List => (false, false, None),
                Filter::Waiting => (false, false, Some(false)),
            };
            let query = if q.chars().count() >= 2 { q.as_str() } else { "" };
            self.chats = store.list_chats_ext(query, unread, groups, archived, 5000).unwrap_or_default();
            if self.filter == Filter::Favorites {
                self.chats.retain(|c| c.favorite);
            }
            if self.filter == Filter::Waiting {
                let now = chrono::Utc::now().timestamp();
                self.chats.retain(|c| crate::desk::needs_reply(c, now));
            }
            if self.filter == Filter::List {
                let mut chats = std::mem::take(&mut self.chats);
                self.filter_list(&mut chats);
                self.chats = chats;
            }
            let mut chats = std::mem::take(&mut self.chats);
            for c in &mut chats {
                if c.last_preview.contains(['@', '*', '_', '~', '`']) || crate::notice::is_line(&c.last_preview) {
                    c.last_preview = self.preview_text(&c.last_preview);
                }
            }
            self.chats = chats;
            self.refresh_marks();
            // Locked chats live behind their own entry, like on the phone.
            if self.filter == Filter::Locked {
                self.chats.retain(|c| c.locked);
            } else {
                self.chats.retain(|c| !c.locked);
            }
            self.locked_count = store.list_chats_ext("", false, false, None, 5000).map(|v| v.iter().filter(|c| c.locked).count()).unwrap_or(0);
            self.archived_count = store.list_chats_ext("", false, false, Some(true), 5000).map(|v| v.len()).unwrap_or(0);
            self.total_unread = store.unread_chats().unwrap_or(0);
            if let Some(sel) = &self.selected {
                if !self.chats.iter().any(|c| &c.jid == sel) && query.is_empty() {
                    if let Ok(Some(c)) = store.get_chat(sel) {
                        self.chats.insert(0, c);
                    }
                }
            }
            if self.view == View::Starred {
                self.starred = store.starred(500).unwrap_or_default();
            }
        }
        if self.msgs_dirty {
            self.msgs_dirty = false;
            self.load_messages();
        }
        if self.agents_dirty {
            self.agents_dirty = false;
            self.audit = self.core.store.recent_audit(200).unwrap_or_default();
            self.pending = self.core.pending();
        }
    }

    fn load_messages(&mut self) {
        self.msgs_dirty = false;
        let Some(jid) = &self.selected else { return };
        self.messages = self.core.store.messages(jid, self.history_limit, None).unwrap_or_default();
        self.scroll.more = self.messages.len() >= self.history_limit;
        self.labels = if jid.ends_with("@g.us") { self.core.store.member_labels(jid) } else { HashMap::new() };
        // Settings → Account → "Show security notifications on this computer" off
        if !self.core.cfg().security_notices {
            self.messages.retain(|m| !m.id.starts_with("idchg-"));
        }
    }

    fn spawn<F>(&self, fut: F)
    where
        F: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        let tx = self.errors_tx.clone();
        self.core.rt.spawn(async move {
            if let Err(e) = fut.await {
                let _ = tx.send(e.to_string());
            }
        });
    }

    fn notify(&mut self, msg: &str) {
        self.toast = Some((msg.to_string(), ACCENT(), Instant::now()));
    }

    fn open_chat(&mut self, jid: String) {
        // A chat window keeps its chat; others open in the main window.
        if self.solo.as_ref().is_some_and(|s| *s != jid) {
            return self.to_main(windows::ToMain::Chat(jid));
        }
        // Already open in its own window: go there.
        if self.windows.iter().any(|w| w.is(&jid)) {
            return self.open_window(&jid);
        }
        let channel = chanui::is_channel(&jid);
        // Voice messages and GIFs belong to the chat they play in.
        self.av.audio = None;
        if self.av.video.as_ref().is_some_and(|v| v.inline) {
            self.av.video = None;
        }
        self.cancel_recording();
        self.clear_marks(&jid);
        self.put_away();
        self.composer = self.drafts.remove(&jid).unwrap_or_default();
        self.reply_to = self.replies.remove(&jid);
        self.came_from = None;
        // from the store: the list may be filtered, or not up to date yet
        let unread = self.core.store.get_chat(&jid).ok().flatten().map(|c| c.unread).unwrap_or(0);
        self.selecting = false;
        self.picked_msgs.clear();
        self.new_below = 0;
        self.scroll_bottom = false;
        self.scroll = ChatScroll { opened: self.scroll.opened + 1, fresh: true, ..Default::default() };
        self.small.scrolled = None;
        self.mentions.clear();
        self.chat_search.clear();
        self.chat_search_results.clear();
        if self.right == Right::Search {
            self.right = Right::None;
        }
        if !jid.ends_with("@g.us") && !channel {
            let (core, j) = (self.core.clone(), jid.clone());
            self.core.rt.spawn(async move {
                let _ = core.wa.watch_presence(&j).await;
            });
        }
        self.load_group(&jid, false);
        self.selected = Some(jid);
        if self.view != View::Starred && !channel {
            self.view = View::Chats;
        }
        // The messages have to be this chat's from the very first frame: the place to scroll to
        // is worked out from them. All the unread ones are loaded, so that the first is there.
        self.history_limit = if unread > 0 { (unread as usize + 100).clamp(200, 2000) } else { 200 };
        self.load_messages();
        self.unread_marker = first_unread(&self.messages, unread).map(|i| (self.messages[i].chat_jid.clone(), self.messages[i].id.clone(), unread));
        self.mark_read_selected();
        if let (false, Some(j)) = (channel, self.selected.clone()) {
            let core = self.core.clone();
            self.core.rt.spawn(async move { core.wa.recheck_ticks(&core, &j).await });
        }
    }

    fn online(&self) -> bool {
        matches!(self.conn, ConnState::Connected { .. }) || (cfg!(debug_assertions) && std::env::var_os("KESTREL_FAKE_ME").is_some())
    }

    /// Ask the phone for messages from before the oldest one here.
    fn older_from_phone(&mut self, jid: &str) {
        self.history_limit += 300;
        let (core, j) = (self.core.clone(), jid.to_string());
        self.task(async move { core.wa.older_from_phone(&core, &j).await }, |app, _| {
            app.notify(tr("Asked your phone. They show up here once it answers."));
        });
    }

    /// Get the photos, stickers and sounds on screen that came without their data from the phone:
    /// once the list rests, one request at a time, each stretch once.
    fn fill_gap(&mut self, ctx: &egui::Context, jid: &str, msgs: &[Message], gap: Option<(usize, usize)>) {
        let Some((i, next)) = gap else {
            self.gaps.at = None;
            return;
        };
        let now = Instant::now();
        let since = match &self.gaps.at {
            Some((id, t)) if *id == msgs[i].id => *t,
            _ => {
                self.gaps.at = Some((msgs[i].id.clone(), now));
                now
            }
        };
        let ready = self.gaps.last.map_or(since, |t| t + Duration::from_secs(4)).max(since + Duration::from_millis(700));
        if now < ready {
            ctx.request_repaint_after(ready - now);
            return;
        }
        self.gaps.asked.extend(msgs[i.saturating_sub(49)..=i].iter().filter(|m| lacks_media(m)).map(|m| m.id.clone()));
        self.gaps.last = Some(now);
        self.gaps.at = None;
        let (core, j, id) = (self.core.clone(), jid.to_string(), msgs[next].id.clone());
        self.spawn(async move {
            match core.wa.history_before(&core, &j, &id).await {
                Ok(()) => log::info!("asked the phone for the media of a chat"),
                Err(e) => log::info!("asking the phone for the media of a chat: {e}"),
            }
            Ok(())
        });
    }

    fn set_favorite(&mut self, jid: &str, on: bool) {
        let (core, j) = (self.core.clone(), jid.to_string());
        self.spawn(async move { core.set_favorite(Actor::Human, &j, on).await });
    }

    /// Leave the open chat: which one it was, what was being written in it and what that answers.
    fn put_down(&mut self) -> Option<(String, String, Option<Message>)> {
        let jid = self.selected.take()?;
        let text = std::mem::take(&mut self.composer);
        // a message that was being corrected isn't a draft
        let text = if self.editing.take().is_some() || text.trim().is_empty() { String::new() } else { text };
        Some((jid, text, self.reply_to.take()))
    }

    /// The same, kept for when the chat is opened again.
    fn put_away(&mut self) {
        let Some((jid, text, reply)) = self.put_down() else { return };
        if let Some(q) = reply {
            self.replies.insert(jid.clone(), q);
        }
        if !text.is_empty() {
            self.drafts.insert(jid, text);
        }
    }

    /// "Reply privately": answer in that person's own chat, in whichever window it is. The
    /// message must never stay behind in the group's.
    fn answer_in(&mut self, jid: String, q: Message) {
        if self.solo.as_ref().is_some_and(|s| *s != jid) {
            return self.to_main(windows::ToMain::Answer(jid, Box::new(q)));
        }
        if self.windows.iter().any(|w| w.is(&jid)) {
            return self.open_window_with(&jid, Some(q));
        }
        self.open_chat(jid);
        self.reply_to = Some(q);
        self.egui_ctx.memory_mut(|mem| mem.request_focus(uid(COMPOSER)));
    }

    /// Show a message of another chat, in whichever window that chat is.
    fn go_to(&mut self, jid: String, id: String) {
        if self.solo.as_ref().is_some_and(|s| *s != jid) {
            return self.to_main(windows::ToMain::Message(jid, id));
        }
        if self.windows.iter().any(|w| w.is(&jid)) {
            self.jump_to = Some(id);
            return self.open_window(&jid);
        }
        self.open_chat(jid);
        self.jump_to = Some(id);
    }

    /// Whether this message can be answered in its own chat.
    fn can_answer(&self, m: &Message) -> bool {
        !m.deleted
            && m.kind != "system"
            && !self.selecting
            && !chanui::is_channel(&m.chat_jid)
            && !self.groups.get(&m.chat_jid).is_some_and(|g| g.announce && !g.i_am_admin)
            && !self.chats.iter().any(|c| c.jid == m.chat_jid && c.blocked)
    }

    /// Ctrl+Up and Ctrl+Down: which message to answer, without the mouse.
    fn step_reply(&mut self, back: bool) {
        let list: Vec<&Message> = self.messages.iter().filter(|m| self.can_answer(m)).collect();
        let at = self.reply_to.as_ref().and_then(|q| list.iter().position(|m| m.id == q.id));
        let next = match (at, back) {
            (None, false) => return,
            (None, true) => list.len().checked_sub(1),
            (Some(i), true) => Some(i.saturating_sub(1)),
            (Some(i), false) => Some(i + 1).filter(|i| *i < list.len()),
        };
        let next = next.map(|i| list[i].clone());
        match &next {
            Some(m) => self.jump_to = Some(m.id.clone()),
            None => self.scroll_bottom = true,
        }
        self.reply_to = next;
    }

    fn close_chat(&mut self) {
        self.put_away();
        self.messages.clear();
        self.right = Right::None;
        self.selecting = false;
        self.picked_msgs.clear();
    }

    fn mark_read_selected(&mut self) {
        let Some(jid) = self.selected.clone() else { return };
        if chanui::is_channel(&jid) {
            // Channels have no read receipts.
            let _ = self.core.store.set_unread(&jid, 0);
            return;
        }
        let unread = self.chats.iter().find(|c| c.jid == jid).map(|c| c.unread).unwrap_or(1);
        if unread == 0 {
            return;
        }
        // Best effort: if we're offline the receipts just go out next time.
        let core = self.core.clone();
        self.core.rt.spawn(async move {
            if let Err(e) = core.mark_read(Actor::Human, &jid).await {
                log::debug!("mark read: {e}");
            }
        });
    }

    fn send_composer(&mut self) {
        // "Replace text with emoji": an emoticon right at the end converts on send too.
        if self.core.cfg().emoji_replace {
            if let Some(t) = crate::spell::replace_last_emoticon(self.composer.trim_end(), "") {
                self.composer = t;
            }
        }
        let text = self.composer.trim().to_string();
        let Some(jid) = self.selected.clone() else { return };
        if text.is_empty() {
            return;
        }
        self.composer.clear();
        // down to what's being sent, wherever you were reading
        self.scroll_bottom = true;
        self.scroll.follow = Some(Instant::now());
        self.unread_marker = None;
        let core = self.core.clone();
        if let Some(m) = self.editing.take() {
            self.spawn(async move { core.edit(Actor::Human, &m.chat_jid, &m.id, &text).await });
        } else {
            // people picked with @ go out as their numbers; WhatsApp shows the names again
            let mut text = text;
            let mut jids = Vec::new();
            for (name, mj) in std::mem::take(&mut self.mentions) {
                let tag = format!("@{name}");
                if text.contains(&tag) {
                    text = text.replace(&tag, &format!("@{}", mj.split('@').next().unwrap_or("")));
                    jids.push(mj);
                }
            }
            if let Some(q) = self.reply_to.take() {
                self.spawn(async move { core.answer(&jid, &q, &text, &jids).await.map(|_| ()) });
            } else if !jids.is_empty() {
                self.spawn(async move { core.wa.send_with_mentions(&core, &jid, &text, &jids).await.map(|_| ()) });
            } else if let Some(p) = self.take_preview_for(&text) {
                self.spawn(async move { core.wa.send_text_preview(&core, &jid, &text, &p).await.map(|_| ()) });
            } else {
                self.spawn(async move { core.send_text(Actor::Human, &jid, &text).await.map(|_: SendOutcome| ()) });
            }
        }
        self.more.preview = None;
        self.more.preview_off = None;
        if self.typing_sent.take().is_some() {
            let (core, j) = (self.core.clone(), self.selected.clone().unwrap_or_default());
            self.core.rt.spawn(async move {
                let _ = core.wa.typing(&j, false).await;
            });
        }
    }

    fn resolve_pending(&self, id: u64, approve: bool) {
        let core = self.core.clone();
        self.spawn(async move { core.resolve_pending(id, approve).await });
    }

    /// Ask for files and send each one to the open chat.
    fn attach(&self, photos: bool) {
        let Some(jid) = self.selected.clone() else { return };
        let (core, tx, done) = (self.core.clone(), self.errors_tx.clone(), self.done_tx.clone());
        std::thread::spawn(move || {
            let mut dlg = rfd::FileDialog::new();
            if photos {
                dlg = dlg.add_filter("Photos & videos", &["jpg", "jpeg", "png", "webp", "mp4", "mov", "3gp", "m4v"]);
            }
            let Some(files) = dlg.pick_files() else { return };
            let _ = (&core, &jid, &tx);
            let _ = done.send(Box::new(move |app: &mut KestrelApp| app.add_files_to_send(files)));
        });
    }

    /// Open a photo, video or file: PDFs in Kestrel's own viewer, the rest in their Windows app.
    fn open_media(&self, m: &Message) {
        let info = media_info(m);
        let pdf_name = (info.kind == MediaKind::Document && info.file_name.to_lowercase().ends_with(".pdf")).then(|| info.file_name.clone());
        let (core, chat, id, msg) = (self.core.clone(), m.chat_jid.clone(), m.id.clone(), m.clone());
        self.task(async move { core.download(&chat, &id).await }, move |app, p: std::path::PathBuf| {
            if pdf_name.is_some() || crate::pdf::is_pdf(&p) {
                let title = pdf_name.unwrap_or_else(|| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                app.open_pdf(p, title, Some(msg));
            } else {
                open_with_system(&p);
            }
        });
    }

    fn save_media_as(&self, m: &Message) {
        let info = media_info(m);
        let (core, tx, chat, id) = (self.core.clone(), self.errors_tx.clone(), m.chat_jid.clone(), m.id.clone());
        self.core.rt.spawn(async move {
            let src = match core.download(&chat, &id).await {
                Ok(p) => p,
                Err(e) => return drop(tx.send(e.to_string())),
            };
            let ext = src.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
            let name = if info.file_name.is_empty() { format!("WhatsApp {}.{ext}", Local::now().format("%Y-%m-%d %H.%M.%S")) } else { info.file_name.clone() };
            let picked = tokio::task::spawn_blocking(move || rfd::FileDialog::new().set_file_name(&name).save_file()).await.ok().flatten();
            if let Some(dest) = picked {
                match std::fs::copy(&src, &dest) {
                    Ok(_) => drop(tx.send(format!("\u{1}{}", tr("Saved")))),
                    Err(e) => drop(tx.send(e.to_string())),
                }
            }
        });
    }

    fn msg_rights(&self, m: &Message) -> MsgRights {
        if chanui::is_channel(&m.chat_jid) {
            return MsgRights { own_channel: !m.deleted && self.channels.iter().any(|c| c.jid == m.chat_jid && c.is_admin()), ..Default::default() };
        }
        let theirs = !m.from_me && m.kind != "system" && !m.deleted;
        match self.groups.get(&m.chat_jid) {
            Some(g) if theirs => MsgRights { own_channel: false, delete_theirs: g.i_am_admin, report_to_admins: g.admin_reports && !g.i_am_admin },
            _ => MsgRights::default(),
        }
    }

    fn do_msg_action(&mut self, ui: &egui::Ui, m: &Message, a: MsgAction) {
        let core = self.core.clone();
        let (chat, id) = (m.chat_jid.clone(), m.id.clone());
        match a {
            // (a photo opened from another chat's media)
            MsgAction::Reply if self.selected.as_ref() != Some(&m.chat_jid) => self.answer_in(m.chat_jid.clone(), m.clone()),
            MsgAction::Reply => {
                if self.editing.take().is_some() {
                    // the text of the message that was being corrected
                    self.composer.clear();
                }
                self.reply_to = Some(m.clone());
                ui.memory_mut(|mem| mem.request_focus(uid(COMPOSER)));
            }
            MsgAction::React(e) if chanui::is_channel(&chat) => self.react_channel_post(m, e),
            MsgAction::React(e) => self.spawn(async move { core.react(Actor::Human, &chat, &id, e).await }),
            MsgAction::Copy => {
                let info = media_info(m);
                let t = if info.kind == MediaKind::None { m.text.clone() } else { info.caption };
                ui.ctx().copy_text(t);
                self.notify(tr("Copied"));
            }
            MsgAction::CopyLink => {
                if let Some(l) = crate::more::first_link(&m.text) {
                    ui.ctx().copy_text(l);
                    self.notify(tr("Copied"));
                }
            }
            MsgAction::CopyImage => {
                let read = async move {
                    let p = core.download(&chat, &id).await?;
                    tokio::task::spawn_blocking(move || {
                        let img = image::ImageReader::open(&p)?.with_guessed_format()?.decode()?.into_rgba8();
                        anyhow::Ok(egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], &img))
                    })
                    .await?
                };
                self.task(read, |app, img| {
                    app.copy_image = Some(img);
                    app.notify(tr("Copied"));
                });
            }
            MsgAction::Forward => {
                self.forward = Some(Forward { msgs: vec![m.clone()], query: String::new(), results: Vec::new(), picked: Vec::new(), dirty: true })
            }
            MsgAction::SaveAs => self.save_media_as(m),
            MsgAction::Open => self.open_media(m),
            MsgAction::View => self.viewer = Some(m.clone()),
            MsgAction::Star(on) => self.spawn(async move { core.star(Actor::Human, &chat, &id, on).await }),
            MsgAction::PinFor(days) => {
                let mm = m.clone();
                self.task(async move { core.wa.pin_for(&mm, days).await }, move |app, _| {
                    let _ = app.core.store.set_pinned_msg(&chat, &id);
                    app.chats_dirty = true;
                });
            }
            MsgAction::Unpin => {
                let mm = m.clone();
                self.task(async move { core.wa.pin_for(&mm, 0).await }, move |app, _| {
                    let _ = app.core.store.set_pinned_msg(&chat, "");
                    app.chats_dirty = true;
                });
            }
            MsgAction::ReplyPrivately => self.answer_in(self.core.canon(&m.sender), m.clone()),
            MsgAction::Info => self.show_msg_info(m),
            MsgAction::Translate => self.ai_translate(m),
            MsgAction::Select => {
                self.selecting = true;
                self.picked_msgs = vec![m.clone()];
                self.pick_from = Some(m.id.clone());
            }
            MsgAction::Report => {
                let name = self.core.display_name(&chat);
                self.dialog = Some(Dialog::Report { jid: chat, name, block: false });
            }
            MsgAction::Vote(opts) => {
                let mm = m.clone();
                self.spawn(async move { core.wa.vote(&core, &mm, &opts).await });
            }
            MsgAction::OpenUrl(url) if url.starts_with("mention:") => {
                // the n-th "@number" of the message → that person's chat
                let n: usize = url[8..].parse().unwrap_or(0);
                let src = if media_info(m).kind != MediaKind::None { media_info(m).caption } else { m.text.clone() };
                let found = src
                    .split('@')
                    .skip(1)
                    .map(|s| s.chars().take_while(char::is_ascii_digit).collect::<String>())
                    .filter(|d| d.len() >= 7)
                    .nth(n);
                if let Some(d) = found {
                    let j = if d.len() > 13 { format!("{d}@lid") } else { format!("{d}@s.whatsapp.net") };
                    let j = self.core.canon(&j);
                    if !self.my_users().iter().any(|u| j.split('@').next() == Some(u.as_str())) {
                        self.open_chat(j);
                    }
                }
            }
            // a call link joins here instead of opening the phone's or the browser's WhatsApp
            MsgAction::OpenUrl(url) if crate::calls::link_kind(&url).is_some() => self.dialog = Some(Dialog::More(moreui::MoreDialog::JoinCall { url })),
            MsgAction::OpenUrl(url) => ui.ctx().open_url(egui::OpenUrl::new_tab(url)),
            MsgAction::OpenChat(j) => self.open_chat(j),
            MsgAction::ReportToAdmins => {
                let mm = m.clone();
                self.task(async move { core.wa.report_to_admins(&mm).await }, |app, _| app.notify(tr("Reported to the group's admins")));
            }
            // a channel has no message box to edit in
            MsgAction::Edit if chanui::is_channel(&chat) => {
                self.dialog = Some(Dialog::EditText { title: "Edit update", field: extra::EditField::ChannelPost(chat, id), value: m.text.clone(), multiline: true })
            }
            MsgAction::Edit => {
                self.reply_to = None;
                self.editing = Some(m.clone());
                self.composer = m.text.clone();
                ui.memory_mut(|mem| mem.request_focus(uid(COMPOSER)));
            }
            MsgAction::Delete => self.confirm = Some(Confirm::DeleteMsg(m.clone())),
            MsgAction::Jump(target) => {
                if self.core.store.find_message(&chat, &target).ok().flatten().is_some() {
                    // ("Go to message" jumps to the message itself)
                    self.came_from = Some(m.id.clone()).filter(|id| *id != target);
                    self.jump_to = Some(target);
                } else if let Some(other) = self.core.store.chat_of(&target) {
                    // someone answered you privately: the quoted message is in the group
                    self.go_to(other, target);
                } else {
                    self.notify(tr("This message isn't on this computer"));
                }
            }
            MsgAction::Mention(jid) => {
                let p = self.core.person(&jid);
                let who = if p.name.is_empty() { p.title() } else { p.name };
                let gap = if self.composer.is_empty() || self.composer.ends_with(char::is_whitespace) { "" } else { " " };
                self.insert_in_composer(ui.ctx(), &format!("{gap}@{who} "));
                self.mentions.push((who, jid));
            }
            MsgAction::Call(jid, video) => self.start_call(&jid, video),
            MsgAction::AddContact(jid) => self.dialog = Some(Dialog::More(moreui::MoreDialog::AddContact { jid, first: String::new(), last: String::new() })),
            MsgAction::Tap { how, index, title, small, id } => {
                let mm = m.clone();
                self.spawn(async move { core.wa.tap(&core, &mm, how, index, &title, &small, &id).await.map(|_| ()) });
                self.scroll_bottom = true;
            }
            MsgAction::Expand => {
                self.small.expanded.insert(format!("{chat}|{id}"));
            }
        }
    }

    fn do_chat_menu(&mut self, jid: &str, name: &str, a: ChatMenu) {
        let core = self.core.clone();
        let j = jid.to_string();
        match a {
            ChatMenu::Act(action) => {
                self.spawn(async move { core.chat_action(Actor::Human, &j, action).await });
                if matches!(action, ChatAction::Archive(true)) && self.selected.as_deref() == Some(jid) {
                    self.close_chat();
                }
            }
            ChatMenu::MarkRead => {
                self.spawn(async move { core.mark_read(Actor::Human, &j).await.map(|_| ()) });
            }
            ChatMenu::AskClear => self.confirm = Some(Confirm::ClearChat(j, name.to_string())),
            ChatMenu::AskDelete => self.confirm = Some(Confirm::DeleteChat(j, name.to_string())),
            ChatMenu::AskBlock => self.confirm = Some(Confirm::Block(j, name.to_string())),
            ChatMenu::AskLeave => self.confirm = Some(Confirm::Leave(j, name.to_string())),
            ChatMenu::Close => self.close_chat(),
            ChatMenu::Window => self.open_window(jid),
            ChatMenu::Info => self.right = if self.right == Right::Info { Right::None } else { Right::Info },
            ChatMenu::Search => {
                self.right = Right::Search;
                self.focus_chat_search = true;
            }
            ChatMenu::Desk => self.right = if self.right == Right::Desk && self.selected.as_deref() == Some(jid) { Right::None } else {
                if self.selected.as_deref() != Some(jid) {
                    self.open_chat(j);
                }
                Right::Desk
            },
            ChatMenu::Select => {
                self.selecting = true;
                self.picked_msgs.clear();
            }
            ChatMenu::Favorite(on) => {
                self.set_favorite(jid, on);
            }
            ChatMenu::Report => self.dialog = Some(Dialog::Report { jid: j, name: name.to_string(), block: !jid.ends_with("@g.us") }),
            ChatMenu::List(i, on) => {
                if let Some(id) = self.more.lists.get(i).map(|l| l.id.clone()) {
                    self.set_in_list(&id, jid, on);
                }
            }
        }
    }
}

impl KestrelApp {
    /// Which window is being drawn, and whether it has the keyboard.
    fn window_start(&mut self, ui: &mut egui::Ui) {
        WINDOW.set(self.window);
        self.focused = ui.ctx().input(|i| i.viewport().focused.unwrap_or(true));
    }

    /// What every window does first: note focus, take dropped files and pasted pictures.
    fn frame_start(&mut self, ui: &mut egui::Ui) {
        self.window_start(ui);
        self.follow_group_online();
        if let Some(t) = self.copy_later.take() {
            ui.ctx().copy_text(t);
        }
        if let Some(img) = self.copy_image.take() {
            ui.ctx().copy_image(img);
        }
        let dropped: Vec<std::path::PathBuf> = ui.ctx().input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() && self.selected.is_some() {
            self.add_files_to_send(dropped);
        }
        // Ctrl+V with an image on the clipboard (screenshot, copied picture): save it and
        // show the same preview-and-caption dialog as drag-and-drop.
        let pasted: Vec<Arc<egui::ColorImage>> = ui.ctx().input(|i| i.events.iter().filter_map(|e| if let egui::Event::PasteImage(img) = e { Some(img.clone()) } else { None }).collect());
        if self.selected.is_some() {
            for img in pasted {
                match save_pasted(&self.core.data_dir, &img) {
                    Ok(path) => self.add_files_to_send(vec![path]),
                    Err(e) => self.toast = Some((e.to_string(), DANGER, Instant::now())),
                }
            }
        }
    }
}

impl eframe::App for KestrelApp {
    /// Closing: a note that's still being typed is kept, here and in the chat windows.
    fn on_exit(&mut self) {
        self.keep_all_notes();
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if cfg!(debug_assertions) {
            let own = !self.windows.is_empty() || (self.call_win.is_some() && std::env::var_os("KESTREL_CALL_MAIN").is_none());
            if devinput::feed(raw, own) {
                self.dev_minimise(ctx);
            }
        }
    }

    /// What must go on while nothing is drawn: a minimised window gets only this. New messages
    /// notify, calls ring, reminders come and the icon beside the clock answers.
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.solo.is_some() {
            return;
        }
        WINDOW.set(self.window);
        i18n::set_lang(&self.core.cfg().language);
        // nobody is looking at a minimised window, even if Windows never said it lost the focus
        self.focused = ctx.input(|i| i.viewport().focused.unwrap_or(true) && i.viewport().minimized != Some(true));
        self.audio_tick(ctx);
        self.drain_events();
        self.refresh();
        self.shell_tick(ctx, frame);
        self.ring_tick();
        // held back while you were away: shown once you're at the keyboard again
        if self.notif.away_msgs > 0 {
            ctx.request_repaint_after(Duration::from_secs(10));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let cfg = self.core.cfg();
        i18n::set_lang(&cfg.language);
        let want_light = match cfg.theme.as_str() {
            "light" => true,
            "system" => ui.ctx().system_theme() == Some(egui::Theme::Light),
            _ => false,
        };
        let want_wa = cfg.style != "kestrel";
        if SHARP.swap(cfg.sharp_text, std::sync::atomic::Ordering::Relaxed) != cfg.sharp_text {
            setup_style(ui.ctx());
        }
        let theme_key = format!("{want_light}{want_wa}");
        if self.theme_applied != theme_key {
            self.theme_applied = theme_key;
            LIGHT.store(want_light, std::sync::atomic::Ordering::Relaxed);
            WA_STYLE.store(want_wa, std::sync::atomic::Ordering::Relaxed);
            setup_visuals(ui.ctx());
        }
        self.frame_start(ui);
        self.windows_tick(ui.ctx());
        // Dev only: draw as a chat window would (KESTREL_OPEN=solo:<jid>).
        if self.solo.is_some() {
            self.solo_ui(ui);
            self.dev_screenshot(ui);
            return;
        }
        self.media.pump(ui.ctx());
        self.lists_tick();
        self.chan_tick();
        // (what the windows above just changed)
        self.refresh();
        self.lock_tick(ui);
        if self.more.locked {
            self.lock_screen(ui);
            if cfg!(debug_assertions) {
                self.dev_screenshot(ui);
            }
            return;
        }
        self.shortcuts(ui);

        let have_data = !self.chats.is_empty() || self.archived_count > 0 || !self.search.is_empty();
        let linking = matches!(self.conn, ConnState::Qr { .. })
            || (!have_data && matches!(self.conn, ConnState::Starting | ConnState::LoggedOut | ConnState::Connecting));
        if linking {
            egui::CentralPanel::no_frame().frame(Frame::new().fill(BG())).show(ui, |ui| link_screen(ui, &self.conn));
        } else {
            self.call_strip(ui);
            self.rail(ui);
            if self.view == View::Chats && self.selected.as_deref().is_some_and(chanui::is_channel) {
                self.leave_channels();
            }
            match self.view {
                View::Chats | View::Starred => {
                    self.chat_list(ui);
                    self.conversation(ui);
                }
                View::Status => self.status_page(ui),
                View::Channels => self.channels_page(ui),
                View::Communities => self.communities_page(ui),
                View::Calls => self.calls_page(ui),
                View::Agents => self.agents_page(ui),
            View::Automations => self.automations_page(ui),
                View::Settings => self.settings_page(ui),
            }
            self.dialogs(ui);
            self.forward_dialog(ui);
            self.confirm_dialog(ui);
            self.image_viewer(ui);
            self.pdf_viewer(ui);
            self.camera_view(ui);
            self.call_overlay(ui);
        }
        self.toast_overlay(ui);
        if cfg!(debug_assertions) {
            self.dev_screenshot(ui);
        }
    }
}

impl KestrelApp {
    /// Dev-only: minimise, and two seconds later let a new message arrive. It has to notify.
    fn dev_minimise(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        self.core.config.write().unwrap().notify_when_away = true;
        let other = self.chats.iter().filter(|c| Some(&c.jid) != self.selected.as_ref() && !c.is_muted() && !c.archived);
        let Some(mut m) = other.filter_map(|c| self.core.store.messages(&c.jid, 50, None).ok()).flatten().find(|m| !m.from_me && m.kind == "text") else { return };
        m.ts = chrono::Utc::now().timestamp() + 2;
        m.id = "WHILE-MINIMISED".into();
        let core = self.core.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            eprintln!("a message arrives");
            core.emit(crate::core::AppEvent::Message(m));
            std::thread::sleep(Duration::from_secs(3));
            eprintln!("done");
            std::process::exit(0);
        });
    }

    /// Dev-only: `KESTREL_OPEN=<jid|agents|settings|archived>` picks the start
    /// screen and `KESTREL_SHOT=<file.bmp>` saves one frame and quits. Lets us
    /// check the UI without touching the real screen, mouse or focus.
    fn dev_screenshot(&mut self, ui: &mut egui::Ui) {
        self.frames += 1;
        if self.frames == 2 {
            // Offline there is no group metadata: pretend we're a plain member of a locked group.
            if let Ok(role) = std::env::var("KESTREL_FAKE_GROUP") {
                let admin = role == "admin" || role == "long";
                let who = |jid: &str, name: &str, admin: u8, label: &str| crate::features::Participant { jid: jid.into(), name: name.into(), admin, label: label.into() };
                for c in self.chats.iter().filter(|c| c.is_group) {
                    let participants = vec![who("me@s.whatsapp.net", "You", admin as u8, if admin { "House committee" } else { "" }), who("972501111111@s.whatsapp.net", "Maya Cohen", 2, "Treasurer"), who("972502222222@s.whatsapp.net", "Daniel", 0, "")];
                    let mut g = crate::features::GroupInfo { jid: c.jid.clone(), subject: c.name.clone(), participants, locked: true, i_am_admin: admin, approval: admin, admin_reports: admin, ..Default::default() };
                    if role == "long" {
                        g.subject = "ועד הבית והשכנים של רחוב הרצל 12 🏠 Herzl St. residents, parking and garden committee 2026 🌳".into();
                        g.description = "ברוכים הבאים! 👋 כאן מעדכנים על תקלות, חניה וגינה. Please keep it short and to the point, no forwarded messages.\n\nhttps://example.com/a-very-long-link-without-any-spaces/that-goes-on-and-on/and-on/index.html?with=query&and=more\nתודה רבה לכולם".into();
                        g.creator = "Maximiliana Konstantinopoulos-Featherstonehaugh".into();
                        g.created = 1_700_000_000;
                    }
                    self.groups.insert(c.jid.clone(), g);
                    if admin {
                        let ask = |n: &str, d: &str| crate::admin::JoinRequest { jid: format!("9725{d}@s.whatsapp.net"), name: n.into(), ts: 0 };
                        self.admin.requests.insert(c.jid.clone(), (Instant::now(), vec![ask("Noa Levi", "03333333"), ask("+972 50-444-4444", "04444444")]));
                    }
                }
                self.presence.insert("972501111111@s.whatsapp.net".into(), (true, 0));
                // demo_tag: a member's tag beside their name (demo data only)
                if std::env::var("KESTREL_SHOT").is_ok() {
                    for c in self.chats.iter().filter(|c| c.is_group) {
                        if let Ok(v) = self.core.store.messages(&c.jid, 50, None) {
                            if let Some(m) = v.iter().find(|m| m.sender_name == "Daniel") {
                                let _ = self.core.store.set_member_label(&c.jid, &m.sender, "Drinks & music");
                            }
                        }
                    }
                    self.msgs_dirty = true;
                }
            }
            if let Ok(z) = std::env::var("KESTREL_ZOOM") {
                self.viewer_zoom = z.parse().unwrap_or(1.0);
            }
            match std::env::var("KESTREL_OPEN").ok().as_deref() {
                Some("agents") => self.view = View::Agents,
                Some("settings") => self.view = View::Settings,
                Some("status") => self.view = View::Status,
                Some("channels") => self.view = View::Channels,
                Some("communities") => self.view = View::Communities,
                Some("calls") => self.view = View::Calls,
                Some("automations") => self.view = View::Automations,
                Some("rule") => {
                    self.view = View::Automations;
                    self.ai.rule_edit = Some(crate::automation::Rule { name: "AI assistant".into(), action: "ai".into(), when: "away".into(), text: "I'm away. Answer friendly and short.".into(), ..Default::default() });
                }
                Some(x) if x.starts_with("ai:") => {
                    self.open_chat(x[3..].to_string());
                    self.right = Right::Ai;
                    self.ai.result = Some(aiui::AiResult::Replies(vec!["Sure, 8pm works!".into(), "Can we make it 8:30?".into(), "I'll be there 👍".into()]));
                }
                Some(x) if x.starts_with("newchat") => {
                    self.left = Left::NewChat;
                    self.new_chat_query = x[7..].trim_start_matches(':').to_string();
                }
                Some(x) if x.starts_with("event:") => {
                    self.open_chat(x[6..].to_string());
                    self.dialog = Some(Dialog::Event { name: "Family call".into(), description: String::new(), date: "2027-01-02".into(), time: "19:00".into(), end: String::new(), place: String::new(), call: 2 });
                }
                Some("toast") => self.toast = Some((crate::admin::PHONE_SILENT.into(), DANGER, Instant::now())),
                Some(x) if x.starts_with("view:") || x.starts_with("pdf:") => {
                    let rest = &x[x.find(':').unwrap_or(0) + 1..];
                    let (c, id) = rest.split_once('|').unwrap_or((rest, ""));
                    self.open_chat(c.to_string());
                    if let Ok(Some(m)) = self.core.store.find_message(c, id) {
                        if x.starts_with("view:") {
                            self.viewer = Some(m);
                        } else {
                            self.open_media(&m);
                        }
                    }
                }
                Some(x) if x.starts_with("sticker:") => {
                    let (c, file) = x[8..].split_once('|').unwrap_or((&x[8..], ""));
                    self.open_chat(c.to_string());
                    let mut sm = sendmedia::SendMedia::new(vec![std::path::PathBuf::from(file)], false);
                    sm.sticker = true;
                    self.send_media = Some(sm);
                }
                Some(x) if x.starts_with("send:") || x.starts_with("sendedit:") => {
                    let rest = &x[x.find(':').unwrap_or(0) + 1..];
                    let (c, files) = rest.split_once('|').unwrap_or((rest, ""));
                    self.open_chat(c.to_string());
                    self.add_files_to_send(files.split(';').filter(|f| !f.is_empty()).map(std::path::PathBuf::from).collect());
                    if x.starts_with("sendedit:") {
                        if let Some(sm) = &mut self.send_media {
                            sm.demo_edits();
                        }
                    }
                }
                Some(x) if x.starts_with("info:") => {
                    self.open_chat(x[5..].to_string());
                    self.right = Right::Info;
                }
                Some(x) if x.starts_with("play:") || x.starts_with("gif:") => {
                    let rest = &x[x.find(':').unwrap_or(0) + 1..];
                    let (c, id) = rest.split_once('|').unwrap_or((rest, ""));
                    self.open_chat(c.to_string());
                    if let Ok(Some(m)) = self.core.store.find_message(c, id) {
                        if x.starts_with("gif:") {
                            self.toggle_inline_gif(&m);
                        } else {
                            self.toggle_audio(&m);
                        }
                    }
                }
                // a chat window's screen drawn here, or a real second window (off-screen)
                Some(x) if x.starts_with("solo:") => {
                    self.solo = Some(x[5..].to_string());
                    self.open_chat(x[5..].to_string());
                }
                Some(x) if x.starts_with("window:") => {
                    let (j, draft) = x[7..].split_once('|').unwrap_or((&x[7..], ""));
                    self.open_chat(j.to_string());
                    self.composer = draft.to_string();
                    self.open_window(j);
                }
                Some(x) if x.starts_with("rec:") => {
                    self.open_chat(x[4..].to_string());
                    self.av.recorder = Some(crate::av::Recorder::demo());
                }
                Some(x) if x.starts_with("search:") => {
                    self.open_chat(x[7..].to_string());
                    self.right = Right::Search;
                }
                Some(x) if x.starts_with("select:") => {
                    self.open_chat(x[7..].to_string());
                    self.selecting = true;
                }
                Some("archived") => {
                    self.filter = Filter::Archived;
                    self.chats_dirty = true;
                }
                Some(x) if x.starts_with("flow:") => {
                    let (i, pane) = x[5..].split_once('|').unwrap_or((&x[5..], ""));
                    self.dev_flow(i.parse().unwrap_or(0), pane);
                }
                Some(x) if self.dev_more(x) => {}
                Some(jid) if !jid.is_empty() => self.open_chat(jid.to_string()),
                _ => {}
            }
        }
        // the chat or call window takes the picture instead
        if !self.windows.is_empty() || (self.call_win.is_some() && std::env::var_os("KESTREL_CALL_MAIN").is_none()) {
            return;
        }
        self.shoot(ui);
    }

    /// Dev-only: save this window as a picture at the chosen frame, then quit.
    fn shoot(&mut self, ui: &mut egui::Ui) {
        let Ok(path) = std::env::var("KESTREL_SHOT") else { return };
        let at: u64 = std::env::var("KESTREL_SHOT_AT").ok().and_then(|v| v.parse().ok()).unwrap_or(40);
        if self.frames == at {
            let ctx = ui.ctx().clone();
            ui.ctx().request_screenshot(move |img| {
                let _ = write_bmp(&path, &img);
                ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            });
        }
        ui.ctx().request_repaint();
    }
}

fn write_bmp(path: &str, img: &egui::ColorImage) -> std::io::Result<()> {
    let [w, h] = img.resolution();
    let row = w * 3 + (4 - (w * 3) % 4) % 4;
    let size = 54 + row * h;
    let mut b = Vec::with_capacity(size);
    b.extend_from_slice(b"BM");
    b.extend_from_slice(&(size as u32).to_le_bytes());
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(&54u32.to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&(w as i32).to_le_bytes());
    b.extend_from_slice(&(h as i32).to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&24u16.to_le_bytes());
    b.extend_from_slice(&[0; 24]);
    for y in (0..h).rev() {
        let start = b.len();
        for x in 0..w {
            let c = img.pixels()[y * w + x];
            b.extend_from_slice(&[c.b(), c.g(), c.r()]);
        }
        b.resize(start + row, 0);
    }
    std::fs::write(path, b)
}

// ---------------------------------------------------------------- direction helpers

/// A row that reads in the UI's direction (right to left in Hebrew).
fn row_layout() -> Layout {
    if he() { Layout::right_to_left(Align::Center) } else { Layout::left_to_right(Align::Center) }
}

/// A row anchored at the far end (right in English, left in Hebrew).
fn far_layout() -> Layout {
    if he() { Layout::left_to_right(Align::Center) } else { Layout::right_to_left(Align::Center) }
}

/// A column whose items hug the reading start.
fn col_layout() -> Layout {
    Layout::top_down(if he() { Align::Max } else { Align::Min })
}

/// A one-line row in reading direction that only takes the height it needs.
fn hrow<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let size = Vec2::new(ui.available_size_before_wrap().x, ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, row_layout(), add).inner
}

/// Chips in one line that scrolls sideways: with the wheel, or with the arrow that shows at an
/// end where there's more.
fn chip_strip(ui: &mut egui::Ui, salt: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.scope(|ui| {
        ui.style_mut().always_scroll_the_only_direction = true;
        // where an arrow asked to go
        let key = uid((salt, "to"));
        let to = ui.data_mut(|d| d.remove_temp::<f32>(key));
        let mut area = ScrollArea::horizontal().id_salt(salt).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
        if let Some(x) = to {
            area = area.horizontal_scroll_offset(x);
        }
        let out = area.show(ui, |ui| {
            let size = Vec2::new(ui.available_width(), ui.spacing().interact_size.y);
            ui.allocate_ui_with_layout(size, row_layout(), add);
        });
        // the area is as tall as the space it was given: only the chips' line counts
        let r = Rect::from_min_size(out.inner_rect.min, Vec2::new(out.inner_rect.width(), out.content_size.y));
        let most = out.content_size.x - r.width();
        if most < 2.0 {
            return;
        }
        let at = out.state.clamped_offset().x;
        // Hebrew starts at the right end
        let first = ui.data_mut(|d| !std::mem::replace(d.get_temp_mut_or_default::<bool>(uid((salt, "seen"))), true));
        if first && he() {
            ui.data_mut(|d| d.insert_temp(key, most));
            ui.ctx().request_repaint();
        }
        for (left, more) in [(true, at > 2.0), (false, at < most - 2.0)] {
            if !more {
                continue;
            }
            let c = Pos2::new(if left { r.left() + 13.0 } else { r.right() - 13.0 }, r.center().y);
            // the chips fade out under the arrow
            for i in 0..18 {
                let x = if left { r.left() + 24.0 + i as f32 } else { r.right() - 24.0 - i as f32 };
                ui.painter().vline(x, r.y_range(), Stroke::new(1.0, SURFACE().gamma_multiply(1.0 - i as f32 / 18.0)));
            }
            let edge = Rect::from_center_size(c, Vec2::new(26.0, r.height()));
            ui.painter().rect_filled(edge, 0, SURFACE());
            let resp = ui.interact(edge, uid((salt, left)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            let d = if left { -3.0 } else { 3.0 };
            let line = Stroke::new(1.8, if resp.hovered() { TEXT() } else { MUTED() });
            ui.painter().add(egui::Shape::line(vec![c + Vec2::new(-d, -6.0), c + Vec2::new(d, 0.0), c + Vec2::new(-d, 6.0)], line));
            if resp.clicked() {
                let to = at + if left { -170.0 } else { 170.0 };
                ui.data_mut(|d| d.insert_temp(key, to.clamp(0.0, most)));
                ui.ctx().request_repaint();
            }
        }
    });
}

/// Like `hrow`, with items aligned to the top.
fn hrow_top<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let size = Vec2::new(ui.available_size_before_wrap().x, ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, row_layout().with_cross_align(Align::Min), add).inner
}

/// The mouse is on this row, or the menu of its arrow is open.
fn row_hot(ui: &egui::Ui, row: Id, rect: Rect) -> bool {
    ui.rect_contains_pointer(rect) || egui::Popup::is_id_open(ui.ctx(), row.with("arrow").with("popup"))
}

/// The small arrow a row shows under the mouse. It opens the same menu as a right-click, so
/// nothing is reachable only by right-clicking. `at`: the middle of the arrow.
fn row_menu(ui: &mut egui::Ui, row: &egui::Response, at: Pos2, mut menu: impl FnMut(&mut egui::Ui)) {
    let r = Rect::from_center_size(at, Vec2::splat(26.0));
    let arrow = ui.interact(r, row.id.with("arrow"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    if row_hot(ui, row.id, row.rect) {
        let p = ui.painter();
        if arrow.hovered() {
            p.circle_filled(at, 13.0, LINE());
        }
        paint_icon(p, Icon::Chevron, Rect::from_center_size(at, Vec2::splat(12.0)), if arrow.hovered() { TEXT() } else { MUTED() });
    }
    let arrow = if egui::Popup::is_any_open(ui.ctx()) { arrow } else { arrow.tip(tr("Menu")) };
    menu_of(&arrow).show(|ui| menu(ui));
    rmenu(row, |ui| menu(ui));
}

/// The side a menu's text starts at.
fn menu_layout() -> Layout {
    Layout::top_down_justified(if he() { Align::Max } else { Align::Min })
}

/// A menu under its button; in Hebrew it reads, and opens, from the right.
fn menu_of(button: &egui::Response) -> egui::Popup<'_> {
    egui::Popup::menu(button).layout(menu_layout()).align(if he() { egui::RectAlign::BOTTOM_END } else { egui::RectAlign::BOTTOM_START })
}

/// The menu of a right-click.
fn rmenu(at: &egui::Response, menu: impl FnOnce(&mut egui::Ui)) {
    egui::Popup::context_menu(at).layout(menu_layout()).align(if he() { egui::RectAlign::BOTTOM_END } else { egui::RectAlign::BOTTOM_START }).show(menu);
}

/// The menu of a right-click anywhere in a box, also on a photo or a link inside it.
fn rmenu_inside(at: &egui::Response, menu: impl FnOnce(&mut egui::Ui)) {
    let set = if at.container_secondary_clicked() {
        Some(egui::SetOpenCommand::Bool(true))
    } else if at.container_clicked() {
        Some(egui::SetOpenCommand::Bool(false))
    } else {
        None
    };
    menu_of(at).open_memory(set).at_pointer_fixed().show(menu);
}

/// A row that opens a second menu beside the first.
fn submenu(ui: &mut egui::Ui, text: &str, add: impl FnOnce(&mut egui::Ui)) {
    let g = gal(ui, text, 14.0, TEXT());
    use egui::containers::menu::SubMenuButton;
    let b = if he() { SubMenuButton::from_button(egui::Button::new(("⏴", egui::Atom::grow(), g))) } else { SubMenuButton::new(g) };
    b.ui(ui, |ui| {
        ui.set_width(200.0);
        ui.with_layout(menu_layout(), add);
    });
}

/// Tooltips that show Hebrew mixed with keys and names in the right order.
trait Tip {
    fn tip(self, text: impl AsRef<str>) -> egui::Response;
}

impl Tip for egui::Response {
    fn tip(self, text: impl AsRef<str>) -> egui::Response {
        self.on_hover_ui(|ui| {
            let g = rtl_galley(ui.painter(), text.as_ref(), FontId::proportional(13.0), TEXT(), ui.spacing().tooltip_width.min(360.0), false);
            ui.add(egui::Label::new(g));
        })
    }
}

/// The rest of a row, filled from the far end.
fn farrow<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let size = Vec2::new(ui.available_size_before_wrap().x, ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, far_layout(), add).inner
}

/// A page column capped at `w`, anchored at the reading start (right in Hebrew).
fn page<R>(ui: &mut egui::Ui, w: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let w = w.min(ui.available_width());
    ui.with_layout(Layout::top_down(if he() { Align::Max } else { Align::Min }), |ui| {
        ui.allocate_ui_with_layout(Vec2::new(w, ui.available_height()), Layout::top_down(Align::Min), add).inner
    })
    .inner
}

/// A checkbox row whose box sits at the reading start.
fn toggle_row(ui: &mut egui::Ui, text: &str, on: &mut bool) -> bool {
    let g = gal(ui, text, 14.0, TEXT());
    let h = g.size().y.max(20.0) + 8.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
    let p = ui.painter();
    let bx = if he() { rect.right() - 18.0 } else { rect.left() + 2.0 };
    let b = Rect::from_min_size(Pos2::new(bx, rect.center().y - 8.0), Vec2::splat(16.0));
    if *on {
        p.rect_filled(b, 4, ACCENT());
        paint_icon(p, Icon::Check, b.shrink(3.0), ON_ACCENT());
    } else {
        p.rect_stroke(b, 4, Stroke::new(1.5, MUTED()), egui::StrokeKind::Inside);
    }
    let tx = if he() { b.left() - 10.0 - g.size().x } else { b.right() + 10.0 };
    p.galley(Pos2::new(tx, rect.center().y - g.size().y / 2.0), g, TEXT());
    if resp.clicked() {
        *on = !*on;
    }
    resp.clicked()
}

/// A radio row (round button + text), mirrored in Hebrew like `toggle_row`.
fn radio_row(ui: &mut egui::Ui, text: &str, on: bool) -> bool {
    let g = gal(ui, text, 14.0, TEXT());
    let h = g.size().y.max(20.0) + 8.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
    let p = ui.painter();
    let cx = if he() { rect.right() - 10.0 } else { rect.left() + 10.0 };
    let c = Pos2::new(cx, rect.center().y);
    p.circle_stroke(c, 8.0, Stroke::new(1.5, if on { ACCENT() } else { MUTED() }));
    if on {
        p.circle_filled(c, 4.5, ACCENT());
    }
    let tx = if he() { cx - 20.0 - g.size().x } else { cx + 20.0 };
    p.galley(Pos2::new(tx, rect.center().y - g.size().y / 2.0), g, TEXT());
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn side_panel(id: &'static str) -> egui::Panel {
    if he() { egui::Panel::right(id) } else { egui::Panel::left(id) }
}

fn gal(ui: &egui::Ui, s: &str, size: f32, color: Color32) -> Arc<Galley> {
    line_galley(ui.painter(), s, FontId::proportional(size), color)
}

fn label(ui: &mut egui::Ui, s: &str, size: f32, color: Color32) -> egui::Response {
    let g = gal(ui, s, size, color);
    text_twice(ui.add(egui::Label::new(g)))
}

fn text_twice(r: egui::Response) -> egui::Response {
    if r.double_clicked() {
        TWICE.set(true);
    }
    r
}

/// Wrapped text at the available width.
fn para(ui: &mut egui::Ui, s: &str, size: f32, color: Color32) -> egui::Response {
    let w = ui.available_width().max(40.0);
    let g = rtl_galley(ui.painter(), s, FontId::proportional(size), color, w, false);
    text_twice(ui.add(egui::Label::new(g)))
}

/// A title in the middle that wraps onto at most `rows` lines; the whole of it when you point at it.
fn title(ui: &mut egui::Ui, s: &str, size: f32, rows: usize) {
    let w = (ui.available_width() - 40.0).max(60.0);
    let font = FontId::proportional(size);
    let rtl = text::starts_rtl(s);
    let mut lines = text::wrap_logical(ui.painter(), &s.replace('\n', " "), &font, w, true);
    let cut = lines.len() > rows;
    if cut {
        // what doesn't fit goes back on the last line, which is then cut off with "…"
        let rest = lines.split_off(rows - 1).join(" ");
        lines.push(rest);
    }
    let last = lines.len().saturating_sub(1);
    for (i, l) in lines.iter().enumerate() {
        // every line keeps the direction of the whole title
        let l = if rtl { format!("\u{200f}{l}") } else { l.clone() };
        let g = if cut && i == last { truncated(ui.painter(), &l, font.clone(), TEXT(), w) } else { gal(ui, &l, size, TEXT()) };
        let r = ui.add(egui::Label::new(g));
        if cut {
            r.tip(s);
        }
    }
}

fn btn(ui: &mut egui::Ui, s: &str) -> egui::Response {
    let g = gal(ui, s, 14.0, TEXT());
    ui.add(egui::Button::new(g))
}

fn danger_btn(ui: &mut egui::Ui, s: &str) -> egui::Response {
    let g = gal(ui, s, 14.0, DANGER);
    ui.add(egui::Button::new(g))
}

fn primary_button(ui: &mut egui::Ui, s: &str) -> egui::Response {
    let g = gal(ui, s, 14.0, ON_ACCENT());
    ui.add(egui::Button::new(g).fill(ACCENT()).corner_radius(8).min_size(Vec2::new(0.0, 32.0)))
}

// ---------------------------------------------------------------- screens

impl KestrelApp {
    fn shortcuts(&mut self, ui: &mut egui::Ui) {
        let solo = self.solo.is_some();
        // Ctrl+W closes a chat window (Esc only backs out of what's open in it).
        if solo && ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::W)) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        let modal = self.confirm.is_some() || self.forward.is_some() || self.dialog.is_some();
        let ca = Modifiers::CTRL | Modifiers::ALT;
        let nav = ui.input_mut(|i| {
            if i.consume_key(ca | Modifiers::SHIFT, Key::N) {
                Some(1)
            } else if i.consume_key(ca, Key::N) {
                Some(0)
            } else if i.consume_key(ca, Key::Comma) {
                Some(2)
            } else if i.consume_key(ca, Key::P) {
                Some(3)
            } else if i.consume_key(ca | Modifiers::SHIFT, Key::F) {
                Some(4)
            } else if i.consume_key(ca, Key::E) {
                Some(5)
            } else if i.consume_key(ca, Key::G) {
                Some(6)
            } else if i.consume_key(ca, Key::S) {
                Some(7)
            } else {
                None
            }
        });
        match nav {
            Some(0 | 1) if solo => {}
            Some(0) => {
                self.view = View::Chats;
                self.left = Left::NewChat;
                self.new_chat_dirty = true;
            }
            Some(1) => {
                self.view = View::Chats;
                self.left = Left::NewGroupPick;
                self.new_chat_dirty = true;
            }
            Some(2) => self.view = View::Settings,
            // Profile
            Some(3) => {
                self.view = View::Settings;
                self.set_sec = 0;
            }
            Some(4) if self.selected.is_some() => {
                self.right = Right::Search;
                self.focus_chat_search = true;
            }
            Some(5 | 6 | 7) if self.selected.is_some() => {
                self.open_emoji = true;
                self.more.panel_tab = nav.unwrap_or(5) as u8 - 5;
            }
            _ => {}
        }
        if !solo && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K)) {
            self.view = View::Chats;
            ui.memory_mut(|m| m.request_focus(uid(SEARCH)));
        }
        // The short ones people try first: find in this chat, new chat.
        if !modal && self.selected.is_some() && ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::F)) {
            self.right = Right::Search;
            self.focus_chat_search = true;
        }
        if !modal && !solo && ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::N)) {
            self.view = View::Chats;
            self.left = Left::NewChat;
            self.new_chat_dirty = true;
        }
        // Typing with nothing selected goes to the message box.
        let idle = !modal && self.selected.is_some() && (solo || self.view == View::Chats) && self.viewer.is_none() && self.pdf.is_none() && self.send_media.is_none() && !self.selecting;
        if idle && ui.memory(|m| m.focused().is_none()) && !egui::Popup::is_any_open(ui.ctx()) {
            let typed: String = ui.input(|i| i.events.iter().filter_map(|e| if let egui::Event::Text(t) = e { Some(t.as_str()) } else { None }).collect());
            if !typed.trim().is_empty() {
                self.insert_in_composer(ui.ctx(), &typed);
                // the box has the focus now and would type the same letter again
                ui.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(_))));
            }
        }
        if !modal && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            if self.av.recorder.is_some() {
                self.cancel_recording();
            } else if self.close_hints() {
                // only the suggestions went away
            } else if self.pdf.is_some() {
                self.pdf = None;
            } else if self.viewer.is_some() {
                self.viewer = None;
            } else if let Some(sm) = &mut self.send_media {
                if sm.escape() {
                    self.send_media = None;
                }
            } else if self.selecting {
                self.selecting = false;
                self.picked_msgs.clear();
            } else if self.picked_chats.is_some() {
                self.picked_chats = None;
            } else if !matches!(self.left, Left::Chats) {
                self.left = Left::Chats;
            } else if self.right != Right::None {
                self.right = Right::None;
            } else if self.status_view.is_some() && self.view == View::Status {
                self.status_view = None;
            } else if self.reply_to.is_some() || self.editing.is_some() {
                if self.editing.take().is_some() {
                    self.composer.clear();
                }
                self.reply_to = None;
            } else if !self.search.is_empty() {
                self.search.clear();
            } else if self.selected.is_some() && !solo {
                self.close_chat();
            }
        }
        // WhatsApp Web chat shortcuts.
        let cas = Modifiers::CTRL | Modifiers::ALT | Modifiers::SHIFT;
        if let Some(jid) = self.selected.clone() {
            let chat = self.chats.iter().find(|c| c.jid == jid).cloned();
            let name = chat.as_ref().map(|c| c.name.clone()).unwrap_or_default();
            let act = ui.input_mut(|i| {
                if i.consume_key(cas, Key::A) {
                    Some(ChatMenu::Act(ChatAction::Archive(!chat.as_ref().is_some_and(|c| c.archived))))
                } else if i.consume_key(cas, Key::P) {
                    Some(ChatMenu::Act(ChatAction::Pin(!chat.as_ref().is_some_and(|c| c.pinned))))
                } else if i.consume_key(cas, Key::M) {
                    Some(ChatMenu::Act(ChatAction::Mute(if chat.as_ref().is_some_and(|c| c.is_muted()) { 0 } else { -1 })))
                } else if i.consume_key(cas, Key::U) {
                    Some(ChatMenu::Act(ChatAction::MarkUnread))
                } else if i.consume_key(Modifiers::CTRL | Modifiers::ALT, Key::Backspace) {
                    Some(ChatMenu::AskDelete)
                } else {
                    None
                }
            });
            if let Some(a) = act {
                self.do_chat_menu(&jid, &name, a);
            }
        }
        let step = ui.input_mut(|i| {
            if i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab) {
                -1
            } else if i.consume_key(Modifiers::CTRL, Key::Tab) {
                1
            } else {
                0
            }
        });
        if step != 0 && !self.chats.is_empty() && !solo {
            let cur = self.selected.as_ref().and_then(|s| self.chats.iter().position(|c| &c.jid == s));
            let n = self.chats.len() as i64;
            let next = match cur {
                Some(i) => (i as i64 + step).rem_euclid(n),
                None => 0,
            } as usize;
            let jid = self.chats[next].jid.clone();
            self.open_chat(jid);
        }
    }

    fn rail(&mut self, ui: &mut egui::Ui) {
        side_panel("rail")
            .exact_size(64.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(SURFACE()).inner_margin(Margin::symmetric(0, 16)))
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
                    logo(ui.painter(), r);
                    ui.add_space(20.0);
                    let unread = (self.total_unread > 0).then(|| self.total_unread.to_string());
                    let on = matches!(self.view, View::Chats | View::Starred);
                    if rail_button(ui, on, Icon::Chat, unread, tr("Chats")).clicked() {
                        self.leave_channels();
                        self.view = View::Chats;
                    }
                    ui.add_space(6.0);
                    let missed = self.missed_calls_badge();
                    if rail_button(ui, self.view == View::Calls, Icon::Phone, missed, tr("Calls")).clicked() {
                        self.view = View::Calls;
                    }
                    ui.add_space(6.0);
                    let fresh = self.status_badge();
                    if rail_button(ui, self.view == View::Status, Icon::Status, fresh, tr("Status")).clicked() {
                        self.view = View::Status;
                        self.status_dirty = true;
                    }
                    ui.add_space(6.0);
                    let ch_new = self.channels_badge();
                    if rail_button(ui, self.view == View::Channels, Icon::Channel, ch_new, tr("Channels")).clicked() {
                        self.enter_channels();
                    }
                    ui.add_space(6.0);
                    if rail_button(ui, self.view == View::Communities, Icon::Community, None, tr("Communities")).clicked() {
                        self.leave_channels();
                        self.view = View::Communities;
                        self.comm.chat_inside = false;
                    }
                    ui.add_space(14.0);
                    let (sep, _) = ui.allocate_exact_size(Vec2::new(28.0, 1.0), Sense::hover());
                    ui.painter().rect_filled(sep, 0, LINE());
                    ui.add_space(14.0);
                    if rail_button(ui, self.view == View::Automations, Icon::Sparkle, None, tr("AI")).clicked() {
                        self.view = View::Automations;
                    }
                    ui.add_space(6.0);
                    let waiting = (!self.pending.is_empty()).then(|| self.pending.len().to_string());
                    if rail_button(ui, self.view == View::Agents, Icon::Agent, waiting, tr("Agents & MCP")).clicked() {
                        self.view = View::Agents;
                    }
                });
                ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
                    let (color, tip) = match &self.conn {
                        ConnState::Connected { me } => (ACCENT(), format!("{} {}", tr("Connected as"), text::phone_display(me.split(['@', ':']).next().unwrap_or("")))),
                        ConnState::Qr { .. } => (MUTED(), tr("Waiting to be linked").to_string()),
                        ConnState::Connecting | ConnState::Starting => (MUTED(), tr("Connecting…").to_string()),
                        ConnState::LoggedOut => (DANGER, tr("Logged out").to_string()),
                    };
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 4.5, color);
                    resp.tip(tip);
                    ui.add_space(6.0);
                    let me = self.core.wa.me().unwrap_or_default();
                    let my_name = self.core.wa.my_name();
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
                    self.avatar_at(ui, r.center(), 16.0, &my_name, &me);
                    if resp.tip(tr("Profile")).clicked() {
                        self.view = View::Settings;
                        self.set_sec = 0;
                    }
                    ui.add_space(4.0);
                    if rail_button(ui, self.view == View::Settings, Icon::Gear, None, tr("Settings")).clicked() {
                        self.view = View::Settings;
                    }
                });
            });
    }

    fn chat_list(&mut self, ui: &mut egui::Ui) {
        side_panel("chats")
            .resizable(true)
            .default_size(360.0)
            .size_range(280.0..=520.0)
            .frame(Frame::new().fill(SURFACE()))
            .show(ui, |ui| {
                if self.view == View::Starred {
                    self.starred_list(ui);
                    return;
                }
                if !matches!(self.left, Left::Chats) {
                    self.new_chat_list(ui);
                    return;
                }
                let mut menu_pick: Option<&'static str> = None;
                let mut walk: Option<i64> = None;
                Frame::new().inner_margin(Margin { left: 16, right: 16, top: 18, bottom: 8 }).show(ui, |ui| {
                    hrow(ui, |ui| {
                        let title = match self.filter {
                            Filter::Archived => tr("Archived"),
                            Filter::Locked => tr("Locked chats"),
                            _ => tr("Chats"),
                        };
                        label(ui, title, 22.0, TEXT());
                        farrow(ui, |ui| {
                            let r = icon_button(ui, Icon::Dots, tr("Menu"));
                            menu_of(&r).show(|ui| {
                                ui.set_min_width(200.0);
                                for item in ["New group", "New community", "Starred messages", "Select chats", "Mark all as read", "App lock", "Settings", "Log out"] {
                                    if btn(ui, tr(item)).clicked() {
                                        menu_pick = Some(item);
                                    }
                                }
                            });
                            if icon_button(ui, Icon::NewChat, tr("New chat   (Ctrl+Alt+N)")).clicked() {
                                menu_pick = Some("New chat");
                            }
                        });
                    });
                    ui.add_space(12.0);
                    let hint = gal(ui, tr("Search   (Ctrl K)"), 14.0, MUTED());
                    let align = text::field_align(&self.search);
                    // Up, Down and Enter walk the results while you're still typing.
                    if ui.memory(|m| m.has_focus(uid(SEARCH))) && self.search.trim().chars().count() >= 2 {
                        ui.input_mut(|i| {
                            if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                                walk = Some(1);
                            } else if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                                walk = Some(-1);
                            } else if i.consume_key(Modifiers::NONE, Key::Enter) {
                                walk = Some(0);
                            }
                        });
                    }
                    let side = if align == Align::Max { Margin { left: 12, right: 38, top: 8, bottom: 8 } } else { Margin { left: 38, right: 12, top: 8, bottom: 8 } };
                    let search = edit_box(ui, &mut self.search, uid(SEARCH), Lines::One, 14.0, |t| t.hint_text(hint).desired_width(f32::INFINITY).margin(side)).response();
                    smallui::edit_menu(&search, &self.search, |_| {});
                    let lens = Pos2::new(if align == Align::Max { search.rect.right() - 20.0 } else { search.rect.left() + 20.0 }, search.rect.center().y);
                    paint_icon(ui.painter(), Icon::Search, Rect::from_center_size(lens, Vec2::splat(16.0)), MUTED());
                    if smallui::clear_x(ui, &search, &mut self.search) || search.changed() {
                        self.chats_dirty = true;
                        self.small.list_sel = 0;
                    }
                    if !matches!(self.filter, Filter::Archived | Filter::Locked) {
                        ui.add_space(10.0);
                        chip_strip(ui, "filter_chips", |ui| {
                            {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                for (f, name) in [(Filter::All, "All"), (Filter::Unread, "Unread"), (Filter::Favorites, "Favorites"), (Filter::Groups, "Groups"), (Filter::Waiting, "Needs reply")] {
                                    let text = if f == Filter::Unread && self.total_unread > 0 { format!("{}  {}", tr(name), self.total_unread) } else { tr(name).to_string() };
                                    if chip(ui, &text, self.filter == f).clicked() {
                                        self.filter = f;
                                        self.chats_dirty = true;
                                    }
                                }
                                self.list_chips(ui);
                            }
                        });
                    }
                });
                match menu_pick {
                    Some("Starred messages") => {
                        self.view = View::Starred;
                        self.chats_dirty = true;
                    }
                    Some("Mark all as read") => {
                        for c in self.chats.iter().filter(|c| c.unread != 0) {
                            let (core, j) = (self.core.clone(), c.jid.clone());
                            self.core.rt.spawn(async move {
                                let _ = core.mark_read(Actor::Human, &j).await;
                            });
                        }
                    }
                    Some("Settings") => self.view = View::Settings,
                    Some("New chat") => {
                        self.left = Left::NewChat;
                        self.new_chat_dirty = true;
                    }
                    Some("New group") => {
                        self.left = Left::NewGroupPick;
                        self.new_chat_dirty = true;
                    }
                    Some("Select chats") => self.picked_chats = Some(Vec::new()),
                    Some("New community") => {
                        self.dialog = Some(Dialog::More(moreui::MoreDialog::NewCommunity { name: String::new(), description: String::new() }));
                    }
                    // lock now if a password is set, otherwise set one up
                    Some("App lock") if !self.core.cfg().app_lock.is_empty() => self.lock_now(),
                    Some("App lock") => self.dialog = Some(Dialog::More(moreui::MoreDialog::AppLock { pass: String::new(), again: String::new() })),
                    Some("Log out") => self.confirm = Some(Confirm::Logout),
                    _ => {}
                }
                if let Some(picked) = self.picked_chats.clone() {
                    let mut act: Option<ChatAction> = None;
                    let mut read = false;
                    Frame::new().fill(RAISED()).inner_margin(Margin::symmetric(12, 6)).show(ui, |ui| {
                        hrow(ui, |ui| {
                            if icon_button(ui, Icon::Close, tr("Cancel")).clicked() {
                                self.picked_chats = None;
                            }
                            label(ui, &format!("{} {}", picked.len(), tr("selected")), 14.0, TEXT());
                            if !picked.is_empty() {
                                farrow(ui, |ui| {
                                    if icon_button(ui, Icon::Archive, tr("Archive chat")).clicked() {
                                        act = Some(ChatAction::Archive(self.filter != Filter::Archived));
                                    }
                                    if icon_button(ui, Icon::Pin, tr("Pin chat")).clicked() {
                                        act = Some(ChatAction::Pin(true));
                                    }
                                    if icon_button(ui, Icon::Mute, tr("Mute notifications")).clicked() {
                                        act = Some(ChatAction::Mute(-1));
                                    }
                                    if icon_button(ui, Icon::Check, tr("Mark as read")).clicked() {
                                        read = true;
                                    }
                                });
                            }
                        });
                    });
                    if act.is_some() || read {
                        for j in picked {
                            let core = self.core.clone();
                            if let Some(a) = act {
                                self.spawn(async move { core.chat_action(Actor::Human, &j, a).await });
                            } else {
                                self.spawn(async move { core.mark_read(Actor::Human, &j).await.map(|_| ()) });
                            }
                        }
                        self.picked_chats = None;
                    }
                }

                self.update_bar(ui);

                let mut open: Option<String> = None;
                let mut pop_out: Option<String> = None;
                let mut chat_act: Option<(String, String, ChatMenu)> = None;
                let searching = self.search.trim().chars().count() >= 2;
                if matches!(self.filter, Filter::Archived | Filter::Locked) {
                    if list_link(ui, &format!("{}   {}", if he() { "→" } else { "←" }, tr("Back to chats"))).clicked() {
                        self.filter = Filter::All;
                        self.chats_dirty = true;
                    }
                } else if self.filter == Filter::All && !searching {
                    if self.locked_count > 0 && list_link(ui, &format!("🔒   {}      {}", tr("Locked chats"), self.locked_count)).clicked() {
                        self.filter = Filter::Locked;
                        self.chats_dirty = true;
                    }
                    if self.archived_count > 0 && list_link(ui, &format!("{}      {}", tr("Archived"), self.archived_count)).clicked() {
                        self.filter = Filter::Archived;
                        self.chats_dirty = true;
                    }
                }

                let row_h = 70.0;
                if searching {
                    let sel = (self.small.list_sel as i64 + walk.unwrap_or(0)).max(0) as usize;
                    let (take, moved) = (walk == Some(0), walk.is_some_and(|w| w != 0));
                    let mut row = 0usize;
                    // true: this row is the one the arrow keys are on
                    let at = |ui: &egui::Ui, r: &egui::Response, row: &mut usize| {
                        let on = *row == sel;
                        *row += 1;
                        if on && moved {
                            ui.scroll_to_rect(r.rect.expand(8.0), None);
                        }
                        r.clicked() || (on && take)
                    };
                    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        section_label(ui, &format!("{}  ·  {}", tr("CHATS"), self.chats.len()));
                        for c in self.chats.iter().take(30) {
                            let photo = self.media.avatar(ui.ctx(), &self.core, &c.jid);
                            let r = chat_row(ui, c, &chat_who(&self.core, &c.jid, &c.name), row == sel, None, None, row_h, photo.as_ref(), None, (false, None), false);
                            if at(ui, &r, &mut row) {
                                open = Some(c.jid.clone());
                            }
                        }
                        let known: std::collections::HashSet<&str> = self.chats.iter().map(|c| c.jid.as_str()).collect();
                        let people: Vec<_> = self.core.store.people(self.search.trim(), 40).unwrap_or_default().into_iter().filter(|p| !known.contains(p.jid.as_str())).take(15).collect();
                        if !people.is_empty() {
                            section_label(ui, &format!("{}  ·  {}", tr("CONTACTS"), people.len()));
                            for p in &people {
                                let fake = Chat { jid: p.jid.clone(), name: p.name.clone(), last_preview: String::new(), ..Default::default() };
                                let photo = self.media.avatar(ui.ctx(), &self.core, &p.jid);
                                let r = chat_row(ui, &fake, &chat_who(&self.core, &p.jid, &p.name), row == sel, None, None, 60.0, photo.as_ref(), None, (false, None), false);
                                if at(ui, &r, &mut row) {
                                    open = Some(p.jid.clone());
                                }
                            }
                        }
                        let digits: String = self.search.chars().filter(|c| c.is_ascii_digit()).collect();
                        if digits.len() >= 7 && list_link(ui, &format!("📞   {} +{digits}", tr("Chat with"))).clicked() {
                            let (core, d) = (self.core.clone(), digits.clone());
                            self.task(async move { core.wa.check_number(&d).await }, |app, found: Option<String>| match found {
                                Some(j) => app.open_chat(j),
                                None => app.toast = Some((tr("This number isn't on WhatsApp").to_string(), DANGER, Instant::now())),
                            });
                        }
                        section_label(ui, &format!("{}  ·  {}", tr("MESSAGES"), self.search_results.len()));
                        for m in &self.search_results {
                            let r = search_row(ui, &self.core, m, self.search.trim(), row == sel);
                            if at(ui, &r, &mut row) {
                                open = Some(m.chat_jid.clone());
                                self.jump_to = Some(m.id.clone());
                            }
                        }
                    });
                    self.small.list_sel = sel.min(row.saturating_sub(1));
                } else if self.chats.is_empty() {
                    ui.add_space(40.0);
                    ui.vertical_centered(|ui| {
                        let t = if matches!(self.conn, ConnState::Connected { .. }) { tr("Nothing here yet") } else { tr("No chats") };
                        label(ui, t, 14.0, MUTED());
                    });
                } else {
                    // Virtualized: only visible rows are laid out, so thousands of chats stay instant.
                    let lists_all = self.more.lists.clone();
                    ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, self.chats.len(), |ui, range| {
                        for c in &self.chats[range] {
                            let typing = self.typing.get(&c.jid).map(|(w, _)| w.as_str());
                            let draft = self.drafts.get(&c.jid).map(String::as_str);
                            let photo = self.media.avatar(ui.ctx(), &self.core, &c.jid);
                            let picked = self.picked_chats.as_ref().map(|p| p.contains(&c.jid));
                            let marks = (self.more.mention_chats.contains(&c.jid), self.more.reacted.get(&c.jid).map(String::as_str));
                            let resp = chat_row(ui, c, &chat_who(&self.core, &c.jid, &c.name), self.selected.as_deref() == Some(&c.jid), typing, draft, row_h, photo.as_ref(), picked, marks, picked.is_none());
                            smallui::peek(ui, &self.core, &mut self.media, &resp, c, draft);
                            if resp.double_clicked() && self.picked_chats.is_none() {
                                pop_out = Some(c.jid.clone());
                            } else if resp.clicked() {
                                if let Some(p) = self.picked_chats.as_mut() {
                                    if let Some(i) = p.iter().position(|j| j == &c.jid) {
                                        p.remove(i);
                                    } else {
                                        p.push(c.jid.clone());
                                    }
                                } else {
                                    open = Some(c.jid.clone());
                                }
                            }
                            if picked.is_none() {
                                row_menu(ui, &resp, chat_row_arrow(resp.rect), |ui| {
                                    let marks: Vec<(String, bool)> = lists_all.iter().map(|l| (l.name.clone(), l.chats.contains(&c.jid))).collect();
                                    if let Some(a) = chat_menu_items(ui, c, false, &marks) {
                                        chat_act = Some((c.jid.clone(), c.name.clone(), a));
                                    }
                                });
                            }
                        }
                    });
                }
                if let Some(jid) = open {
                    self.open_chat(jid);
                }
                if let Some(jid) = pop_out {
                    self.open_window(&jid);
                }
                if let Some((jid, name, a)) = chat_act {
                    self.do_chat_menu(&jid, &name, a);
                }
            });
    }

    fn starred_list(&mut self, ui: &mut egui::Ui) {
        Frame::new().inner_margin(Margin { left: 16, right: 16, top: 18, bottom: 8 }).show(ui, |ui| {
            hrow(ui, |ui| {
                if icon_button(ui, Icon::Back, tr("Back to chats")).clicked() {
                    self.view = View::Chats;
                }
                label(ui, tr("Starred messages"), 20.0, TEXT());
            });
        });
        let mut open = None;
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if self.starred.is_empty() {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| label(ui, tr("No starred messages"), 14.0, MUTED()));
            }
            for m in &self.starred {
                if search_row(ui, &self.core, m, "", false).clicked() {
                    open = Some((m.chat_jid.clone(), m.id.clone()));
                }
            }
        });
        if let Some((chat, id)) = open {
            self.open_chat(chat);
            self.jump_to = Some(id);
        }
    }

    fn conversation(&mut self, ui: &mut egui::Ui) {
        let wall = moreui::wallpaper_color(&self.core.cfg().wallpaper);
        egui::CentralPanel::no_frame().frame(Frame::new().fill(wall)).show(ui, |ui| {
            let Some(jid) = self.selected.clone() else {
                empty_state(ui, &self.core);
                return;
            };
            let chat = self.chats.iter().find(|c| c.jid == jid).cloned().or_else(|| self.core.store.get_chat(&jid).ok().flatten());
            let name = chat.as_ref().map(|c| c.name.clone()).unwrap_or_else(|| self.core.display_name(&jid));
            let is_group = jid.ends_with("@g.us");
            let is_channel = chanui::is_channel(&jid);
            if self.send_media.is_some() {
                self.send_media_ui(ui, &jid, &name);
                return;
            }

            let mut header_act = None;
            egui::Panel::top("conv_header")
                .show_separator_line(false)
                .frame(Frame::new().fill(SURFACE()).inner_margin(Margin::symmetric(20, 11)))
                .show(ui, |ui| {
                    hrow(ui, |ui| {
                        let (r, ar) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
                        self.avatar_at(ui, r.center(), 20.0, &name, &jid);
                        ui.add_space(6.0);
                        let head = ui.with_layout(col_layout(), |ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            let w = (ui.available_width() - 220.0).max(60.0);
                            who_label(ui, &chat_who(&self.core, &jid, &name), 16.5, TEXT(), w, Sense::hover());
                            let (sub, color) = match self.typing.get(&jid) {
                                _ if is_channel => (self.channel_subtitle(&jid), MUTED()),
                                Some((who, _)) if is_group => (format!("{who} {}", tr("is typing…")), ACCENT()),
                                Some(_) => (tr("typing…").to_string(), ACCENT()),
                                None if is_group => {
                                    let names = self.groups.get(&jid).map(|g| {
                                        let mut v: Vec<String> = g.participants.iter().map(|p| if p.name == "You" { tr("You").to_string() } else { self.core.person(&p.jid).title() }).collect();
                                        v.sort_by_key(|n| n == tr("You"));
                                        v.join(", ")
                                    });
                                    let names = names.unwrap_or_else(|| tr("click here for group info").to_string());
                                    match self.online_count(&jid) {
                                        0 => (names, MUTED()),
                                        n => (format!("{n} {} · {names}", tr("online")), MUTED()),
                                    }
                                }
                                None => match self.presence.get(&jid) {
                                    Some((true, _)) => (tr("online").to_string(), MUTED()),
                                    Some((false, ts)) if *ts > 0 => (format!("{} {}", tr("last seen"), last_seen_label(*ts)), MUTED()),
                                    _ => (tr("click here for contact info").to_string(), MUTED()),
                                },
                            };
                            let g = truncated(ui.painter(), &sub, FontId::proportional(12.5), color, (ui.available_width() - 220.0).max(60.0));
                            ui.add(egui::Label::new(g));
                        });
                        let click = ui.interact(head.response.rect.union(r), uid("conv_head_click"), Sense::click());
                        if click.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() || ar.clicked() {
                            header_act = Some(ChatMenu::Info);
                        }
                        farrow(ui, |ui| {
                            let r = icon_button(ui, Icon::Dots, tr("Menu"));
                            menu_of(&r).show(|ui| {
                                ui.set_min_width(220.0);
                                if is_channel {
                                    self.channel_menu(ui, &jid);
                                } else if let Some(c) = &chat {
                                    let marks: Vec<(String, bool)> = self.more.lists.iter().map(|l| (l.name.clone(), l.chats.contains(&c.jid))).collect();
                                    header_act = chat_menu_items(ui, c, true, &marks);
                                } else if btn(ui, tr("Close chat")).clicked() {
                                    header_act = Some(ChatMenu::Close);
                                }
                            });
                            if icon_button(ui, Icon::Search, tr("Search")).clicked() {
                                header_act = Some(ChatMenu::Search);
                            }
                            self.call_button(ui, &jid);
                            if !is_channel {
                                self.desk_button(ui, &jid);
                            }
                            let ai = icon_button(ui, Icon::Sparkle, tr("AI assistant"));
                            menu_of(&ai).show(|ui| self.ai_chat_menu(ui, &jid, &name));
                        });
                    });
                });
            if let Some(a) = header_act {
                self.do_chat_menu(&jid, &name, a);
                if self.selected.is_none() {
                    return;
                }
            }
            if self.selected.is_none() {
                return;
            }
            if self.right != Right::Desk {
                self.keep_note();
            }
            match self.right {
                Right::Info if is_channel => self.channel_info_panel(ui, &jid, &name),
                Right::Info => self.info_panel(ui, &jid, chat.as_ref(), &name),
                Right::Search => self.search_panel(ui, &jid),
                Right::Ai => self.ai_panel(ui),
                Right::Desk => self.desk_panel(ui, &jid, &name),
                Right::None => {}
            }
            // In a narrow window the panel takes all of it, like WhatsApp: no room for the chat too.
            if ui.available_width() < 40.0 {
                if self.right == Right::None {
                    ui.ctx().request_repaint(); // just closed
                }
                return;
            }

            self.due_bar(ui, &jid);
            // The next event in a group (within a week) sits where a pinned message would.
            let has_pin = chat.as_ref().is_some_and(|c| !c.pinned_msg.is_empty()) && !is_channel;
            if !has_pin && !is_channel {
                let soon = chrono::Utc::now().timestamp() + 7 * 86400;
                if let Some((id, ename, start, _)) = self.upcoming_events(&jid).into_iter().find(|e| e.2 < soon && !self.more.events_hidden.contains(&e.0)) {
                    let (mut go, mut close) = (false, false);
                    egui::Panel::top("event_bar").show_separator_line(false).frame(Frame::new().fill(SURFACE()).inner_margin(Margin::symmetric(20, 6))).show(ui, |ui| {
                        hrow(ui, |ui| {
                            let text = extra::event_line(&ename, start);
                            let g = truncated(ui.painter(), &text, FontId::proportional(13.5), TEXT(), (ui.available_width() - 60.0).max(60.0));
                            if ui.add(egui::Label::new(g).sense(Sense::click())).tip(tr("Upcoming events")).clicked() {
                                go = true;
                            }
                            farrow(ui, |ui| {
                                if icon_button(ui, Icon::Close, tr("Close")).clicked() {
                                    close = true;
                                }
                            });
                        });
                    });
                    if go {
                        self.jump_to = Some(id.clone());
                    }
                    if close {
                        self.more.events_hidden.insert(id);
                    }
                }
            }

            // The pinned message bar.
            if let Some(pid) = chat.as_ref().map(|c| c.pinned_msg.clone()).filter(|p| !p.is_empty() && !is_channel) {
                if let Ok(Some(pm)) = self.core.store.find_message(&jid, &pid) {
                    let mut go = false;
                    let mut unpin = false;
                    egui::Panel::top("pinned_bar").show_separator_line(false).frame(Frame::new().fill(SURFACE()).inner_margin(Margin::symmetric(20, 6))).show(ui, |ui| {
                        hrow(ui, |ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                            paint_icon(ui.painter(), Icon::Pin, r, MUTED());
                            let text = if pm.text.is_empty() { pm.kind.clone() } else { pm.text.clone() };
                            let g = truncated(ui.painter(), &text, FontId::proportional(13.5), TEXT(), (ui.available_width() - 60.0).max(60.0));
                            if ui.add(egui::Label::new(g).sense(Sense::click())).clicked() {
                                go = true;
                            }
                            farrow(ui, |ui| {
                                if icon_button(ui, Icon::Close, tr("Unpin")).clicked() {
                                    unpin = true;
                                }
                            });
                        });
                    });
                    if go {
                        self.jump_to = Some(pm.id.clone());
                    }
                    if unpin {
                        self.do_msg_action(ui, &pm, MsgAction::Unpin);
                    }
                }
            }

            // Agent drafts for this chat sit right above the composer.
            let drafts: Vec<PendingSend> = self.pending.iter().filter(|p| p.to == jid).cloned().collect();
            let announce_only = self.groups.get(&jid).is_some_and(|g| g.announce && !g.i_am_admin);
            let blocked = chat.as_ref().is_some_and(|c| c.blocked);
            egui::Panel::bottom("composer")
                .show_separator_line(false)
                .frame(Frame::new().fill(SURFACE()).inner_margin(Margin::symmetric(16, 12)))
                .show(ui, |ui| {
                    if self.selecting {
                        self.selection_bar(ui);
                        return;
                    }
                    if is_channel {
                        self.channel_footer(ui, &jid);
                        return;
                    }
                    if announce_only {
                        ui.vertical_centered(|ui| label(ui, tr("Only admins can send messages"), 13.5, MUTED()));
                        return;
                    }
                    if blocked {
                        ui.vertical_centered(|ui| {
                            label(ui, tr("You blocked this contact. Unblock to send a message."), 13.5, MUTED());
                            if btn(ui, tr("Unblock")).clicked() {
                                let _ = self.core.store.set_chat_flag(&jid, "blocked", 0);
                                let (core, j) = (self.core.clone(), jid.clone());
                                self.spawn(async move { core.chat_action(Actor::Human, &j, ChatAction::Block(false)).await });
                                self.chats_dirty = true;
                            }
                        });
                        return;
                    }
                    for d in &drafts {
                        if let Some(action) = draft_card(ui, d) {
                            match action {
                                DraftAction::Send => self.resolve_pending(d.id, true),
                                DraftAction::Discard => self.resolve_pending(d.id, false),
                                DraftAction::Edit => {
                                    self.composer = d.text.clone();
                                    self.resolve_pending(d.id, false);
                                }
                            }
                        }
                        ui.add_space(10.0);
                    }
                    self.reply_boxes(ui, &jid);
                    self.composer_bars(ui);
                    self.link_preview_bar(ui);
                    self.composer_row(ui);
                });

            let mut load_older = false;
            let mut ask_phone = false;
            let mut actions: Vec<(usize, MsgAction)> = Vec::new();
            // Going to a message from further back than what's loaded: load up to it first.
            if let Some(j) = self.jump_to.clone().filter(|j| self.scroll.more && !self.messages.iter().any(|m| m.id == *j)) {
                let n = self.core.store.depth_of(&jid, &j);
                if n > 0 {
                    self.history_limit = self.history_limit.max(n + 60);
                    self.load_messages();
                }
            }
            let msgs = std::mem::take(&mut self.messages);
            let jump = self.jump_to.take();
            let marker = self.unread_marker.clone().filter(|(j, ..)| j == &jid).map(|(_, id, n)| (id, n));
            let first_unread = marker.as_ref().and_then(|(id, _)| msgs.iter().position(|m| m.id == *id));
            let mut to_end = std::mem::take(&mut self.scroll_bottom);
            // Just opened: the first frame only measures, then the list is put in its place.
            let fresh = self.scroll.fresh;
            let place = self.scroll.place.take();
            // (first message, how many, top, bottom) of every row, from the top of the list
            let mut rows: Vec<(usize, usize, f32, f32)> = Vec::with_capacity(msgs.len());
            // (message, top, bottom) on the screen, of those drawn: the whole line answers a double-click
            let mut lines: Vec<(usize, f32, f32)> = Vec::new();
            // Page Up and Page Down read back through the chat, also while the message box has the keyboard.
            let mut page = 0.0;
            if self.confirm.is_none() && self.dialog.is_none() && self.viewer.is_none() && self.pdf.is_none() {
                let box_empty = self.composer.is_empty();
                ui.input_mut(|i| {
                    page = f32::from(i8::from(i.consume_key(Modifiers::NONE, Key::PageUp))) - f32::from(i8::from(i.consume_key(Modifiers::NONE, Key::PageDown)));
                    to_end |= box_empty && i.consume_key(Modifiers::NONE, Key::End);
                });
            }
            let mut drawn = 0.0;
            let mut bg_act = None;
            // The messages keep to their own part. A scroll area only cuts off what it scrolls, so
            // without this they would draw, and take clicks, under the panel beside them.
            ui.shrink_clip_rect(ui.available_rect_before_wrap());
            let mut sa = ScrollArea::vertical()
                .auto_shrink([false, false])
                .stick_to_bottom(!fresh && self.scroll.goal.is_none() && jump.is_none())
                .id_salt(("msgs", jid.as_str(), self.scroll.opened));
            if let Some(y) = place {
                sa = sa.vertical_scroll_offset(y);
            }
            let area = sa.show(ui, |ui| {
                    let clip = ui.clip_rect();
                    let origin = ui.max_rect().top();
                    // Right-click between the messages: the chat's own menu. Added first, so messages win.
                    let bg = ui.interact(clip, uid("chat_bg"), Sense::click());
                    rmenu(&bg, |ui| {
                        ui.set_min_width(200.0);
                        let mut item = |ui: &mut egui::Ui, t: &str, a: ChatMenu| {
                            if btn(ui, tr(t)).clicked() {
                                bg_act = Some(a);
                            }
                        };
                        item(ui, if is_channel { "Channel info" } else if is_group { "Group info" } else { "Contact info" }, ChatMenu::Info);
                        item(ui, "Select messages", ChatMenu::Select);
                        item(ui, "Search", ChatMenu::Search);
                        if !is_channel {
                            item(ui, "Notes & reminders", ChatMenu::Desk);
                        }
                        if self.solo.is_none() {
                            item(ui, "Open in its own window", ChatMenu::Window);
                            item(ui, "Close chat", ChatMenu::Close);
                        }
                    });
                    // room for the pictures beside other people's messages in a group
                    let face = if is_group { 38 } else { 0 };
                    let margin = Margin { left: 28 + if he() { 0 } else { face }, right: 28 + if he() { face } else { 0 }, top: 16, bottom: 16 };
                    Frame::new().inner_margin(margin).show(ui, |ui| {
                        if self.scroll.more {
                            // older ones follow by themselves when you get near the top
                            load_older = !fresh && place.is_none() && clip.top() - origin < clip.height();
                        } else if !is_channel && !msgs.is_empty() && self.online() {
                            ui.vertical_centered(|ui| {
                                if btn(ui, tr("Get older messages from your phone")).clicked() {
                                    ask_phone = true;
                                }
                            });
                            ui.add_space(8.0);
                        }
                        let max_w = (ui.available_width() * 0.66).clamp(220.0, 620.0);
                        let mut last_day = None;
                        let mut last_key = String::new();
                        let mut skip = 0usize;
                        for (i, m) in msgs.iter().enumerate() {
                            // photos already drawn inside an album
                            if skip > 0 {
                                skip -= 1;
                                continue;
                            }
                            let day = Local.timestamp_opt(m.ts, 0).single().map(|d| d.date_naive());
                            let new_day = day != last_day;
                            if new_day {
                                last_key.clear();
                            }
                            last_day = day;
                            let key = if m.kind == "system" { String::new() } else if m.from_me { "\u{0}me".to_string() } else { m.sender.clone() };
                            let new_run = key != last_key;
                            let run = if self.selecting || m.kind == "system" { 0 } else { album_run(&msgs, i, first_unread) };
                            // Rows away from the screen are only left room for: as much as they took
                            // when last drawn, or a guess. That keeps any chat fast, however long.
                            let top = ui.cursor().top();
                            let known = self.scroll.heights.get(&m.id).copied();
                            let h = known.unwrap_or_else(|| guess_height(m, max_w, run) + if new_day { 42.0 } else { 0.0 });
                            let margin = clip.height();
                            if fresh || top + h < clip.top() - margin || top > clip.bottom() + margin {
                                ui.allocate_space(Vec2::new(1.0, (h - ui.spacing().item_spacing.y).max(0.0)));
                                rows.push((i, run.max(1), top - origin, top + h - origin));
                                skip = run.saturating_sub(1);
                                last_key = key;
                                continue;
                            }
                            if new_day {
                                ui.add_space(10.0);
                                let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::hover());
                                smallui::day_pill(ui, r.center(), &day_label(m.ts), 1.0);
                                ui.add_space(6.0);
                            }
                            if first_unread == Some(i) {
                                ui.add_space(8.0);
                                let n = marker.as_ref().map_or(0, |(_, n)| *n);
                                Frame::new().fill(SURFACE()).inner_margin(Margin::symmetric(0, 4)).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.vertical_centered(|ui| label(ui, &format!("{n} {}", if n == 1 { tr("unread message") } else { tr("unread messages") }), 12.5, ACCENT()));
                                });
                            }
                            if m.kind == "system" {
                                ui.add_space(4.0);
                                if let Some(a) = self.notice_line(ui, m, max_w) {
                                    actions.push((i, a));
                                }
                                ui.add_space(4.0);
                                last_key = key;
                                let h = ui.cursor().top() - top;
                                self.scroll.heights.insert(m.id.clone(), h);
                                rows.push((i, 1, top - origin, top + h - origin));
                                continue;
                            }
                            if new_run {
                                ui.add_space(6.0);
                            }
                            let at = ui.cursor().top();
                            if run > 0 {
                                let (_, act) = self.album(ui, &msgs[i..i + run], is_group && !m.from_me && new_run, max_w);
                                if let Some((k, a)) = act {
                                    actions.push((i + k, a));
                                }
                                skip = run - 1;
                                last_key = key;
                                lines.push((i, at, ui.cursor().top()));
                                let h = ui.cursor().top() - top;
                                self.scroll.heights.insert(m.id.clone(), h);
                                rows.push((i, run, top - origin, top + h - origin));
                                continue;
                            }
                            let (resp, act) = self.bubble(ui, m, is_group && !m.from_me && new_run, max_w, is_group, new_run);
                            if self.selecting {
                                let on = self.picked_msgs.iter().any(|p| p.id == m.id);
                                let row = Rect::from_x_y_ranges(ui.max_rect().x_range(), resp.rect.y_range());
                                if on {
                                    ui.painter().rect_filled(row, 0, ACCENT().gamma_multiply(0.12));
                                }
                                // at the edge, clear of the pictures of people in a group
                                let cb = Rect::from_center_size(Pos2::new(if he() { clip.right() - 15.0 } else { clip.left() + 13.0 }, row.center().y), Vec2::splat(16.0));
                                if on {
                                    ui.painter().rect_filled(cb, 4, ACCENT());
                                    paint_icon(ui.painter(), Icon::Check, cb.shrink(3.0), ON_ACCENT());
                                } else {
                                    ui.painter().rect_stroke(cb, 4, Stroke::new(1.5, MUTED()), egui::StrokeKind::Inside);
                                }
                                if ui.interact(row, uid(("pick", &m.id)), Sense::click()).clicked() {
                                    let from = self.pick_from.replace(m.id.clone()).filter(|_| ui.input(|i| i.modifiers.shift));
                                    if let Some(j) = from.and_then(|f| msgs.iter().position(|p| p.id == f)) {
                                        // Shift: everything from the last one to here
                                        for p in msgs[i.min(j)..=i.max(j)].iter().filter(|p| p.kind != "system") {
                                            if !self.picked_msgs.iter().any(|x| x.id == p.id) {
                                                self.picked_msgs.push(p.clone());
                                            }
                                        }
                                    } else if on {
                                        self.picked_msgs.retain(|p| p.id != m.id);
                                    } else {
                                        self.picked_msgs.push(m.clone());
                                    }
                                }
                            }
                            if let Some(a) = act {
                                actions.push((i, a));
                            }
                            last_key = key;
                            lines.push((i, at, ui.cursor().top()));
                            let h = ui.cursor().top() - top;
                            self.scroll.heights.insert(m.id.clone(), h);
                            rows.push((i, 1, top - origin, top + h - origin));
                        }
                    });
                    if let Some(p) = bg.interact_pointer_pos().filter(|_| bg.double_clicked()) {
                        if let Some((i, ..)) = lines.iter().find(|(i, a, b)| (*a..*b).contains(&p.y) && self.can_answer(&msgs[*i])) {
                            actions.push((*i, MsgAction::Reply));
                        }
                    }
                    drawn = clip.top() - origin;
                    if !fresh {
                        let max = (ui.min_rect().bottom() - origin - clip.height()).max(0.0);
                        let mut go = None;
                        if page != 0.0 {
                            go = Some(drawn - page * clip.height() * 0.85);
                        }
                        if to_end {
                            go = Some(max);
                        }
                        if let Some(j) = &jump {
                            if let Some(r) = rows.iter().find(|r| msgs[r.0..r.0 + r.1].iter().any(|m| m.id == *j)) {
                                go = Some((r.2 + r.3 - clip.height()) / 2.0);
                                self.flash = Some((j.clone(), Instant::now()));
                            }
                        }
                        // Near: a quick glide. Far: straight there, as the way isn't measured yet.
                        let far = |y: f32| (y - drawn).abs() > clip.height() * 1.5;
                        if to_end && far(max) {
                            self.scroll.goal = Some(Goal::End);
                        } else if let (Some(j), true) = (&jump, go.is_some_and(far)) {
                            self.scroll.goal = Some(Goal::Middle(j.clone()));
                        } else if let Some(y) = go {
                            ui.scroll_with_delta(Vec2::new(0.0, drawn - y.clamp(0.0, max)));
                        }
                    }
                });
            let height = area.inner_rect.height();
            let max = (area.content_size.y - height).max(0.0);
            let row_of = |id: &str| rows.iter().find(|r| msgs[r.0..r.0 + r.1].iter().any(|m| m.id == id));
            let first_seen = rows.iter().find(|r| r.3 > drawn + 1.0);
            let top_ts = first_seen.map(|r| msgs[r.0].ts);
            let mut put = None;
            if fresh {
                self.scroll.fresh = false;
                if let Some(j) = &jump {
                    self.flash = Some((j.clone(), Instant::now()));
                }
                self.scroll.goal = Some(match (&jump, &marker) {
                    (Some(j), _) if row_of(j).is_some() => Goal::Middle(j.clone()),
                    (None, Some((id, _))) if first_unread.is_some() => Goal::Top(id.clone()),
                    _ => Goal::End,
                });
            }
            if let Some(goal) = self.scroll.goal.take() {
                // What's drawn there gets measured, which can move the place: again until it holds.
                let y = match &goal {
                    Goal::End => max,
                    Goal::Top(id) => row_of(id).map_or(max, |r| r.2 - 8.0),
                    Goal::Middle(id) => row_of(id).map_or(max, |r| (r.2 + r.3 - height) / 2.0),
                };
                let y = y.clamp(0.0, max);
                if fresh || ((y - drawn).abs() > 0.5 && self.scroll.tries < 12) {
                    self.scroll.tries = if fresh { 0 } else { self.scroll.tries + 1 };
                    self.scroll.goal = Some(goal);
                    put = Some(y);
                } else {
                    self.scroll.tries = 0;
                }
            } else if let (false, Some((id, y))) = (self.scroll.at_end, self.scroll.anchor.take()) {
                // Something above the screen changed its height (older messages came, a photo or a
                // link preview loaded): what you're reading stays where it is.
                put = row_of(&id).map(|r| r.2 - y).filter(|d| d.abs() > 0.5).map(|d| area.state.clamped_offset().y + d);
            } else if self.scroll.at_end && (max - drawn).abs() > 0.5 && (max - area.state.clamped_offset().y).abs() < 1.0 {
                // still at the end, which moved: draw it there right away
                put = Some(max);
            }
            if put.is_some() {
                ui.ctx().request_discard("the messages moved");
                ui.ctx().request_repaint();
            }
            if let Some(y) = put {
                self.scroll.place = Some(y.clamp(0.0, max));
            }
            if put.is_none() && !is_channel && self.online() {
                let seen = rows.iter().rev().filter(|r| r.3 > drawn && r.2 < drawn + height).flat_map(|r| (r.0..r.0 + r.1).rev());
                let gap = media_gap(&msgs, seen, &self.gaps.asked);
                self.fill_gap(ui.ctx(), &jid, &msgs, gap);
            }
            self.scroll.at_end = max - self.scroll.place.unwrap_or(area.state.clamped_offset().y) < 1.0;
            self.scroll.anchor = rows.iter().find(|r| r.2 >= drawn).or(first_seen).map(|r| (msgs[r.0].id.clone(), r.2));
            // Scroll-to-bottom button with a count of new messages.
            let off = area.content_size.y - area.state.clamped_offset().y - area.inner_rect.height();
            self.at_bottom = off < 80.0;
            if cfg!(debug_assertions) && std::env::var_os("KESTREL_SCROLL_LOG").is_some() {
                eprintln!("scroll frame={} offset={:.1} of={:.1} msgs={} dt={:.0}ms", ui.ctx().cumulative_frame_nr(), area.state.unclamped_offset().y, area.content_size.y - area.inner_rect.height(), msgs.len(), ui.input(|i| i.unstable_dt) * 1000.0);
            }
            if fresh || place.is_some() {
                // putting the list in its place isn't scrolling
                self.small.scrolled = None;
            }
            self.floating_day(ui, area.inner_rect, area.state.clamped_offset().y, top_ts, off < 2.0);
            self.drop_overlay(ui, area.inner_rect, &name);
            if let Some(a) = bg_act {
                self.do_chat_menu(&jid, &name, a);
            }
            if self.at_bottom {
                self.new_below = 0;
                // (not while a quote is being followed from down here)
                let following = self.jump_to.is_some() || self.flash.as_ref().is_some_and(|(_, t)| t.elapsed() < Duration::from_millis(1500)) || actions.iter().any(|(_, a)| matches!(a, MsgAction::Jump(_)));
                if !following && self.scroll.goal.is_none() {
                    self.came_from = None;
                }
            } else {
                let c = Pos2::new(if he() { area.inner_rect.left() + 36.0 } else { area.inner_rect.right() - 36.0 }, area.inner_rect.bottom() - 30.0);
                let r = Rect::from_center_size(c, Vec2::splat(40.0));
                let resp = ui.interact(r, uid("to_bottom"), Sense::click());
                let p = ui.painter();
                p.circle_filled(c, 20.0, RAISED());
                p.circle_stroke(c, 20.0, Stroke::new(1.0, LINE()));
                paint_icon(p, Icon::Down, r.shrink(12.0), TEXT());
                if self.new_below > 0 {
                    let b = Rect::from_center_size(c + Vec2::new(12.0, -18.0), Vec2::new(22.0, 18.0));
                    p.rect_filled(b, 9, ACCENT());
                    p.text(b.center(), Align2::CENTER_CENTER, self.new_below.min(99).to_string(), FontId::proportional(11.0), ON_ACCENT());
                }
                if resp.clicked() {
                    // back to the answer whose quote you followed, and only then all the way down
                    if let Some(id) = self.came_from.take() {
                        self.jump_to = Some(id);
                    } else {
                        self.scroll_bottom = true;
                        self.unread_marker = None;
                        self.msgs_dirty = true;
                    }
                }
            }
            for (i, a) in actions {
                if let Some(m) = msgs.get(i) {
                    self.do_msg_action(ui, m, a);
                }
            }
            if self.messages.is_empty() {
                self.messages = msgs;
            }
            if load_older {
                self.history_limit += 300;
                self.load_messages();
                ui.ctx().request_repaint();
            }
            if ask_phone {
                self.older_from_phone(&jid);
            }
        });
    }

    /// Reply / edit preview above the composer.
    fn composer_bars(&mut self, ui: &mut egui::Ui) {
        let (title, body, color) = if let Some(m) = &self.editing {
            (tr("Edit message").to_string(), m.text.clone(), ACCENT())
        } else if let Some(m) = &self.reply_to {
            let who = if m.from_me { tr("You").to_string() } else { self.core.person(&m.sender).line() };
            (who, self.preview_text(&m.text), color_for(&m.sender))
        } else {
            return;
        };
        let mut cancel = false;
        // A click on it goes to the message, when that one is in this chat. Its area comes first,
        // so the X inside wins.
        let from = self.editing.as_ref().or(self.reply_to.as_ref()).filter(|m| self.selected.as_ref() == Some(&m.chat_jid)).map(|m| m.id.clone());
        let bar = ui.scope_builder(egui::UiBuilder::new().sense(if from.is_some() { Sense::click() } else { Sense::hover() }), |ui| Frame::new().fill(RAISED()).corner_radius(10).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
            ui.style_mut().interaction.selectable_labels = false;
            ui.set_width(ui.available_width());
            hrow(ui, |ui| {
                let (bar, _) = ui.allocate_exact_size(Vec2::new(3.0, 34.0), Sense::hover());
                ui.painter().rect_filled(bar, 2, color);
                ui.with_layout(col_layout(), |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    label(ui, &title, 13.0, color);
                    let w = (ui.available_width() - 40.0).max(60.0);
                    let g = truncated(ui.painter(), &body, FontId::proportional(13.0), MUTED(), w);
                    ui.add(egui::Label::new(g));
                });
                farrow(ui, |ui| {
                    if icon_button(ui, Icon::Close, tr("Cancel")).clicked() {
                        cancel = true;
                    }
                });
            });
        }));
        ui.add_space(8.0);
        if let Some(id) = from {
            if bar.response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !cancel {
                self.jump_to = Some(id);
            }
        }
        if cancel {
            if self.editing.take().is_some() {
                self.composer.clear();
            }
            self.reply_to = None;
        }
    }

    fn composer_row(&mut self, ui: &mut egui::Ui) {
        if self.av.recorder.is_some() {
            self.recorder_row(ui);
            return;
        }
        let id = uid(COMPOSER);
        let focused = ui.memory(|m| m.has_focus(id));
        let row = ui.available_rect_before_wrap();
        // Suggestions first: while they show, Enter and the arrows belong to them.
        self.composer_hints(ui, id, focused, row);
        self.format_bar(ui, id, focused, row);
        // Up in an empty box corrects the last thing you sent (WhatsApp allows it for 15 minutes).
        if focused && self.composer.is_empty() && self.editing.is_none() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp)) {
            let since = chrono::Utc::now().timestamp() - 15 * 60;
            if let Some(m) = self.messages.iter().rev().find(|m| m.from_me && m.kind == "text" && !m.deleted && m.ts > since).cloned() {
                self.do_msg_action(ui, &m, MsgAction::Edit);
                let n = self.composer.chars().count();
                smallui::select(ui.ctx(), id, n, n);
            }
        }
        if self.editing.is_none() {
            let step = ui.input_mut(|i| i8::from(i.consume_key(Modifiers::CTRL, Key::ArrowUp)) - i8::from(i.consume_key(Modifiers::CTRL, Key::ArrowDown)));
            if step != 0 {
                self.step_reply(step > 0);
                ui.memory_mut(|m| m.request_focus(id));
            }
        }
        let enter_sends = self.core.cfg().enter_sends;
        let send_now = focused
            && ui.input_mut(|i| if enter_sends { i.consume_key(Modifiers::NONE, Key::Enter) } else { i.consume_key(Modifiers::CTRL, Key::Enter) });
        let btn_d = 40.0;
        // attach, emoji and AI buttons (plus a spinner while AI rewrites)
        let icons = if self.ai.busy == Some("rewrite") { 4.0 } else { 3.0 };
        let field_w = (ui.available_width() - btn_d - icons * 34.0 - 30.0).max(80.0);
        let mut emoji_pick: Option<&'static str> = None;
        let mut attach_pick: Option<bool> = None;
        let mut dialog_pick: Option<Dialog> = None;
        let mut sticker_pick = false;
        // Ctrl+B / Ctrl+I / Ctrl+Shift+X wrap the selection (or the whole text) in WhatsApp markers.
        if focused {
            let mark = ui.input_mut(|i| {
                if i.consume_key(Modifiers::CTRL, Key::B) {
                    Some("*")
                } else if i.consume_key(Modifiers::CTRL, Key::I) {
                    Some("_")
                } else if i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::X) {
                    Some("~")
                } else if i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::M) {
                    Some("```")
                } else {
                    None
                }
            });
            if let Some(mk) = mark {
                let all = self.composer.chars().count();
                let (a, b) = smallui::selection(ui.ctx(), id).filter(|(a, b)| a != b).unwrap_or((0, all));
                self.format_selection(ui.ctx(), id, a, b, mk);
            }
        }
        // The row is as tall as the box was, and everything sits on its last line.
        let row_h = self.small.comp_h.max(btn_d);
        let lay = if he() { Layout::right_to_left(Align::Max) } else { Layout::left_to_right(Align::Max) };
        ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), row_h), lay, |ui| {
            let a = composer_icon(ui, Icon::Plus, tr("Attach"));
            menu_of(&a).show(|ui| {
                ui.set_min_width(200.0);
                if menu_icon(ui, Icon::Photo, tr("Photos & videos")).clicked() {
                    attach_pick = Some(true);
                }
                if menu_icon(ui, Icon::Video, tr("Camera")).clicked() {
                    self.open_camera(cameraui::For::Chat);
                }
                if menu_icon(ui, Icon::Smile, tr("New sticker")).clicked() {
                    sticker_pick = true;
                }
                if menu_icon(ui, Icon::Doc, tr("Document")).clicked() {
                    attach_pick = Some(false);
                }
                if menu_icon(ui, Icon::Person, tr("Contact")).clicked() {
                    dialog_pick = Some(Dialog::Contact { query: String::new() });
                }
                if menu_icon(ui, Icon::Poll, tr("Poll")).clicked() {
                    dialog_pick = Some(Dialog::Poll { question: String::new(), options: vec![String::new(), String::new()], multi: true, to: None });
                }
                if menu_icon(ui, Icon::Calendar, tr("Event")).clicked() {
                    let tomorrow = Local::now() + chrono::Duration::days(1);
                    dialog_pick = Some(Dialog::Event { name: String::new(), description: String::new(), date: tomorrow.format("%Y-%m-%d").to_string(), time: "18:00".into(), end: String::new(), place: String::new(), call: 0 });
                }
                if menu_icon(ui, Icon::Globe, tr("Location")).clicked() {
                    dialog_pick = Some(Dialog::Location { lat: String::new(), lon: String::new(), name: String::new() });
                }
                ui.separator();
                if menu_icon(ui, Icon::Boxes, tr("Message box…")).clicked() {
                    // what you already typed becomes its text
                    dialog_pick = Some(Dialog::More(moreui::MoreDialog::Box(crate::desk::BoxMsg { body: self.composer.trim().to_string(), ..Default::default() })));
                }
                if menu_icon(ui, Icon::Bolt, tr("Quick reply   ( / )")).clicked() {
                    self.composer = "/".into();
                    smallui::select(ui.ctx(), id, 1, 1);
                    ui.memory_mut(|m| m.request_focus(id));
                }
                if !self.composer.trim().is_empty() && menu_icon(ui, Icon::Clock, tr("Schedule message…")).clicked() {
                    dialog_pick = Some(schedule_dialog());
                }
            });
            let e = composer_icon(ui, Icon::Smile, tr("Emoji   (Ctrl+Alt+E)"));
            if std::mem::take(&mut self.open_emoji) {
                egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&e));
            }
            menu_of(&e).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                emoji_pick = self.emoji_panel(ui);
            });
            let sp = composer_icon(ui, Icon::Sparkle, tr("AI: rewrite or translate"));
            menu_of(&sp).show(|ui| self.ai_composer_menu(ui));
            if self.ai.busy == Some("rewrite") {
                ui.spinner();
            }
            let hint = gal(ui, tr("Type a message"), 15.0, MUTED());
            // The box is placed by hand: as tall as its text was last time, one line at first.
            let (r, _) = ui.allocate_exact_size(Vec2::new(field_w, self.small.comp_h.max(btn_d)), Sense::hover());
            ui.painter().rect_filled(r, 20, RAISED());
            let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(Vec2::new(14.0, if r.height() < 45.0 { 5.0 } else { 10.0 }))).layout(Layout::top_down(Align::Min)));
            // about seven lines, then it scrolls
            let out = ScrollArea::vertical().id_salt("composer_scroll").max_height(150.0).min_scrolled_height(150.0).auto_shrink([false, true]).show(&mut inner, |ui| {
                edit_box(ui, &mut self.composer, id, Lines::Many, 15.0, |t| {
                    t.frame(Frame::NONE).hint_text(hint).desired_rows(1).desired_width(f32::INFINITY).min_size(Vec2::ZERO)
                })
            });
            // one line sits in the middle of a round box; more get some air
            let text_h = out.content_size.y.min(150.0);
            let h = if text_h < 34.0 { btn_d } else { text_h + 20.0 };
            if (h - self.small.comp_h).abs() > 0.5 {
                self.small.comp_h = h;
                ui.ctx().request_repaint();
            }
            let edit = out.inner;
            self.composer_spelling(ui, &edit, id);
            let can_send = !self.composer.trim().is_empty();
            // An empty box: the button records a voice message instead, like WhatsApp.
            let mic = !can_send && self.editing.is_none();
            let (r, b) = ui.allocate_exact_size(Vec2::splat(btn_d), Sense::click());
            let p = ui.painter();
            p.circle_filled(r.center(), btn_d / 2.0, if can_send { ACCENT() } else if mic && b.hovered() { LINE() } else { RAISED() });
            let icon = if self.editing.is_some() { Icon::Check } else { Icon::Send };
            if mic {
                avui::paint_mic(p, r.shrink(11.0), TEXT());
            } else {
                paint_icon(p, icon, r.shrink(12.0), if can_send { ON_ACCENT() } else { MUTED() });
            }
            if (send_now || b.clicked()) && can_send {
                self.send_composer();
                edit.out.response.request_focus();
            } else if b.clicked() && mic {
                self.start_recording();
            }
            let b = b.tip(if mic { tr("Record a voice message") } else { tr("Right-click to schedule") });
            rmenu(&b, |ui| {
                ui.set_min_width(200.0);
                if btn(ui, tr("Schedule message…")).clicked() {
                    dialog_pick = Some(schedule_dialog());
                    ui.close();
                }
            });
        });
        if let Some(e) = emoji_pick {
            self.insert_in_composer(ui.ctx(), e);
        }
        if let Some(photos) = attach_pick {
            self.attach(photos);
        }
        if sticker_pick {
            self.new_sticker();
        }
        if dialog_pick.is_some() {
            self.dialog = dialog_pick;
        }
        // Tell the other side we're typing (at most every 8 s), and stop after a pause.
        let jid = self.selected.clone().unwrap_or_default();
        let typing_now = focused && !self.composer.is_empty() && ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Text(_))));
        if typing_now && self.typing_sent.is_none_or(|t| t.elapsed() > Duration::from_secs(8)) && self.core.cfg().send_typing {
            self.typing_sent = Some(Instant::now());
            let (core, j) = (self.core.clone(), jid.clone());
            self.core.rt.spawn(async move {
                let _ = core.wa.typing(&j, true).await;
            });
        } else if self.typing_sent.is_some_and(|t| t.elapsed() > Duration::from_secs(10)) {
            self.typing_sent = None;
            let (core, j) = (self.core.clone(), jid.clone());
            self.core.rt.spawn(async move {
                let _ = core.wa.typing(&j, false).await;
            });
        }
    }

    /// Bottom bar while selecting messages.
    fn selection_bar(&mut self, ui: &mut egui::Ui) {
        let n = self.picked_msgs.len();
        let mut picked = self.picked_msgs.clone();
        picked.sort_by_key(|m| m.ts);
        hrow(ui, |ui| {
            if icon_button(ui, Icon::Close, tr("Cancel")).clicked() {
                self.selecting = false;
                self.picked_msgs.clear();
            }
            label(ui, &format!("{n} {}", tr("selected")), 15.0, TEXT());
            if n == 0 {
                return;
            }
            farrow(ui, |ui| {
                if btn(ui, tr("Forward")).clicked() {
                    self.forward = Some(Forward { msgs: picked.clone(), query: String::new(), results: Vec::new(), picked: Vec::new(), dirty: true });
                    self.selecting = false;
                }
                if danger_btn(ui, tr("Delete")).clicked() {
                    self.confirm = Some(Confirm::DeleteMany(picked.clone()));
                }
                if btn(ui, tr("Copy")).clicked() {
                    let text = picked
                        .iter()
                        .map(|m| format!("[{}] {}: {}", full_time(m.ts), if m.from_me { tr("You").to_string() } else { m.sender_name.clone() }, m.text))
                        .collect::<Vec<_>>()
                        .join("\n");
                    ui.ctx().copy_text(text);
                    self.notify(tr("Copied"));
                    self.selecting = false;
                }
                let all_starred = picked.iter().all(|m| m.starred);
                if btn(ui, if all_starred { tr("Unstar") } else { tr("Star") }).clicked() {
                    for m in &picked {
                        let (core, c, i) = (self.core.clone(), m.chat_jid.clone(), m.id.clone());
                        self.spawn(async move { core.star(Actor::Human, &c, &i, !all_starred).await });
                    }
                    self.selecting = false;
                }
                if picked.iter().any(|m| media_info(m).kind != MediaKind::None) && btn(ui, tr("Download")).clicked() {
                    let (core, tx, list) = (self.core.clone(), self.errors_tx.clone(), picked.clone());
                    self.core.rt.spawn(async move {
                        let Some(dir) = tokio::task::spawn_blocking(|| rfd::FileDialog::new().pick_folder()).await.ok().flatten() else { return };
                        let mut saved = 0;
                        for m in list.iter().filter(|m| media_info(m).kind != MediaKind::None) {
                            if let Ok(src) = core.download(&m.chat_jid, &m.id).await {
                                let name = src.file_name().map(|n| n.to_owned()).unwrap_or_default();
                                if std::fs::copy(&src, dir.join(name)).is_ok() {
                                    saved += 1;
                                }
                            }
                        }
                        let _ = tx.send(format!("\u{1}{} {saved}", tr("Saved")));
                    });
                    self.selecting = false;
                }
            });
        });
    }

    /// One message. Returns its response (for scrolling) and any action picked.
    fn bubble(&mut self, ui: &mut egui::Ui, m: &Message, show_sender: bool, max_w: f32, is_group: bool, tail: bool) -> (egui::Response, Option<MsgAction>) {
        let mine_right = m.from_me != he();
        let info = if m.kind == "text" || m.deleted { MediaInfo::default() } else { media_info(m) };
        let pinned = self.chats.iter().any(|c| c.jid == m.chat_jid && c.pinned_msg == m.id);
        let can_pin = !is_group || self.groups.get(&m.chat_jid).is_some_and(|g| g.i_am_admin || !g.locked);
        let spec = if m.deleted || m.kind == "text" { Special::None } else { special(m) };
        let has_card = !matches!(spec, Special::None);
        let flash = self.flash.as_ref().is_some_and(|(id, t)| id == &m.id && t.elapsed() < Duration::from_millis(1500));
        if flash {
            ui.ctx().request_repaint();
        }
        let big = !m.deleted && info.kind == MediaKind::None && !has_card && self.core.cfg().big_emoji && rich::emoji_only(&m.text);
        let link = if m.deleted || has_card || info.kind != MediaKind::None { None } else { self.link_card(ui.ctx(), m) };
        let visual = matches!(info.kind, MediaKind::Image | MediaKind::Video | MediaKind::Gif | MediaKind::Sticker);
        let mut act = None;
        let mut name_click: Option<egui::Response> = None;
        TWICE.set(false);
        let outer = ui.with_layout(Layout::top_down(if mine_right { Align::Max } else { Align::Min }), |ui| {
            let sticker = info.kind == MediaKind::Sticker;
            let fill = if sticker || big { Color32::TRANSPARENT } else if m.from_me { MINE() } else { INCOMING() };
            let fill = if flash { ACCENT().gamma_multiply(0.35) } else { fill };
            let meta = if m.from_me { MINE_MUTED() } else { MUTED() };
            let margin = if visual { Margin::same(4) } else { Margin { left: 12, right: 12, top: 7, bottom: 6 } };
            // The bubble's own click area (right-click menu, double-click to reply) is
            // registered before its contents, so photos, links and buttons inside win the click.
            // WhatsApp-style tail on the first bubble of a run: that top corner is square
            // and a small triangle is painted beside it after the bubble is laid out.
            let tail = tail && fill != Color32::TRANSPARENT;
            let mut corners = egui::CornerRadius::same(10);
            if tail {
                if mine_right {
                    corners.ne = 0;
                } else {
                    corners.nw = 0;
                }
            }
            ui.scope_builder(egui::UiBuilder::new().sense(Sense::click()), |ui| Frame::new()
                .fill(fill)
                .corner_radius(corners)
                .inner_margin(margin)
                .outer_margin(Margin::symmetric(0, 1))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    let p = ui.painter().clone();
                    let media_w = if sticker { 150.0 } else if visual { max_w.min(330.0) } else { 0.0 };
                    let text_w = if visual { media_w - 16.0 } else { max_w };
                    let body_text = if m.deleted {
                        tr("This message was deleted").to_string()
                    } else if has_card {
                        String::new()
                    } else if info.kind != MediaKind::None {
                        self.with_mention_names(&info.caption)
                    } else {
                        self.with_mention_names(&m.text)
                    };
                    // A very long message starts folded, like WhatsApp's.
                    let cut = (!m.deleted && !self.small.expanded.contains(&format!("{}|{}", m.chat_jid, m.id))).then(|| smallui::long_cut(&body_text)).flatten();
                    let body_text = match cut {
                        Some(i) => format!("{}…", &body_text[..i]),
                        None => body_text,
                    };
                    let body_color = if m.deleted { meta } else { TEXT() };
                    let rich = (!body_text.is_empty()).then(|| {
                        if m.deleted {
                            rich::Rich::plain(rtl_galley(&p, &body_text, FontId::proportional(15.0), body_color, text_w, false))
                        } else {
                            rich::rich_galley(&p, &body_text, if big { 40.0 } else { 15.0 }, body_color, Color32::from_rgb(0x53, 0xBD, 0xEB), text_w)
                        }
                    });
                    let galley = rich.as_ref().map(|r| r.galley.clone());
                    let sender = show_sender.then(|| {
                        let who = self.core.person(&m.sender);
                        let title = match self.labels.get(&m.sender) {
                            Some(tag) => format!("{}  ·  {tag}", who.title()),
                            None => who.title(),
                        };
                        (title, who.number())
                    });
                    let sender_w = sender.as_ref().map_or(0.0, |s| {
                        let (t, n) = who_galleys(&p, s, 12.5, color_for(&m.sender), max_w);
                        t.size().x + n.map_or(0.0, |n| n.size().x + 9.0)
                    });
                    let mut foot = String::new();
                    if m.edited && !m.deleted {
                        foot.push_str(tr("Edited"));
                        foot.push_str("  ");
                    }
                    foot.push_str(&clock(m.ts));
                    let time_g = line_galley(&p, &foot, FontId::proportional(11.0), meta);
                    let quote_w = if m.quoted_id.is_empty() { 0.0 } else { 200.0f32.min(max_w) };
                    let doc_w = if info.kind == MediaKind::Audio {
                        310.0f32.min(max_w)
                    } else if info.kind == MediaKind::Document || has_card || link.is_some() {
                        280.0f32.min(max_w)
                    } else {
                        0.0
                    };
                    // Like WhatsApp's, the time goes beside the last line of the text when there's
                    // room for it there, and only otherwise below it.
                    let sp = ui.spacing().item_spacing.x;
                    let foot_w = time_g.size().x + if m.starred { 11.0 + sp } else { 0.0 } + if m.from_me && !m.deleted { 18.0 + sp } else { 0.0 };
                    let beside = galley.as_ref().filter(|_| cut.is_none() && !big).and_then(|g| {
                        let last = g.rows.last()?.rect();
                        let used = if he() { g.rect.right() - last.left() } else { last.right() - g.rect.left() };
                        let need = used + 12.0 + foot_w;
                        (need <= if visual { media_w - 12.0 } else { max_w }).then_some(need)
                    });
                    let w = galley
                        .as_ref()
                        .map_or(0.0, |g| g.size().x)
                        .max(beside.filter(|_| !visual).unwrap_or(0.0))
                        .max(sender_w)
                        .max(time_g.size().x + if m.starred { 26.0 } else { 10.0 } + if m.from_me { 22.0 } else { 0.0 })
                        .max(quote_w)
                        .max(media_w)
                        .max(doc_w)
                        .min(max_w.max(media_w));
                    ui.set_width(w);
                    ui.with_layout(col_layout(), |ui| {
                        let pad = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui)| {
                            if visual {
                                Frame::new().inner_margin(Margin::symmetric(6, 0)).show(ui, |ui| add(ui));
                            } else {
                                add(ui);
                            }
                        };
                        if let Some(s) = &sender {
                            pad(ui, &mut |ui| {
                                let room = ui.available_width();
                                name_click = Some(who_label(ui, s, 12.5, color_for(&m.sender), room, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand));
                            });
                        }
                        if m.forwarded && !m.deleted {
                            pad(ui, &mut |ui| {
                                label(ui, &format!("↪ {}", tr("Forwarded")), 12.0, meta);
                            });
                        }
                        if !m.quoted_id.is_empty() && !m.deleted {
                            if quote_block(ui, m, &self.preview_text(&m.quoted_text), w, is_group).clicked() {
                                act = Some(MsgAction::Jump(m.quoted_id.clone()));
                            }
                        }
                        if has_card {
                            if let Some(a) = self.card(ui, m, &spec, doc_w, meta) {
                                act = Some(a);
                            }
                        } else if info.kind != MediaKind::None {
                            if let Some(a) = self.media_block(ui, m, &info, media_w.max(doc_w)) {
                                act = Some(a);
                            }
                        }
                        if let Some(t) = self.translation_of(m).cloned() {
                            pad(ui, &mut |ui| {
                                ui.add(egui::Label::new(rtl_galley(ui.painter(), &format!("🌐 {t}"), FontId::proportional(13.5), meta, text_w, false)));
                            });
                        }
                        if let Some(card) = &link {
                            if link_card_ui(ui, card, doc_w.max(w)).clicked() {
                                act = Some(MsgAction::OpenUrl(card.url.clone()));
                            }
                        }
                        let mut text_end = 0.0;
                        if let Some(r) = &rich {
                            pad(ui, &mut |ui| {
                                let sense = if r.links.is_empty() { Sense::hover() } else { Sense::click() };
                                let resp = ui.add(egui::Label::new(r.galley.clone()).sense(sense));
                                text_end = resp.rect.bottom();
                                let on_link = resp.interact_pointer_pos().is_some_and(|pos| r.link_at(pos - resp.rect.min).is_some());
                                if resp.double_clicked() && !on_link {
                                    TWICE.set(true);
                                }
                                if !r.links.is_empty() {
                                    if let Some(pos) = resp.hover_pos() {
                                        if r.link_at(pos - resp.rect.min).is_some() {
                                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                        }
                                    }
                                    if resp.clicked() {
                                        if let Some(url) = resp.interact_pointer_pos().and_then(|pos| r.link_at(pos - resp.rect.min)) {
                                            act = Some(MsgAction::OpenUrl(url.to_string()));
                                        }
                                    }
                                }
                            });
                        }
                        if cut.is_some() {
                            pad(ui, &mut |ui| {
                                let g = gal(ui, tr("Read more"), 14.0, Color32::from_rgb(0x53, 0xBD, 0xEB));
                                if ui.add(egui::Label::new(g).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                    act = Some(MsgAction::Expand);
                                }
                            });
                        }
                        let mut foot = |ui: &mut egui::Ui| {
                                if m.from_me && !m.deleted {
                                    let (r, _) = ui.allocate_exact_size(Vec2::new(18.0, 11.0), Sense::hover());
                                    paint_ticks(ui.painter(), r, m.status, meta, he());
                                }
                                ui.add(egui::Label::new(time_g.clone()).selectable(false)).tip(full_time(m.ts));
                                if m.starred {
                                    let (r, _) = ui.allocate_exact_size(Vec2::splat(11.0), Sense::hover());
                                    paint_icon(ui.painter(), Icon::Star, r, meta);
                                }
                        };
                        pad(ui, &mut |ui| {
                            let row = ui.available_rect_before_wrap();
                            if beside.is_some() {
                                let line = Rect::from_x_y_ranges(row.x_range(), text_end - 13.0..=text_end + 3.0);
                                foot(&mut ui.new_child(egui::UiBuilder::new().max_rect(line).layout(far_layout())));
                            } else {
                                ui.allocate_ui_with_layout(Vec2::new(row.width(), 15.0), far_layout(), &mut foot);
                            }
                        });
                    });
                }))
                .response
        });
        let frame_resp = outer.inner;
        let frame_rect = frame_resp.rect;
        // Their picture beside the first message of a run, in groups. It and the name open a menu.
        if show_sender {
            let c = Pos2::new(if he() { frame_rect.right() + 26.0 } else { frame_rect.left() - 26.0 }, frame_rect.top() + 15.0);
            let who = self.core.person(&m.sender);
            self.avatar_at(ui, c, 14.0, &who.name, &m.sender);
            let face = ui.interact(Rect::from_center_size(c, Vec2::splat(28.0)), uid(("face", &m.id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            for r in [Some(face), name_click.take()].into_iter().flatten() {
                menu_of(&r).show(|ui| {
                    if let Some(a) = self.person_menu(ui, &m.sender, &m.chat_jid) {
                        act = Some(a);
                    }
                });
            }
        }
        let sticker_or_big = info.kind == MediaKind::Sticker || big;
        if tail && !sticker_or_big {
            let fill = if flash { ACCENT().gamma_multiply(0.35) } else if m.from_me { MINE() } else { INCOMING() };
            let r = frame_rect.shrink2(Vec2::new(0.0, 1.0));
            let pts = if mine_right {
                vec![Pos2::new(r.right() - 1.0, r.top()), Pos2::new(r.right() + 8.0, r.top()), Pos2::new(r.right() - 1.0, r.top() + 10.0)]
            } else {
                vec![Pos2::new(r.left() + 1.0, r.top()), Pos2::new(r.left() - 8.0, r.top()), Pos2::new(r.left() + 1.0, r.top() + 10.0)]
            };
            ui.painter().add(egui::Shape::convex_polygon(pts, fill, Stroke::NONE));
        }

        // Reactions sit just under the bubble: up to three emoji and the total,
        // like WhatsApp. Click for who reacted with what.
        if chanui::is_channel(&m.chat_jid) {
            if let Some(a) = self.channel_reactions(ui, m, mine_right) {
                act = Some(a);
            }
        } else if !m.reactions.is_empty() {
            ui.with_layout(Layout::top_down(if mine_right { Align::Max } else { Align::Min }), |ui| {
                let mut counts: Vec<(String, usize)> = Vec::new();
                for e in m.reactions.split(' ').filter(|e| !e.is_empty()) {
                    match counts.iter_mut().find(|(x, _)| x == e) {
                        Some(c) => c.1 += 1,
                        None => counts.push((e.to_string(), 1)),
                    }
                }
                counts.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
                let total: usize = counts.iter().map(|(_, n)| n).sum();
                let top: String = counts.iter().take(3).map(|(e, _)| e.as_str()).collect();
                let text = if total > 1 { format!("{top} {total}") } else { top };
                let pill = Frame::new()
                    .fill(SURFACE())
                    .stroke(Stroke::new(1.0, LINE()))
                    .corner_radius(12)
                    .inner_margin(Margin::symmetric(8, 2))
                    .show(ui, |ui| {
                        ui.label(RichText::new(text).size(13.0));
                    })
                    .response
                    .interact(Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                menu_of(&pill).show(|ui| {
                    ui.set_min_width(220.0);
                    label(ui, &format!("{}  ·  {total}", tr("Reactions")), 13.5, MUTED());
                    ui.separator();
                    let who = self.core.store.reactions_for(&m.chat_jid, &m.id).unwrap_or_default();
                    for (sender, e) in who {
                        let mine = self.core.wa.me().is_some_and(|me| self.core.canon(&sender) == me) || sender.is_empty();
                        let name = if mine { tr("You").to_string() } else { self.core.person(&sender).line() };
                        hrow(ui, |ui| {
                            label(ui, &name, 14.0, TEXT());
                            farrow(ui, |ui| {
                                ui.label(RichText::new(&e).size(16.0));
                            });
                        });
                        if mine {
                            if btn(ui, tr("Click to remove")).clicked() {
                                act = Some(MsgAction::React(""));
                            }
                        }
                    }
                });
            });
        }

        if !m.deleted {
            rmenu_inside(&frame_resp, |ui| {
                if let Some(a) = msg_menu_items(ui, m, &info, is_group, pinned, can_pin, self.msg_rights(m)) {
                    act = Some(a);
                }
            });
            // Hover chevron opens the same menu, like WhatsApp Web.
            let cid = uid(("chev", &m.chat_jid, &m.id));
            let r = Rect::from_center_size(
                Pos2::new(if he() { frame_rect.left() + 16.0 } else { frame_rect.right() - 16.0 }, frame_rect.top() + 14.0),
                Vec2::splat(22.0),
            );
            let chev = ui.interact(r, cid, Sense::click());
            let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&chev));
            if frame_resp.contains_pointer() || chev.hovered() || open {
                let p = ui.painter();
                p.circle_filled(r.center(), 10.0, if m.from_me { MINE() } else { RAISED() });
                paint_icon(p, Icon::Chevron, r.shrink(6.0), MUTED());
            }
            menu_of(&chev).show(|ui| {
                if let Some(a) = msg_menu_items(ui, m, &info, is_group, pinned, can_pin, self.msg_rights(m)) {
                    act = Some(a);
                }
            });
        }
        // On hover, a smiley beside the bubble to react (and an arrow to forward
        // photos, videos and channel updates), like WhatsApp Web.
        if !m.deleted && !self.selecting && m.kind != "system" {
            let channel = chanui::is_channel(&m.chat_jid);
            let out = if mine_right { -1.0 } else { 1.0 };
            let edge = if mine_right { frame_rect.left() } else { frame_rect.right() };
            let rr = Rect::from_center_size(Pos2::new(edge + out * 24.0, frame_rect.center().y), Vec2::splat(28.0));
            let fr = rr.translate(Vec2::new(out * 32.0, 0.0));
            let with_fwd = visual || channel;
            let zone = if with_fwd { frame_rect.union(rr).union(fr) } else { frame_rect.union(rr) };
            let rb = ui.interact(rr, uid(("react_btn", &m.chat_jid, &m.id)), Sense::click());
            let ropen = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&rb));
            let fb = with_fwd.then(|| ui.interact(fr, uid(("fwd_btn", &m.chat_jid, &m.id)), Sense::click()));
            if ui.rect_contains_pointer(zone.expand(2.0)) || ropen {
                let p = ui.painter();
                p.circle_filled(rr.center(), 14.0, if rb.hovered() { RAISED() } else { SURFACE().gamma_multiply(0.9) });
                paint_icon(p, Icon::Smile, rr.shrink(7.0), MUTED());
                if let Some(fb) = &fb {
                    p.circle_filled(fr.center(), 14.0, if fb.hovered() { RAISED() } else { SURFACE().gamma_multiply(0.9) });
                    paint_icon(p, Icon::Forward, fr.shrink(7.0), MUTED());
                }
            }
            let rb = rb.tip(tr("React"));
            menu_of(&rb).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                if let Some(e) = self.reaction_picker(ui) {
                    act = Some(MsgAction::React(e));
                }
            });
            if fb.is_some_and(|f| f.tip(tr("Forward")).clicked()) {
                act = Some(MsgAction::Forward);
            }
        }
        // Double-click to answer. Text in a bubble can be selected and so takes the clicks itself:
        // it says when it got two.
        let twice = TWICE.take() || frame_resp.double_clicked();
        if twice && act.is_none() && self.can_answer(m) {
            act = Some(MsgAction::Reply);
            // the second click also picked a word
            ui.ctx().with_plugin::<egui::text_selection::LabelSelectionState, _>(|s| s.clear_selection());
        }
        (frame_resp, act)
    }

    /// A chat-list preview as WhatsApp shows it: @numbers as names, and no
    /// *bold* or _italic_ markers.
    pub(super) fn preview_text(&self, text: &str) -> String {
        if crate::notice::is_line(text) {
            return people::notice_text(&self.core, text);
        }
        let t = self.with_mention_names(text);
        if t.contains(['*', '_', '~', '`']) { rich::parse(&t).0.into_iter().collect() } else { t }
    }

    fn with_mention_names(&self, text: &str) -> String {
        mention_names(&self.core, text)
    }

    /// Poll / location / contact / event / view-once inside a bubble.
    fn card(&mut self, ui: &mut egui::Ui, m: &Message, spec: &Special, w: f32, meta: Color32) -> Option<MsgAction> {
        let mut act = None;
        ui.set_width(w);
        match spec {
            Special::Poll { question, options, multi } => {
                para(ui, question, 15.5, TEXT());
                label(ui, if *multi { tr("Select one or more") } else { tr("Select one") }, 12.0, meta);
                ui.add_space(4.0);
                let votes = self.core.store.votes(&m.chat_jid, &m.id).unwrap_or_default();
                let me = self.core.wa.me().unwrap_or_default();
                let mine: Vec<String> = votes.iter().find(|(v, _)| v.split('@').next() == me.split('@').next() || v == "me").map(|(_, o)| o.clone()).unwrap_or_default();
                let total = votes.iter().filter(|(_, o)| !o.is_empty()).count().max(1);
                for o in options {
                    let n = votes.iter().filter(|(_, v)| v.contains(o)).count();
                    let on = mine.contains(o);
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 40.0), Sense::click());
                    let mx = |x: f32| if he() { r.left() + r.right() - x } else { x };
                    let p = ui.painter();
                    let c = Pos2::new(mx(r.left() + 10.0), r.top() + 13.0);
                    if on {
                        p.circle_filled(c, 8.0, ACCENT());
                        paint_icon(p, Icon::Check, Rect::from_center_size(c, Vec2::splat(10.0)), ON_ACCENT());
                    } else {
                        p.circle_stroke(c, 8.0, Stroke::new(1.5, meta));
                    }
                    let g = truncated(p, o, FontId::proportional(14.0), TEXT(), w - 70.0);
                    let x = if he() { mx(r.left() + 26.0) - g.size().x } else { r.left() + 26.0 };
                    p.galley(Pos2::new(x, r.top() + 4.0), g, TEXT());
                    let ng = line_galley(p, &n.to_string(), FontId::proportional(12.5), meta);
                    let x = if he() { r.left() } else { r.right() - ng.size().x };
                    p.galley(Pos2::new(x, r.top() + 4.0), ng, meta);
                    let bar = Rect::from_min_size(Pos2::new(r.left() + 26.0, r.bottom() - 9.0), Vec2::new(w - 26.0, 5.0));
                    p.rect_filled(bar, 3, LINE());
                    let frac = n as f32 / total as f32;
                    let fill = if he() { Rect::from_min_max(Pos2::new(bar.right() - bar.width() * frac, bar.top()), bar.max) } else { Rect::from_min_size(bar.min, Vec2::new(bar.width() * frac, 5.0)) };
                    p.rect_filled(fill, 3, ACCENT());
                    if resp.clicked() {
                        let mut pick: Vec<String> = if *multi { mine.clone() } else { Vec::new() };
                        if on {
                            pick.retain(|x| x != o);
                        } else {
                            pick.push(o.clone());
                        }
                        act = Some(MsgAction::Vote(pick));
                    }
                }
                let voters = votes.iter().filter(|(_, o)| !o.is_empty()).count();
                label(ui, &format!("{voters} {}", tr("votes")), 12.0, meta);
            }
            Special::Location { lat, lon, name } => {
                let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 110.0), Sense::click());
                let p = ui.painter();
                p.rect_filled(r, 8, LINE());
                for i in 1..6 {
                    let x = r.left() + r.width() * i as f32 / 6.0;
                    p.line_segment([Pos2::new(x, r.top()), Pos2::new(x, r.bottom())], Stroke::new(1.0, RAISED()));
                    let y = r.top() + r.height() * i as f32 / 6.0;
                    p.line_segment([Pos2::new(r.left(), y), Pos2::new(r.right(), y)], Stroke::new(1.0, RAISED()));
                }
                p.circle_filled(r.center() - Vec2::new(0.0, 8.0), 9.0, DANGER);
                p.circle_filled(r.center() - Vec2::new(0.0, 8.0), 3.5, Color32::WHITE);
                if !name.is_empty() {
                    para(ui, name, 14.0, TEXT());
                }
                label(ui, &format!("{lat:.5}, {lon:.5}"), 12.0, meta);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    act = Some(MsgAction::OpenUrl(format!("https://www.google.com/maps?q={lat},{lon}")));
                }
            }
            Special::Contact { name, jid } => {
                hrow(ui, |ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                    paint_avatar(ui.painter(), r.center(), 20.0, name, jid.as_deref().unwrap_or(name), None);
                    label(ui, name, 15.0, TEXT());
                });
                if let Some(j) = jid {
                    ui.separator();
                    ui.vertical_centered(|ui| {
                        if btn(ui, tr("Message")).clicked() {
                            act = Some(MsgAction::OpenChat(j.clone()));
                        }
                    });
                }
            }
            Special::Event { name, description, start, end, canceled, place, maps, link } => {
                hrow(ui, |ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                    let tone = if *canceled { MUTED() } else { ACCENT() };
                    ui.painter().rect_filled(r, 8, tone.gamma_multiply(0.25));
                    if let Some(d) = Local.timestamp_opt(*start, 0).single() {
                        ui.painter().text(r.center(), Align2::CENTER_CENTER, d.day().to_string(), FontId::proportional(16.0), tone);
                    }
                    ui.with_layout(col_layout(), |ui| {
                        para(ui, name, 15.0, if *canceled { MUTED() } else { TEXT() });
                        // "Sat 21/12/2026 18:00 – 20:00", or the full end date when it ends another day
                        let mut when = full_time(*start);
                        if *end > *start {
                            let same_day = Local.timestamp_opt(*start, 0).single().map(|d| d.date_naive()) == Local.timestamp_opt(*end, 0).single().map(|d| d.date_naive());
                            when.push_str(" – ");
                            when.push_str(&if same_day { clock(*end) } else { full_time(*end) });
                        }
                        label(ui, &when, 12.5, meta);
                    });
                });
                if *canceled {
                    label(ui, tr("This event was canceled"), 13.0, DANGER);
                }
                if !place.is_empty() {
                    let r = ui.add(egui::Label::new(RichText::new(format!("📍 {place}")).size(13.5).color(if maps.is_empty() { TEXT() } else { ACCENT() })).sense(Sense::click()));
                    if !maps.is_empty() && r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        act = Some(MsgAction::OpenUrl(maps.clone()));
                    }
                }
                if !link.is_empty() && list_link(ui, &format!("📞  {}", tr("Join call"))).clicked() {
                    act = Some(MsgAction::OpenUrl(link.clone()));
                }
                if !description.is_empty() {
                    para(ui, description, 13.5, TEXT());
                }
                if !*canceled {
                    self.event_rsvp(ui, m);
                }
            }
            Special::ViewOnce => {
                label(ui, &format!("① {}", tr("View once message. Open it on your phone.")), 14.0, meta);
            }
            Special::Choices(c) => act = self.choices_ui(ui, c, w, meta),
            Special::None => {}
        }
        act
    }

    /// Several photos sent together, drawn like WhatsApp: one bubble with a 2×2
    /// grid, "+N" on the last tile. Returns the bubble and (index in `run`, action).
    fn album(&mut self, ui: &mut egui::Ui, run: &[Message], show_sender: bool, max_w: f32) -> (egui::Response, Option<(usize, MsgAction)>) {
        let first = &run[0];
        let last = &run[run.len() - 1];
        let mine_right = first.from_me != he();
        let mut act = None;
        let (mut select_all, mut forward_all) = (false, false);
        let outer = ui.with_layout(Layout::top_down(if mine_right { Align::Max } else { Align::Min }), |ui| {
            let fill = if first.from_me { MINE() } else { INCOMING() };
            Frame::new().fill(fill).corner_radius(10).inner_margin(Margin::same(4)).show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::splat(3.0);
                if show_sender {
                    let who = self.core.person(&first.sender);
                    Frame::new().inner_margin(Margin { left: 6, right: 6, top: 2, bottom: 2 }).show(ui, |ui| {
                        ui.set_width(max_w.min(330.0) - 12.0);
                        who_label(ui, &(who.title(), who.number()), 12.5, color_for(&first.sender), max_w.min(330.0) - 12.0, Sense::hover())
                    });
                }
                let tile = ((max_w.min(330.0) - 3.0) / 2.0).floor();
                let ctx = ui.ctx().clone();
                let auto = self.core.cfg().auto_download;
                for row in 0..2 {
                    ui.horizontal(|ui| {
                        for col in 0..2 {
                            let k = row * 2 + col;
                            let m = &run[k];
                            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(tile), Sense::click());
                            let mut tex = None;
                            if auto || !m.media_path.is_empty() {
                                if let Some(Tex::Ready(t)) = self.media.full(&ctx, &self.core, m) {
                                    tex = Some(t.clone());
                                }
                            }
                            if tex.is_none() {
                                if let Some(Tex::Ready(t)) = self.media.thumb(&ctx, m, media_info(m).thumb) {
                                    tex = Some(t.clone());
                                }
                            }
                            let p = ui.painter();
                            match &tex {
                                // fill the square tile, cropping the longer side
                                Some(t) => {
                                    let sz = t.resolution_vec2();
                                    let (u, v) = if sz.x > sz.y { ((sz.x - sz.y) / (2.0 * sz.x), 0.0) } else { (0.0, (sz.y - sz.x) / (2.0 * sz.y.max(1.0))) };
                                    let uv = Rect::from_min_max(Pos2::new(u, v), Pos2::new(1.0 - u, 1.0 - v));
                                    p.add(egui::Shape::Rect(egui::epaint::RectShape::filled(rect, CornerRadius::same(7), Color32::WHITE).with_texture(t.id(), uv)));
                                }
                                None => {
                                    p.rect_filled(rect, 7, BG());
                                    paint_icon(p, Icon::Photo, Rect::from_center_size(rect.center(), Vec2::splat(26.0)), MUTED());
                                }
                            }
                            if k == 3 && run.len() > 4 {
                                p.rect_filled(rect, 7, Color32::from_black_alpha(140));
                                p.text(rect.center(), Align2::CENTER_CENTER, format!("+{}", run.len() - 3), FontId::proportional(30.0), Color32::WHITE);
                            }
                            if k == 3 {
                                let t = clock(last.ts);
                                p.text(rect.right_bottom() + Vec2::new(-8.0, -6.0), Align2::RIGHT_BOTTOM, t, FontId::proportional(11.0), Color32::WHITE);
                            }
                            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                            if resp.clicked() {
                                act = Some((k, MsgAction::View));
                            }
                            let is_group = m.chat_jid.ends_with("@g.us");
                            let pinned = self.chats.iter().any(|c| c.jid == m.chat_jid && c.pinned_msg == m.id);
                            let can_pin = !is_group || self.groups.get(&m.chat_jid).is_some_and(|g| g.i_am_admin || !g.locked);
                            rmenu(&resp, |ui| {
                                if let Some(a) = msg_menu_items(ui, m, &media_info(m), is_group, pinned, can_pin, self.msg_rights(m)) {
                                    act = Some((k, a));
                                }
                            });
                        }
                    });
                }
            })
            .response
        });
        // The same arrow every message has: here for all the photos at once.
        let f = outer.inner.rect;
        let at = Pos2::new(if he() { f.left() + 20.0 } else { f.right() - 20.0 }, f.top() + 20.0);
        if row_hot(ui, outer.inner.id, f) {
            ui.painter().circle_filled(at, 13.0, SURFACE());
        }
        row_menu(ui, &outer.inner, at, |ui| {
            ui.set_min_width(200.0);
            if btn(ui, &format!("{} ({})", tr("Forward"), run.len())).clicked() {
                forward_all = true;
            }
            if btn(ui, &format!("{} ({})", tr("Select"), run.len())).clicked() {
                select_all = true;
            }
        });
        if forward_all {
            self.forward = Some(Forward { msgs: run.to_vec(), query: String::new(), results: Vec::new(), picked: Vec::new(), dirty: true });
        }
        if select_all {
            self.selecting = true;
            for m in run {
                if !self.picked_msgs.iter().any(|p| p.id == m.id) {
                    self.picked_msgs.push(m.clone());
                }
            }
        }
        (outer.inner, act)
    }

    fn media_block(&mut self, ui: &mut egui::Ui, m: &Message, info: &MediaInfo, w: f32) -> Option<MsgAction> {
        if info.kind == MediaKind::Audio {
            return self.audio_block(ui, m, info, w);
        }
        let mut act = None;
        match info.kind {
            MediaKind::Image | MediaKind::Sticker | MediaKind::Video | MediaKind::Gif => {
                let (iw, ih) = if info.width > 0 && info.height > 0 { (info.width as f32, info.height as f32) } else { (4.0, 3.0) };
                let mut tw = w;
                let mut th = tw * ih / iw;
                if th > 420.0 {
                    th = 420.0;
                    tw = (th * iw / ih).max(120.0);
                }
                th = th.max(90.0);
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(tw, th), Sense::click());
                if ui.is_rect_visible(rect) {
                    let ctx = ui.ctx().clone();
                    let still = matches!(info.kind, MediaKind::Image | MediaKind::Sticker);
                    let auto = self.core.cfg().auto_download;
                    let mut tex = None;
                    if still && (auto || !m.media_path.is_empty()) {
                        if let Some(Tex::Ready(t)) = self.media.full(&ctx, &self.core, m) {
                            tex = Some(t.clone());
                        }
                    }
                    if tex.is_none() {
                        if let Some(Tex::Ready(t)) = self.media.thumb(&ctx, m, info.thumb.clone()) {
                            tex = Some(t.clone());
                        }
                    }
                    if info.kind == MediaKind::Sticker {
                        let play = resp.hovered() || self.sticker_playing(m);
                        if let Some(t) = self.media.sticker_frame(&ctx, m, play) {
                            tex = Some(t);
                        }
                    }
                    // A GIF that was clicked loops right here, silently.
                    let gif = if info.kind == MediaKind::Gif { self.inline_gif_frame(&ctx, m) } else { None };
                    let p = ui.painter();
                    match tex {
                        Some(t) => {
                            egui::Image::from_texture(&t).corner_radius(9).paint_at(ui, rect);
                        }
                        None => {
                            p.rect_filled(rect, 9, BG());
                            paint_icon(p, Icon::Photo, Rect::from_center_size(rect.center(), Vec2::splat(30.0)), MUTED());
                        }
                    }
                    if let Some(Tex::Failed(e)) = self.media.get(&format!("full|{}|{}", m.chat_jid, m.id)) {
                        let small = Rect::from_center_size(rect.center_bottom() - Vec2::new(0.0, 16.0), Vec2::new(rect.width() - 16.0, 22.0));
                        p.rect_filled(small, 6, Color32::from_black_alpha(170));
                        let msg = if e.contains("arrived before") { tr("Open on your phone") } else { tr("Couldn't load — click to retry") };
                        bidi_text(p, small.center(), Align2::CENTER_CENTER, msg, FontId::proportional(11.5), TEXT());
                    }
                    if let Some(Some((t, rot))) = &gif {
                        avui::paint_rotated(p, t.id(), rect, *rot, Color32::WHITE);
                    } else if matches!(info.kind, MediaKind::Video | MediaKind::Gif) {
                        p.circle_filled(rect.center(), 24.0, Color32::from_black_alpha(150));
                        paint_icon(p, Icon::Play, Rect::from_center_size(rect.center() + Vec2::new(2.0, 0.0), Vec2::splat(20.0)), Color32::WHITE);
                        let label = if info.kind == MediaKind::Gif { "GIF".to_string() } else { format!("{}:{:02}", info.seconds / 60, info.seconds % 60) };
                        p.text(rect.left_bottom() + Vec2::new(10.0, -10.0), Align2::LEFT_BOTTOM, label, FontId::proportional(12.0), Color32::WHITE);
                    }
                }
                if resp.clicked() {
                    let failed = matches!(self.media.get(&format!("full|{}|{}", m.chat_jid, m.id)), Some(Tex::Failed(_)));
                    if failed {
                        self.media.forget(m);
                    } else {
                        if info.kind == MediaKind::Gif {
                            self.toggle_inline_gif(m);
                        } else if info.sound {
                            self.toggle_sticker_sound(m);
                        } else {
                            act = Some(if matches!(info.kind, MediaKind::Image | MediaKind::Sticker | MediaKind::Video) { MsgAction::View } else { MsgAction::Open });
                        }
                    }
                }
                resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                if info.sound {
                    self.sticker_speaker(ui, m, rect);
                }
            }
            MediaKind::Audio | MediaKind::Document => {
                let (icon, title, sub) = if info.kind == MediaKind::Audio {
                    let t = if info.voice { tr("Voice message") } else { tr("Audio") };
                    (Icon::Play, t.to_string(), format!("{}:{:02}", info.seconds / 60, info.seconds % 60))
                } else {
                    let ext = info.file_name.rsplit_once('.').map(|(_, e)| e.to_uppercase()).unwrap_or_default();
                    let pages = match info.pages {
                        0 => String::new(),
                        1 => tr("1 page").to_string(),
                        n => format!("{n} {}", tr("pages")),
                    };
                    (Icon::Doc, info.file_name.clone(), [pages, ext, human_size(info.size)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "))
                };
                // WhatsApp shows the first page of a PDF above the file row.
                if info.kind == MediaKind::Document && info.thumb.as_ref().is_some_and(|t| !t.is_empty()) {
                    let tex = match self.media.thumb(ui.ctx(), m, info.thumb.clone()) {
                        Some(Tex::Ready(t)) => Some(t.clone()),
                        _ => None,
                    };
                    if let Some(t) = tex {
                        let ts = t.resolution_vec2();
                        let pw = w;
                        let ph = (pw * 0.55).min(pw * ts.y / ts.x);
                        let (r, resp) = ui.allocate_exact_size(Vec2::new(pw, ph), Sense::click());
                        let v = ((ph / pw) * (ts.x / ts.y)).min(1.0);
                        ui.painter().image(t.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, v)), Color32::WHITE);
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            act = Some(MsgAction::Open);
                        }
                    }
                }
                let resp = Frame::new()
                    .fill(Color32::from_black_alpha(40))
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(w - 20.0);
                        hrow(ui, |ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                            ui.painter().circle_filled(r.center(), 18.0, ACCENT());
                            paint_icon(ui.painter(), icon, r.shrink(11.0), ON_ACCENT());
                            ui.with_layout(col_layout(), |ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                let tw = (ui.available_width() - 8.0).max(40.0);
                                let g = truncated(ui.painter(), &title, FontId::proportional(14.0), TEXT(), tw);
                                ui.add(egui::Label::new(g));
                                label(ui, &sub, 12.0, MUTED());
                            });
                        });
                    })
                    .response
                    .interact(Sense::click());
                if resp.clicked() {
                    act = Some(MsgAction::Open);
                }
                resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            }
            MediaKind::None => {}
        }
        act
    }

    fn settings_page(&mut self, ui: &mut egui::Ui) {
        side_panel("settings_list")
            .resizable(true)
            .default_size(360.0)
            .size_range(280.0..=520.0)
            .frame(Frame::new().fill(SURFACE()))
            .show(ui, |ui| self.settings_nav(ui));
        egui::CentralPanel::no_frame().frame(Frame::new().fill(BG())).show(ui, |ui| {
            let mut sa = ScrollArea::vertical().auto_shrink([false, false]).id_salt(("settings", self.set_sec));
            if let Some(y) = self.more.dev_scroll.take() {
                sa = sa.vertical_scroll_offset(y);
            }
            sa.show(ui, |ui| {
                Frame::new().inner_margin(Margin::symmetric(40, 32)).show(ui, |ui| page(ui, 720.0, |ui| {
                    ui.with_layout(col_layout(), |ui| {
                        let cfg = self.core.cfg();
                        let connected = matches!(self.conn, ConnState::Connected { .. });
                        label(ui, tr(SETTINGS_SECTIONS[self.set_sec as usize].1), 24.0, TEXT());
                        ui.add_space(20.0);
                        let sec = self.set_sec;
                        match sec {
                            0 | 2 if !connected => {
                                label(ui, tr("Not connected"), 14.0, MUTED());
                            }
                            0 => self.profile_section(ui, 0),
                            1 => {
                                card(ui, |ui| {
                                    ui.with_layout(col_layout(), |ui| {
                                        if let ConnState::Connected { me } = &self.conn {
                                            label(ui, &format!("{} {}", tr("Connected as"), text::phone_display(me.split(['@', ':']).next().unwrap_or(""))), 14.0, TEXT());
                                            ui.add_space(6.0);
                                            if danger_btn(ui, tr("Unlink this device")).clicked() {
                                                self.confirm = Some(Confirm::Logout);
                                            }
                                        } else {
                                            label(ui, tr("Not connected"), 14.0, MUTED());
                                        }
                                    });
                                });
                                ui.add_space(24.0);
                                section_title(ui, tr("Security notifications"));
                                card(ui, |ui| {
                                    ui.with_layout(col_layout(), |ui| {
                                        para(ui, tr("Messages and calls in end-to-end encrypted chats stay between you and the people you choose."), 13.0, MUTED());
                                        ui.add_space(4.0);
                                        let mut v = cfg.security_notices;
                                        if toggle_row(ui, tr("Show security notifications on this computer"), &mut v) {
                                            self.core.update_config(|c| c.security_notices = v);
                                            self.msgs_dirty = true;
                                        }
                                        para(ui, tr("Get a notice in the chat when a contact's security code changes (for example, they moved to a new phone)."), 12.5, MUTED());
                                    });
                                });
                                ui.add_space(24.0);
                                section_title(ui, tr("Contacts"));
                                card(ui, |ui| {
                                    ui.with_layout(col_layout(), |ui| {
                                        para(
                                            ui,
                                            tr("Ask WhatsApp again for saved contact names, muted, pinned and archived chats, and starred messages."),
                                            13.0,
                                            MUTED(),
                                        );
                                        ui.add_space(6.0);
                                        if btn(ui, tr("Refresh from WhatsApp")).clicked() {
                                            let (core, tx) = (self.core.clone(), self.errors_tx.clone());
                                            self.core.rt.spawn(async move {
                                                match core.wa.resync_all(&core).await {
                                                    Ok(()) => drop(tx.send(format!("\u{1}{}", tr("Refreshed")))),
                                                    Err(e) => drop(tx.send(e.to_string())),
                                                }
                                            });
                                            self.notify(tr("Refreshing…"));
                                        }
                                    });
                                });
                                ui.add_space(24.0);
                            }
                            2 => self.profile_section(ui, 1),
                            3 => {
                                section_title(ui, tr("Theme"));
                                hrow(ui, |ui| {
                                    for (v, t) in [("dark", "Dark"), ("light", "Light"), ("system", "System default")] {
                                        if chip(ui, tr(t), cfg.theme == v).clicked() {
                                            self.core.update_config(|c| c.theme = v.to_string());
                                        }
                                    }
                                });
                                ui.add_space(10.0);
                                hrow(ui, |ui| {
                                    for (v, t) in [("whatsapp", "WhatsApp colours"), ("kestrel", "Kestrel neutral")] {
                                        if chip(ui, tr(t), cfg.style == v || (v == "whatsapp" && cfg.style.is_empty())).clicked() {
                                            self.core.update_config(|c| c.style = v.to_string());
                                        }
                                    }
                                });
                                ui.add_space(10.0);
                                card(ui, |ui| {
                                    ui.with_layout(col_layout(), |ui| {
                                        let mut sharp = cfg.sharp_text;
                                        if toggle_row(ui, tr("Sharper text"), &mut sharp) {
                                            self.core.update_config(|c| c.sharp_text = sharp);
                                        }
                                        para(ui, tr("Crisp letters. Turn it off if you prefer softer ones."), 12.5, MUTED());
                                    });
                                });
                                ui.add_space(24.0);
                                section_title(ui, tr("Chats"));
                                card(ui, |ui| {
                                    ui.with_layout(col_layout(), |ui| {
                                        let mut enter = cfg.enter_sends;
                                        if toggle_row(ui, tr("Enter is send (Shift+Enter for a new line)"), &mut enter) {
                                            self.core.update_config(|c| c.enter_sends = enter);
                                        }
                                        let mut v = cfg.big_emoji;
                                        if toggle_row(ui, tr("Show emoji-only messages large"), &mut v) {
                                            self.core.update_config(|c| c.big_emoji = v);
                                        }
                                        let mut v = cfg.send_typing;
                                        if toggle_row(ui, tr("Show others when I'm typing"), &mut v) {
                                            self.core.update_config(|c| c.send_typing = v);
                                        }
                                        let mut keep = self.keep_archived;
                                        if toggle_row(ui, tr("Keep chats archived when new messages arrive"), &mut keep) {
                                            self.keep_archived = keep;
                                            let core = self.core.clone();
                                            self.spawn(async move { core.wa.set_keep_archived(keep).await });
                                        }
                                        self.chat_settings_extra(ui);
                                    });
                                });
                                ui.add_space(24.0);
                            }
                            4 => {
                                card(ui, |ui| {
                                    ui.with_layout(col_layout(), |ui| {
                                        let mut v = cfg.notifications;
                                        if toggle_row(ui, tr("Desktop notifications for new messages"), &mut v) {
                                            self.core.update_config(|c| c.notifications = v);
                                        }
                                        let mut v = cfg.notification_previews;
                                        if toggle_row(ui, tr("Show message previews"), &mut v) {
                                            self.core.update_config(|c| c.notification_previews = v);
                                        }
                                        let mut v = cfg.notify_groups;
                                        if toggle_row(ui, tr("Notifications for groups"), &mut v) {
                                            self.core.update_config(|c| c.notify_groups = v);
                                        }
                                        let mut v = cfg.notify_when_away;
                                        if toggle_row(ui, tr("Notify while I'm away from the PC"), &mut v) {
                                            self.core.update_config(|c| c.notify_when_away = v);
                                        }
                                        self.notification_settings_extra(ui);
                                    });
                                });
                                ui.add_space(24.0);
                            }
                            5 => self.call_settings(ui),
                            6 => {
                                card(ui, |ui| {
                                    ui.with_layout(col_layout(), |ui| {
                                        let mut auto = cfg.auto_download;
                                        if toggle_row(ui, tr("Download photos automatically"), &mut auto) {
                                            self.core.update_config(|c| c.auto_download = auto);
                                        }
                                        let mut v = cfg.auto_download_other;
                                        if toggle_row(ui, tr("Download videos and documents automatically"), &mut v) {
                                            self.core.update_config(|c| c.auto_download_other = v);
                                        }
                                        ui.add_space(4.0);
                                        label(ui, tr("Photo upload quality"), 14.0, TEXT());
                                        hrow(ui, |ui| {
                                            for (hd, t) in [(false, "Standard quality"), (true, "HD quality")] {
                                                if chip(ui, tr(t), cfg.hd_photos == hd).clicked() {
                                                    self.core.update_config(|c| c.hd_photos = hd);
                                                }
                                            }
                                        });
                                        para(ui, tr("HD photos are sharper but larger and slower to send. You can switch per photo on the send screen."), 12.5, MUTED());
                                        ui.add_space(6.0);
                                        let media_dir = self.core.data_dir.join("media");
                                        let size: u64 = std::fs::read_dir(&media_dir).map(|d| d.flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum()).unwrap_or(0);
                                        hrow(ui, |ui| {
                                            label(ui, &format!("{}: {}", tr("Downloaded media"), human_size(size)), 13.5, MUTED());
                                            if btn(ui, tr("Open folder")).clicked() {
                                                let _ = std::fs::create_dir_all(&media_dir);
                                                open_with_system(&media_dir);
                                            }
                                        });
                                    });
                                });
                                ui.add_space(24.0);
                            }
                            7 => self.ai_settings(ui),
                            8 => {
                                para(ui, tr("Kestrel's language and direction. It doesn't depend on your phone's settings."), 13.0, MUTED());
                                ui.add_space(8.0);
                                let mut lang = None;
                                ui.columns(2, |cols| {
                                    for (i, (code, name, body)) in
                                        [("en", "English", "Left to right"), ("he", "עברית", "מימין לשמאל")].into_iter().enumerate()
                                    {
                                        if mode_card(&mut cols[i], name, body, cfg.language == code).clicked() {
                                            lang = Some(code);
                                        }
                                    }
                                });
                                if let Some(code) = lang {
                                    self.core.update_config(|c| c.language = code.to_string());
                                    i18n::set_lang(code);
                                }
                                ui.add_space(24.0);
                            }
                            9 => {
                                card(ui, |ui| {
                                    for (k, v) in [
                                        ("Ctrl K", "Search"),
                                        ("Ctrl N", "New chat"),
                                        ("Ctrl Alt Shift N", "New group"),
                                        ("Ctrl F", "Search in chat"),
                                        ("Ctrl Alt E / G / S", "Emoji / GIFs / stickers"),
                                        ("Ctrl Alt L", "Lock Kestrel"),
                                        ("Ctrl Alt ,", "Settings"),
                                        ("Ctrl Alt P", "Profile"),
                                        ("Ctrl B / Ctrl I", "Bold / italic"),
                                        ("Double-click", "Reply to a message"),
                                        ("Ctrl ↑ / Ctrl ↓", "Choose the message to reply to"),
                                        ("↑", "Edit your last message (when the box is empty)"),
                                        ("Shift click", "Select a row of messages"),
                                        ("PageUp / PageDown", "Scroll the chat"),
                                        ("/", "Quick replies"),
                                        (":", "Emoji by name, like :heart"),
                                        ("@", "Mention someone in a group"),
                                        ("Ctrl Tab", "Next chat"),
                                        ("Ctrl Shift Tab", "Previous chat"),
                                        ("Esc", "Close chat"),
                                        ("Ctrl Alt Shift A", "Archive chat"),
                                        ("Ctrl Alt Shift P", "Pin chat"),
                                        ("Ctrl Alt Shift M", "Mute chat"),
                                        ("Ctrl Alt Shift U", "Mark as unread"),
                                        ("Ctrl Alt Backspace", "Delete chat"),
                                    ] {
                                        hrow(ui, |ui| {
                                            // keys stay as they are; "Double-click" has a translation
                                            let k = if tr(k) == k { egui::Label::new(RichText::new(k).monospace().size(12.5).color(MUTED())) } else { egui::Label::new(gal(ui, tr(k), 13.0, MUTED())) };
                                            ui.add_sized([150.0, 20.0], k);
                                            label(ui, tr(v), 13.5, TEXT());
                                        });
                                    }
                                });
                                ui.add_space(24.0);
                            }
                            _ => {
                                self.help_page(ui, &cfg);
                            }
                        }
                    });
                }));
            });
        });
    }

    /// The settings list, like WhatsApp's: your profile on top, a search box,
    /// then each section with what's inside it.
    fn settings_nav(&mut self, ui: &mut egui::Ui) {
        Frame::new().inner_margin(Margin { left: 16, right: 16, top: 18, bottom: 8 }).show(ui, |ui| {
            hrow(ui, |ui| label(ui, tr("Settings"), 22.0, TEXT()));
            ui.add_space(12.0);
            extra::search_field(ui, &mut self.set_query, tr("Search settings"));
        });
        let q = self.set_query.trim().to_lowercase();
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            // profile card
            if q.is_empty() {
                let me = self.core.wa.me().unwrap_or_default();
                let my_name = self.core.wa.my_name();
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 84.0), Sense::click());
                if self.set_sec == 0 {
                    ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 2.0)), 10, RAISED());
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 2.0)), 10, HOVER());
                }
                let mx = |x: f32| if he() { rect.left() + rect.right() - x } else { x };
                self.avatar_at(ui, Pos2::new(mx(rect.left() + 50.0), rect.center().y), 28.0, &my_name, &me);
                let name = if my_name.is_empty() { tr("Profile").to_string() } else { my_name.clone() };
                let g = truncated(ui.painter(), &name, FontId::proportional(17.0), TEXT(), rect.width() - 120.0);
                let x = if he() { mx(rect.left() + 92.0) - g.size().x } else { rect.left() + 92.0 };
                ui.painter().galley(Pos2::new(x, rect.center().y - 20.0), g, TEXT());
                let about = if self.my_about.is_empty() { pretty_jid(&me) } else { self.my_about.clone() };
                let g = truncated(ui.painter(), &about, FontId::proportional(13.0), MUTED(), rect.width() - 120.0);
                let x = if he() { mx(rect.left() + 92.0) - g.size().x } else { rect.left() + 92.0 };
                ui.painter().galley(Pos2::new(x, rect.center().y + 4.0), g, MUTED());
                if resp.clicked() {
                    self.set_sec = 0;
                }
                ui.add_space(6.0);
            }
            for (i, &(icon, title, sub)) in SETTINGS_SECTIONS.iter().enumerate().skip(1) {
                let (title, sub) = (tr(title), tr(sub));
                if !q.is_empty() && !title.to_lowercase().contains(&q) && !sub.to_lowercase().contains(&q) {
                    continue;
                }
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 62.0), Sense::click());
                if self.set_sec as usize == i {
                    ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 1.0)), 10, RAISED());
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 1.0)), 10, HOVER());
                }
                let mx = |x: f32| if he() { rect.left() + rect.right() - x } else { x };
                let ir = Rect::from_center_size(Pos2::new(mx(rect.left() + 40.0), rect.center().y), Vec2::splat(22.0));
                paint_icon(ui.painter(), icon, ir, MUTED());
                let g = line_galley(ui.painter(), title, FontId::proportional(15.5), TEXT());
                let x = if he() { mx(rect.left() + 76.0) - g.size().x } else { rect.left() + 76.0 };
                ui.painter().galley(Pos2::new(x, rect.center().y - 19.0), g, TEXT());
                let g = truncated(ui.painter(), sub, FontId::proportional(12.5), MUTED(), rect.width() - 100.0);
                let x = if he() { mx(rect.left() + 76.0) - g.size().x } else { rect.left() + 76.0 };
                ui.painter().galley(Pos2::new(x, rect.center().y + 2.0), g, MUTED());
                if resp.clicked() {
                    self.set_sec = i as u8;
                }
            }
            if q.is_empty() && matches!(self.conn, ConnState::Connected { .. }) {
                ui.add_space(8.0);
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 52.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 1.0)), 10, HOVER());
                }
                let mx = |x: f32| if he() { rect.left() + rect.right() - x } else { x };
                let ir = Rect::from_center_size(Pos2::new(mx(rect.left() + 40.0), rect.center().y), Vec2::splat(20.0));
                paint_icon(ui.painter(), Icon::External, ir, DANGER);
                let g = line_galley(ui.painter(), tr("Log out"), FontId::proportional(15.5), DANGER);
                let x = if he() { mx(rect.left() + 76.0) - g.size().x } else { rect.left() + 76.0 };
                ui.painter().galley(Pos2::new(x, rect.center().y - g.size().y / 2.0), g, DANGER);
                if resp.clicked() {
                    self.confirm = Some(Confirm::Logout);
                }
            }
            ui.add_space(16.0);
        });
    }

    fn agents_page(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::no_frame().frame(Frame::new().fill(BG())).show(ui, |ui| {
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                Frame::new().inner_margin(Margin::symmetric(40, 32)).show(ui, |ui| page(ui, 1100.0, |ui| {
                    let cfg = self.core.cfg();

                    ui.with_layout(col_layout(), |ui| {
                        label(ui, tr("Agents & MCP"), 26.0, TEXT());
                        ui.add_space(4.0);
                    });
                    hrow(ui, |ui| {
                        ui.with_layout(col_layout(), |ui| {
                            label(ui, tr("What AI agents can see and do on your WhatsApp."), 14.0, MUTED());
                        });
                        farrow(ui, |ui| {
                            let cmd = format!(
                                "claude mcp add --transport http kestrel http://127.0.0.1:{}/mcp --header \"Authorization: Bearer {}\"",
                                cfg.api_port, cfg.api_token
                            );
                            if primary_button(ui, tr("Copy Claude Code setup")).clicked() {
                                ui.ctx().copy_text(cmd);
                                self.notify(tr("Copied. Paste it in a terminal."));
                            }
                        });
                    });
                    ui.add_space(16.0);
                    para(ui, tr("Connect n8n, Zapier, Make, your own code or AI agents (Claude Code, MCP) to build bigger workflows. They use the connection below."), 13.0, MUTED());
                    ui.add_space(16.0);

                    let mut new_mode = None;
                    ui.columns(4, |cols| {
                        let modes = [
                            (AgentMode::FullControl, "Agents read, send, react and mark as read on their own, within the send limit."),
                            (AgentMode::Approve, "Agents read freely. Every message they write waits for your approval."),
                            (AgentMode::ReadOnly, "Agents can read and search. They can't send or change anything."),
                        ];
                        let order: Vec<usize> = if he() { vec![3, 2, 1, 0] } else { vec![0, 1, 2, 3] };
                        for (i, (mode, body)) in modes.into_iter().enumerate() {
                            if mode_card(&mut cols[order[i]], tr(mode.label()), tr(body), cfg.agent_mode == mode).clicked() {
                                new_mode = Some(mode);
                            }
                        }
                        let used = self.core.agent_sends_last_minute();
                        card(&mut cols[order[3]], |ui| {
                            ui.set_min_height(104.0);
                            ui.with_layout(col_layout(), |ui| {
                                label(ui, tr("Send limit"), 15.0, TEXT());
                                label(ui, &format!("{used} / {} {}", cfg.agent_sends_per_minute, tr("sends this minute")), 13.0, MUTED());
                                let mut rate = cfg.agent_sends_per_minute;
                                ui.spacing_mut().slider_width = (ui.available_width() - 56.0).max(60.0);
                                if ui.add(egui::Slider::new(&mut rate, 1..=120)).changed() {
                                    self.core.update_config(|c| c.agent_sends_per_minute = rate);
                                }
                            });
                        });
                    });
                    if let Some(mode) = new_mode {
                        self.core.update_config(|c| c.agent_mode = mode);
                        self.core.audit(&Actor::Human, "changed agent mode to", mode.label());
                    }
                    ui.add_space(6.0);
                    ui.with_layout(col_layout(), |ui| {
                        label(ui, tr("Keep the send limit low: WhatsApp bans numbers that behave like bots."), 12.5, MUTED());
                    });
                    ui.add_space(20.0);
                    // what agents can do: the same tools over MCP and REST
                    let defs = crate::tools::definitions();
                    let tools = defs.as_array().cloned().unwrap_or_default();
                    let group = |ro: bool, destructive: bool| -> Vec<String> {
                        tools
                            .iter()
                            .filter(|t| t["annotations"]["readOnlyHint"].as_bool() == Some(ro) && (ro || t["annotations"]["destructiveHint"].as_bool() == Some(destructive)))
                            .filter_map(|t| t["name"].as_str().map(str::to_string))
                            .collect()
                    };
                    let (reads, acts, risky) = (group(true, false), group(false, false), group(false, true));
                    ui.with_layout(col_layout(), |ui| {
                        section_title(ui, &format!("{}  ·  {}", tr("What agents can do"), tools.len()));
                        card(ui, |ui| {
                            ui.with_layout(col_layout(), |ui| {
                                for (title, note, names) in [
                                    (tr("Read"), tr("always allowed"), &reads),
                                    (tr("Send and change"), tr("not in read only; in Approve sends only text, which waits for you"), &acts),
                                    (tr("Delete, leave, block, remove people"), tr("full control only"), &risky),
                                ] {
                                    label(ui, &format!("{title}  ·  {}  ({note})", names.len()), 14.0, TEXT());
                                    ui.add(egui::Label::new(RichText::new(names.join("  ")).monospace().size(11.5).color(MUTED())).wrap());
                                    ui.add_space(8.0);
                                }
                                label(ui, tr("The same tools work over REST: GET /api/tools lists them, POST /api/tools/<name> runs one."), 12.5, MUTED());
                            });
                        });
                    });
                    ui.add_space(24.0);

                    let mut decisions = Vec::new();
                    ui.columns(2, |cols| {
                        let (li, ri) = if he() { (1, 0) } else { (0, 1) };
                        {
                            let left = &mut cols[li];
                            left.with_layout(col_layout(), |left| {
                                section_title(left, &format!("{}  ·  {}", tr("Waiting for approval"), self.pending.len()));
                                if self.pending.is_empty() {
                                    card(left, |ui| label(ui, tr("Nothing is waiting."), 14.0, MUTED()));
                                }
                                for p in &self.pending {
                                    if let Some(a) = draft_card(left, p) {
                                        decisions.push((p.clone(), a));
                                    }
                                    left.add_space(8.0);
                                }

                                left.add_space(16.0);
                                section_title(left, tr("Connection"));
                                card(left, |ui| {
                                    kv(ui, "MCP", &format!("http://127.0.0.1:{}/mcp", cfg.api_port));
                                    kv(ui, "REST", &format!("http://127.0.0.1:{}/api", cfg.api_port));
                                    kv(ui, "Token", &cfg.api_token);
                                    ui.add_space(4.0);
                                    if btn(ui, tr("New token")).tip(tr("If someone else may have seen this one")).clicked() {
                                        self.confirm = Some(Confirm::NewToken);
                                    }
                                    ui.add_space(8.0);
                                    label(ui, tr("Webhooks get a POST for every new message"), 12.5, MUTED());
                                    let mut remove = None;
                                    for (i, w) in cfg.webhooks.iter().enumerate() {
                                        ui.horizontal(|ui| {
                                            ui.label(RichText::new(w).monospace().size(12.0));
                                            if btn(ui, tr("Remove")).clicked() {
                                                remove = Some(i);
                                            }
                                        });
                                    }
                                    if let Some(i) = remove {
                                        self.core.update_config(|c| {
                                            c.webhooks.remove(i);
                                        });
                                    }
                                    ui.horizontal(|ui| {
                                        let w = (ui.available_width() - 64.0).max(80.0);
                                        ui.add(TextEdit::singleline(&mut self.webhook_input).hint_text("https://…").desired_width(w));
                                        if btn(ui, tr("Add")).clicked() && self.webhook_input.starts_with("http") {
                                            let w = std::mem::take(&mut self.webhook_input);
                                            self.core.update_config(|c| c.webhooks.push(w));
                                        }
                                    });
                                });
                            });
                        }

                        let right = &mut cols[ri];
                        right.with_layout(col_layout(), |right| {
                            section_title(right, tr("Activity"));
                            card(right, |ui| {
                                if self.audit.is_empty() {
                                    label(ui, tr("No activity yet."), 14.0, MUTED());
                                }
                                for (i, a) in self.audit.iter().take(60).enumerate() {
                                    if i > 0 {
                                        ui.add(egui::Separator::default().spacing(12.0));
                                    }
                                    hrow_top(ui, |ui| {
                                        ui.add_sized([62.0, 18.0], egui::Label::new(RichText::new(time_label(a.ts)).size(12.0).color(MUTED())));
                                        ui.with_layout(col_layout(), |ui| {
                                            let who = a.actor.strip_prefix("agent:").unwrap_or(&a.actor);
                                            let who = if who == "you" { tr("You") } else { who };
                                            label(ui, &format!("{who} {}", a.action), 13.5, TEXT());
                                            if !a.detail.is_empty() {
                                                let g = truncated(ui.painter(), &a.detail, FontId::proportional(13.0), MUTED(), ui.available_width());
                                                ui.add(egui::Label::new(g));
                                            }
                                        });
                                    });
                                }
                            });
                        });
                    });
                    for (p, a) in decisions {
                        match a {
                            DraftAction::Send => self.resolve_pending(p.id, true),
                            DraftAction::Discard => self.resolve_pending(p.id, false),
                            DraftAction::Edit => {
                                self.resolve_pending(p.id, false);
                                self.open_chat(p.to.clone());
                                self.composer = p.text.clone();
                            }
                        }
                    }
                }));
            });
        });
    }

    fn forward_dialog(&mut self, ui: &mut egui::Ui) {
        let Some(f) = &mut self.forward else { return };
        if f.dirty {
            f.dirty = false;
            f.results = self.core.store.list_chats(f.query.trim(), false, false, 200).unwrap_or_default();
        }
        let mut close = false;
        let mut send = false;
        let modal = egui::Modal::new(uid("forward")).frame(Frame::new().fill(SURFACE()).corner_radius(14).inner_margin(Margin::same(18))).show(ui.ctx(), |ui| {
            ui.set_width(420.0);
            ui.with_layout(col_layout(), |ui| {
                label(ui, tr("Forward message to"), 18.0, TEXT());
                ui.add_space(10.0);
                let hint = gal(ui, tr("Search"), 14.0, MUTED());
                let r = edit_box(ui, &mut f.query, uid("forward_search"), Lines::One, 14.0, |t| t.hint_text(hint).desired_width(f32::INFINITY).margin(Margin::symmetric(10, 7))).response();
                if r.changed() {
                    f.dirty = true;
                }
                r.request_focus();
                ui.add_space(8.0);
                ScrollArea::vertical().max_height(360.0).auto_shrink([false, true]).show(ui, |ui| {
                    for c in &f.results {
                        let on = f.picked.iter().any(|(j, _)| j == &c.jid);
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 48.0), Sense::click());
                        let p = ui.painter();
                        if on {
                            p.rect_filled(rect, 8, RAISED());
                        } else if resp.hovered() {
                            p.rect_filled(rect, 8, HOVER());
                        }
                        let mx = |x: f32| if he() { rect.left() + rect.right() - x } else { x };
                        paint_avatar(p, Pos2::new(mx(rect.left() + 26.0), rect.center().y), 17.0, &c.name, &c.jid, None);
                        let g = truncated(p, &c.name, FontId::proportional(14.5), TEXT(), rect.width() - 110.0);
                        let x = if he() { mx(rect.left() + 54.0) - g.size().x } else { rect.left() + 54.0 };
                        p.galley(Pos2::new(x, rect.center().y - g.size().y / 2.0), g, TEXT());
                        let cb = Rect::from_center_size(Pos2::new(mx(rect.right() - 20.0), rect.center().y), Vec2::splat(18.0));
                        if on {
                            p.rect_filled(cb, 4, ACCENT());
                            paint_icon(p, Icon::Check, cb.shrink(3.0), ON_ACCENT());
                        } else {
                            p.rect_stroke(cb, 4, Stroke::new(1.5, MUTED()), egui::StrokeKind::Inside);
                        }
                        if resp.clicked() {
                            if on {
                                f.picked.retain(|(j, _)| j != &c.jid);
                            } else if f.picked.len() < 5 {
                                f.picked.push((c.jid.clone(), c.name.clone()));
                            }
                        }
                    }
                });
                ui.add_space(10.0);
                hrow(ui, |ui| {
                    let names = f.picked.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(", ");
                    let w = (ui.available_width() - 200.0).max(40.0);
                    let g = truncated(ui.painter(), &names, FontId::proportional(13.0), MUTED(), w);
                    ui.add(egui::Label::new(g));
                    farrow(ui, |ui| {
                        if !f.picked.is_empty() && primary_button(ui, &format!("{} ({})", tr("Forward"), f.picked.len())).clicked() {
                            send = true;
                        }
                        if btn(ui, tr("Cancel")).clicked() {
                            close = true;
                        }
                    });
                });
            });
        });
        if modal.should_close() {
            close = true;
        }
        if send {
            let f = self.forward.take().unwrap();
            let to: Vec<String> = f.picked.iter().map(|(j, _)| j.clone()).collect();
            for m in f.msgs {
                let (core, to) = (self.core.clone(), to.clone());
                self.spawn(async move { core.forward(Actor::Human, &m.chat_jid, &m.id, &to).await });
            }
            self.notify(tr("Forwarded"));
        } else if close {
            self.forward = None;
        }
    }

    fn confirm_dialog(&mut self, ui: &mut egui::Ui) {
        let Some(c) = &self.confirm else { return };
        let mut choice: Option<u8> = None; // 1 = main action, 2 = second action
        let (title, body, main, second): (String, String, &str, Option<&str>) = match c {
            // channel updates are either there for all followers or gone for all
            Confirm::DeleteMsg(m) if chanui::is_channel(&m.chat_jid) => (tr("Delete this update?").to_string(), tr("It will be removed for all followers.").to_string(), tr("Delete for everyone"), None),
            Confirm::DeleteMsg(m) => {
                let theirs = self.msg_rights(m).delete_theirs;
                (
                    tr("Delete message?").to_string(),
                    if theirs { tr("As a group admin you can delete this message for everyone.").to_string() } else { String::new() },
                    tr("Delete for me"),
                    ((m.from_me || theirs) && chrono::Utc::now().timestamp() - m.ts < 2 * 24 * 3600).then(|| tr("Delete for everyone")),
                )
            }
            Confirm::DeleteChannel(_, n) => (format!("{} {n}?", tr("Delete channel")), tr("The channel and all its updates will be gone for everyone. This can't be undone.").to_string(), tr("Delete channel"), None),
            Confirm::ClearChat(_, n) => (format!("{} {n}?", tr("Clear this chat:")), tr("Messages will be removed from this device and your other devices.").to_string(), tr("Clear chat"), None),
            Confirm::DeleteChat(_, n) => (format!("{} {n}?", tr("Delete this chat:")), tr("Messages will be removed from this device and your other devices.").to_string(), tr("Delete chat"), None),
            Confirm::Block(_, n) => (format!("{} {n}?", tr("Block")), tr("Blocked contacts can't call you or send you messages.").to_string(), tr("Block"), None),
            Confirm::Leave(_, n) => (format!("{} {n}?", tr("Exit group")), tr("You will stop receiving messages from this group.").to_string(), tr("Exit group"), None),
            Confirm::Logout => (tr("Log out?").to_string(), tr("This unlinks Kestrel from your phone. Your messages stay on this computer.").to_string(), tr("Log out"), None),
            Confirm::NewToken => (tr("Make a new token?").to_string(), tr("Every agent and workflow you connected stops working until you give it the new one.").to_string(), tr("New token"), None),
            Confirm::ClearCalls => (tr("Clear call log?").to_string(), tr("This clears your call history on this computer.").to_string(), tr("Clear"), None),
            Confirm::ExitCommunity(_, n) => (format!("{} {n}?", tr("Exit community")), tr("You will exit this community and all of its groups.").to_string(), tr("Exit community"), None),
            Confirm::DeactivateCommunity(_, n) => (
                format!("{} {n}?", tr("Deactivate community")),
                tr("Everyone will be removed from the announcements group. The other groups stay, as ordinary groups.").to_string(),
                tr("Deactivate"),
                None,
            ),
            Confirm::DeleteMany(v) => (
                format!("{} {}?", tr("Delete messages:"), v.len()),
                String::new(),
                tr("Delete for me"),
                v.iter().all(|m| m.from_me && chrono::Utc::now().timestamp() - m.ts < 2 * 24 * 3600).then(|| tr("Delete for everyone")),
            ),
        };
        let modal = egui::Modal::new(uid("confirm")).frame(Frame::new().fill(SURFACE()).corner_radius(14).inner_margin(Margin::same(20))).show(ui.ctx(), |ui| {
            ui.set_width(380.0);
            ui.with_layout(col_layout(), |ui| {
                para(ui, &title, 17.0, TEXT());
                if !body.is_empty() {
                    ui.add_space(6.0);
                    para(ui, &body, 13.5, MUTED());
                }
                ui.add_space(16.0);
                farrow(ui, |ui| {
                    if danger_btn(ui, main).clicked() {
                        choice = Some(1);
                    }
                    if let Some(s) = second {
                        if danger_btn(ui, s).clicked() {
                            choice = Some(2);
                        }
                    }
                    if btn(ui, tr("Cancel")).clicked() {
                        choice = Some(0);
                    }
                });
            });
        });
        if modal.should_close() && choice.is_none() {
            choice = Some(0);
        }
        let Some(choice) = choice else { return };
        let c = self.confirm.take().unwrap();
        if choice == 0 {
            return;
        }
        let core = self.core.clone();
        match c {
            Confirm::DeleteChannel(j, _) => {
                let j2 = j.clone();
                self.task(async move { core.wa.delete_channel(&core, &j).await }, move |app, _| app.channel_gone(&j2, tr("Channel deleted")));
            }
            Confirm::DeleteMsg(m) => {
                let everyone = choice == 2 || chanui::is_channel(&m.chat_jid);
                self.spawn(async move { core.delete_message(Actor::Human, &m.chat_jid, &m.id, everyone).await });
            }
            Confirm::ClearChat(j, _) => self.spawn(async move { core.chat_action(Actor::Human, &j, ChatAction::Clear).await }),
            Confirm::DeleteChat(j, _) => {
                if self.selected.as_deref() == Some(j.as_str()) {
                    self.close_chat();
                }
                self.spawn(async move { core.chat_action(Actor::Human, &j, ChatAction::Delete).await });
            }
            Confirm::Block(j, _) => self.spawn(async move { core.chat_action(Actor::Human, &j, ChatAction::Block(true)).await }),
            Confirm::Leave(j, _) => self.spawn(async move { core.chat_action(Actor::Human, &j, ChatAction::Leave).await }),
            Confirm::Logout => {
                self.close_chat();
                self.spawn(async move { core.logout().await });
            }
            Confirm::NewToken => {
                self.core.update_config(|c| c.api_token = crate::core::random_token());
                self.notify(tr("The old token no longer works"));
            }
            Confirm::ClearCalls => {
                let _ = self.core.store.delete_calls(&[]);
                self.calls_ui_select("");
                self.notify(tr("Call log cleared"));
            }
            Confirm::ExitCommunity(j, _) => self.community_gone(j, true),
            Confirm::DeactivateCommunity(j, _) => self.community_gone(j, false),
            Confirm::DeleteMany(v) => {
                let everyone = choice == 2;
                self.selecting = false;
                self.picked_msgs.clear();
                self.spawn(async move {
                    for m in v {
                        core.delete_message(Actor::Human, &m.chat_jid, &m.id, everyone).await?;
                    }
                    Ok(())
                });
            }
        }
    }

    fn image_viewer(&mut self, ui: &mut egui::Ui) {
        let Some(m) = self.viewer.clone() else {
            self.stop_viewer_video();
            return;
        };
        let ctx = ui.ctx().clone();
        let screen = ctx.content_rect();
        let mut act: Option<MsgAction> = None;
        let mut close = false;
        let info = media_info(&m);
        // Every photo in this chat, oldest first: the strip at the bottom and ← →.
        let mut media = self.core.store.media_in_chat(&m.chat_jid, &["image", "video"], 500).unwrap_or_default();
        let is_video = matches!(info.kind, MediaKind::Video | MediaKind::Gif);
        media.reverse();
        let pos = media.iter().position(|x| x.id == m.id);
        egui::Area::new(uid("viewer")).order(egui::Order::Foreground).fixed_pos(screen.min).show(&ctx, |ui| {
            let (bg, bg_resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(bg, 0, pdfview::viewer_backdrop());
            let bar = Rect::from_min_size(screen.min, Vec2::new(screen.width(), 60.0));
            let strip_h = if media.len() > 1 { 84.0 } else { 0.0 };
            let strip = Rect::from_min_max(Pos2::new(screen.left(), screen.bottom() - strip_h), screen.max);
            let cap_w = (screen.width() - 200.0).clamp(200.0, 720.0);
            let cap = (!info.caption.trim().is_empty()).then(|| rich::rich_galley(ui.painter(), &info.caption, 15.0, TEXT(), Color32::from_rgb(0x53, 0xBD, 0xEB), cap_w));
            let cap_h = cap.as_ref().map_or(0.0, |r| r.galley.size().y.min(96.0) + 22.0);
            let cap_rect = Rect::from_min_max(Pos2::new(screen.left(), strip.top() - cap_h), Pos2::new(screen.right(), strip.top()));
            let clip = Rect::from_min_max(Pos2::new(screen.left(), bar.bottom()), Pos2::new(screen.right(), cap_rect.top()));
            let area = Rect::from_min_max(Pos2::new(screen.left() + 80.0, clip.top() + 16.0), Pos2::new(screen.right() - 80.0, clip.bottom() - 12.0));

            // Zoom: mouse wheel (toward the pointer), Ctrl+wheel / pinch, + and - keys,
            // double-click. Drag to move a zoomed photo.
            let (scroll, pinch, hover) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta(), i.pointer.hover_pos()));
            let old = self.viewer_zoom;
            let mut z = old;
            if !is_video && hover.is_some_and(|h| clip.contains(h)) {
                if scroll != 0.0 {
                    z *= 1.0 + scroll / 400.0;
                }
                z *= pinch;
            }
            if ui.input(|i| i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals)) {
                z *= 1.25;
            }
            if ui.input(|i| i.key_pressed(Key::Minus)) {
                z /= 1.25;
            }
            let z = z.clamp(1.0, 8.0);
            if z != old {
                let q = z / old;
                let p = hover.filter(|h| clip.contains(*h)).unwrap_or(area.center());
                self.viewer_pan = p - area.center() - (p - area.center() - self.viewer_pan) * q;
                self.viewer_zoom = z;
            }
            if self.viewer_zoom <= 1.0 {
                self.viewer_pan = Vec2::ZERO;
            }

            if is_video {
                self.viewer_video(ui, &m, &info, area, clip);
            } else {
            match self.media.full(&ctx, &self.core, &m) {
                Some(Tex::Ready(t)) => {
                    let size = t.resolution_vec2();
                    let fit = (area.width() / size.x).min(area.height() / size.y).min(1.0);
                    let disp = size * fit * self.viewer_zoom;
                    let room = ((disp - clip.size()) / 2.0).max(Vec2::ZERO);
                    self.viewer_pan = self.viewer_pan.clamp(-room, room);
                    let r = Rect::from_center_size(area.center() + self.viewer_pan, disp);
                    ui.painter_at(clip).image(t.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                    let resp = ui.interact(r.intersect(clip), uid("viewer_img"), Sense::click_and_drag());
                    rmenu(&resp, |ui| act = act.take().or(viewer_menu(ui, &m, is_video)));
                    if ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy))) {
                        act = Some(MsgAction::CopyImage);
                    }
                    if resp.dragged() && self.viewer_zoom > 1.0 {
                        self.viewer_pan += resp.drag_delta();
                    }
                    if resp.double_clicked() {
                        if self.viewer_zoom > 1.0 {
                            self.viewer_zoom = 1.0;
                            self.viewer_pan = Vec2::ZERO;
                        } else {
                            self.viewer_zoom = 2.5;
                            if let Some(pp) = resp.interact_pointer_pos() {
                                self.viewer_pan = (area.center() - pp) * 1.5;
                            }
                        }
                    }
                    if resp.hovered() {
                        ctx.set_cursor_icon(if self.viewer_zoom > 1.0 {
                            if resp.dragged() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab }
                        } else {
                            egui::CursorIcon::ZoomIn
                        });
                    }
                }
                Some(Tex::Failed(e)) => {
                    bidi_text(ui.painter(), area.center(), Align2::CENTER_CENTER, e, FontId::proportional(15.0), DANGER);
                }
                _ => {
                    bidi_text(ui.painter(), area.center(), Align2::CENTER_CENTER, tr("Loading…"), FontId::proportional(15.0), MUTED());
                }
            }
            }

            // previous / next
            let (left_k, right_k) = ui.input(|i| (i.key_pressed(Key::ArrowLeft), i.key_pressed(Key::ArrowRight)));
            if let Some(i) = pos {
                let older = i.checked_sub(1).and_then(|j| media.get(j)).cloned();
                let newer = media.get(i + 1).cloned();
                let (l, r) = if he() { (newer, older) } else { (older, newer) };
                for (side, target, key) in [(-1.0, l, left_k), (1.0, r, right_k)] {
                    let Some(t) = target else { continue };
                    let c = Pos2::new(if side < 0.0 { screen.left() + 38.0 } else { screen.right() - 38.0 }, area.center().y);
                    let rr = Rect::from_center_size(c, Vec2::splat(44.0));
                    let resp = ui.interact(rr, uid(("vnav", side as i32)), Sense::click());
                    ui.painter().circle_filled(c, 22.0, if resp.hovered() { RAISED() } else { SURFACE() });
                    ui.painter().circle_stroke(c, 22.0, Stroke::new(1.0, LINE()));
                    ui.painter().text(c - Vec2::new(0.0, 2.0), Align2::CENTER_CENTER, if side < 0.0 { "‹" } else { "›" }, FontId::proportional(30.0), TEXT());
                    if resp.clicked() || key {
                        self.viewer_nav = Some(t);
                    }
                }
            }

            // caption, under the photo
            if let Some(rg) = &cap {
                let r = Rect::from_center_size(cap_rect.center(), Vec2::new(cap_w, cap_h - 22.0));
                let mut cu = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(Layout::top_down(Align::Center)));
                ScrollArea::vertical().max_height(96.0).auto_shrink([false, true]).show(&mut cu, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add(egui::Label::new(rg.galley.clone()));
                    });
                });
            }

            // thumbnails, current one in the middle
            if strip_h > 0.0 {
                let side = 54.0;
                let step = side + 8.0;
                let cur = pos.unwrap_or(0) as f32;
                let p = ui.painter_at(strip);
                for (k, mm) in media.iter().enumerate() {
                    let off = (k as f32 - cur) * step * if he() { -1.0 } else { 1.0 };
                    let c = Pos2::new(strip.center().x + off, strip.center().y);
                    let r = Rect::from_center_size(c, Vec2::splat(side));
                    if !strip.intersects(r) {
                        continue;
                    }
                    let resp = ui.interact(r, uid(("vthumb", k)), Sense::click());
                    let tex = match self.media.thumb(&ctx, mm, media_info(mm).thumb) {
                        Some(Tex::Ready(t)) => Some(t.clone()),
                        _ => None,
                    };
                    match tex {
                        Some(t) => {
                            let ts = t.resolution_vec2();
                            let s = ts.x.min(ts.y);
                            let uv = Rect::from_center_size(Pos2::new(0.5, 0.5), Vec2::new(s / ts.x, s / ts.y));
                            p.image(t.id(), r, uv, if mm.id == m.id || resp.hovered() { Color32::WHITE } else { Color32::from_white_alpha(150) });
                        }
                        None => {
                            p.rect_filled(r, 4, RAISED());
                        }
                    }
                    if mm.kind == "video" {
                        p.circle_filled(r.center(), 11.0, Color32::from_black_alpha(150));
                        paint_icon(&p, Icon::Play, Rect::from_center_size(r.center() + Vec2::new(1.0, 0.0), Vec2::splat(10.0)), Color32::WHITE);
                    }
                    if mm.id == m.id {
                        p.rect_stroke(r, 4, Stroke::new(3.0, ACCENT()), egui::StrokeKind::Inside);
                    }
                    if resp.clicked() && mm.id != m.id {
                        self.viewer_nav = Some(mm.clone());
                    }
                }
            }

            // Top bar last, so a zoomed photo never covers its buttons.
            ui.painter().rect_filled(bar, 0, SURFACE());
            let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(bar.shrink2(Vec2::new(16.0, 10.0))).layout(row_layout()));
            let who = if m.from_me { tr("You").to_string() } else { self.core.person(if m.sender.is_empty() { &m.chat_jid } else { &m.sender }).title() };
            let (ar, _) = inner.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
            let avatar_jid = if m.from_me { self.core.wa.me().unwrap_or_default() } else if m.sender.is_empty() { m.chat_jid.clone() } else { m.sender.clone() };
            self.avatar_at(&mut inner, ar.center(), 20.0, &who, &avatar_jid);
            inner.add_space(4.0);
            inner.with_layout(col_layout(), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                label(ui, &who, 15.0, TEXT());
                label(ui, &full_time(m.ts), 12.0, MUTED());
            });
            farrow(&mut inner, |ui| {
                if icon_button(ui, Icon::Close, tr("Close")).clicked() {
                    close = true;
                }
                let more = icon_button(ui, Icon::Dots, tr("Menu"));
                menu_of(&more).show(|ui| act = act.take().or(viewer_menu(ui, &m, is_video)));
                if icon_button(ui, Icon::Download, tr("Download")).clicked() {
                    act = Some(MsgAction::SaveAs);
                }
                if icon_button(ui, Icon::Forward, tr("Forward")).clicked() {
                    act = Some(MsgAction::Forward);
                }
                let react = icon_button(ui, Icon::Smile, tr("React"));
                menu_of(&react).show(|ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        for e in QUICK_REACTIONS {
                            if ui.add(egui::Button::new(RichText::new(e).size(19.0)).frame(false).min_size(Vec2::splat(32.0))).clicked() {
                                act = Some(MsgAction::React(e));
                            }
                        }
                    });
                });
                if icon_toggle(ui, Icon::Star, m.starred, if m.starred { tr("Unstar") } else { tr("Star") }).clicked() {
                    act = Some(MsgAction::Star(!m.starred));
                }
                ui.add_space(8.0);
                if !is_video && icon_button(ui, Icon::ZoomIn, tr("Zoom in")).clicked() {
                    self.viewer_zoom = (self.viewer_zoom * 1.25).min(8.0);
                }
                if self.viewer_zoom > 1.0 && icon_button(ui, Icon::ZoomOut, tr("Zoom out")).clicked() {
                    self.viewer_zoom = (self.viewer_zoom / 1.25).max(1.0);
                }
            });
            ui.painter().line_segment([bar.left_bottom(), bar.right_bottom()], Stroke::new(1.0, LINE()));

            // A click on the empty backdrop closes, like WhatsApp.
            if bg_resp.clicked() && bg_resp.interact_pointer_pos().is_some_and(|p| clip.contains(p)) {
                close = true;
            }
        });
        if let Some(n) = self.viewer_nav.take() {
            self.stop_viewer_video();
            self.viewer = Some(n);
            self.viewer_zoom = 1.0;
            self.viewer_pan = Vec2::ZERO;
        }
        if let Some(a) = act {
            if matches!(a, MsgAction::Reply | MsgAction::Forward | MsgAction::Jump(_) | MsgAction::Delete) {
                self.viewer = None;
            }
            if matches!(a, MsgAction::Jump(_)) && self.selected.as_deref() != Some(m.chat_jid.as_str()) {
                self.open_chat(m.chat_jid.clone());
            }
            self.do_msg_action(ui, &m, a);
        }
        if close {
            self.stop_viewer_video();
            self.viewer = None;
            self.viewer_zoom = 1.0;
            self.viewer_pan = Vec2::ZERO;
        }
    }

    fn toast_overlay(&mut self, ui: &mut egui::Ui) {
        let Some((msg, color, at)) = &self.toast else { return };
        // long explanations stay long enough to read
        if at.elapsed() > Duration::from_secs(5 + msg.chars().count() as u64 / 25) {
            self.toast = None;
            return;
        }
        let width = (ui.ctx().content_rect().width() - 80.0).min(560.0);
        let g = rtl_galley(ui.painter(), &i18n::tr_any(msg), FontId::proportional(14.0), *color, width, false);
        egui::Area::new(uid("toast")).order(egui::Order::Tooltip).anchor(Align2::CENTER_BOTTOM, [0.0, -96.0]).show(ui.ctx(), |ui| {
            Frame::new()
                .fill(RAISED())
                .stroke(Stroke::new(1.0, *color))
                .corner_radius(10)
                .inner_margin(Margin::symmetric(14, 9))
                .show(ui, |ui| ui.add(egui::Label::new(g)));
        });
        ui.ctx().request_repaint_after(Duration::from_millis(500));
    }
}

// ---------------------------------------------------------------- menus

fn chat_menu_items(ui: &mut egui::Ui, c: &Chat, in_header: bool, lists: &[(String, bool)]) -> Option<ChatMenu> {
    let mut a = None;
    ui.set_min_width(220.0);
    let mut item = |ui: &mut egui::Ui, text: &str, act: ChatMenu, danger: bool| {
        let r = if danger { danger_btn(ui, text) } else { btn(ui, text) };
        if r.clicked() {
            a = Some(act);
        }
    };
    if WINDOW.get() == 0 {
        item(ui, tr("Open in new window"), ChatMenu::Window, false);
    }
    if in_header {
        item(ui, if WINDOW.get() == 0 { tr("Close chat") } else { tr("Close window") }, ChatMenu::Close, false);
    }
    item(ui, if c.archived { tr("Unarchive chat") } else { tr("Archive chat") }, ChatMenu::Act(ChatAction::Archive(!c.archived)), false);
    if c.is_muted() {
        item(ui, tr("Unmute notifications"), ChatMenu::Act(ChatAction::Mute(0)), false);
    } else {
        let now = chrono::Utc::now().timestamp();
        submenu(ui, tr("Mute notifications"), |ui| {
            for (t, until) in [("8 hours", now + 8 * 3600), ("1 week", now + 7 * 24 * 3600), ("Always", -1)] {
                if btn(ui, tr(t)).clicked() {
                    a = Some(ChatMenu::Act(ChatAction::Mute(until)));
                }
            }
        });
    }
    if !lists.is_empty() {
        submenu(ui, tr("Add to list"), |ui| {
            for (i, (name, on)) in lists.iter().enumerate() {
                let mut v = *on;
                if toggle_row(ui, name, &mut v) {
                    a = Some(ChatMenu::List(i, v));
                }
            }
        });
    }
    let mut item = |ui: &mut egui::Ui, text: &str, act: ChatMenu, danger: bool| {
        let r = if danger { danger_btn(ui, text) } else { btn(ui, text) };
        if r.clicked() {
            a = Some(act);
        }
    };
    item(ui, if c.pinned { tr("Unpin chat") } else { tr("Pin chat") }, ChatMenu::Act(ChatAction::Pin(!c.pinned)), false);
    item(ui, if c.favorite { tr("Remove from favorites") } else { tr("Add to favorites") }, ChatMenu::Favorite(!c.favorite), false);
    if in_header {
        item(ui, if c.is_group { tr("Group info") } else { tr("Contact info") }, ChatMenu::Info, false);
        item(ui, tr("Select messages"), ChatMenu::Select, false);
        item(ui, tr("Search"), ChatMenu::Search, false);
    }
    if c.unread != 0 {
        item(ui, tr("Mark as read"), ChatMenu::MarkRead, false);
    } else {
        item(ui, tr("Mark as unread"), ChatMenu::Act(ChatAction::MarkUnread), false);
    }
    ui.separator();
    if c.is_group {
        item(ui, tr("Exit group"), ChatMenu::AskLeave, true);
    } else {
        item(ui, tr("Block"), ChatMenu::AskBlock, true);
    }
    item(ui, tr("Report"), ChatMenu::Report, true);
    item(ui, tr("Clear chat"), ChatMenu::AskClear, true);
    item(ui, tr("Delete chat"), ChatMenu::AskDelete, true);
    a
}

/// What I may do with a message beyond the usual, from my role where it was sent.
#[derive(Clone, Copy, Default)]
struct MsgRights {
    /// An update in a channel I run.
    own_channel: bool,
    /// Someone else's message in a group I'm an admin of.
    delete_theirs: bool,
    report_to_admins: bool,
}

/// The menu of an open photo or video.
fn viewer_menu(ui: &mut egui::Ui, m: &Message, is_video: bool) -> Option<MsgAction> {
    let mut act = None;
    ui.set_min_width(200.0);
    let mut item = |ui: &mut egui::Ui, text: &str, a: MsgAction| {
        if btn(ui, tr(text)).clicked() {
            act = Some(a);
        }
    };
    item(ui, "Reply", MsgAction::Reply);
    if !is_video {
        item(ui, "Copy image", MsgAction::CopyImage);
    }
    item(ui, "Download", MsgAction::SaveAs);
    item(ui, "Go to message", MsgAction::Jump(m.id.clone()));
    item(ui, "Open in another app", MsgAction::Open);
    ui.separator();
    if danger_btn(ui, tr("Delete")).clicked() {
        act = Some(MsgAction::Delete);
    }
    act
}

fn msg_menu_items(ui: &mut egui::Ui, m: &Message, info: &MediaInfo, is_group: bool, pinned: bool, can_pin: bool, rights: MsgRights) -> Option<MsgAction> {
    let mut a = None;
    ui.set_min_width(200.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for e in QUICK_REACTIONS {
            if ui.add(egui::Button::new(RichText::new(e).size(19.0)).frame(false).min_size(Vec2::splat(32.0))).clicked() {
                a = Some(MsgAction::React(e));
            }
        }
    });
    ui.separator();
    let mut item = |ui: &mut egui::Ui, text: &str, act: MsgAction| {
        if btn(ui, text).clicked() {
            a = Some(act);
        }
    };
    if m.chat_jid.ends_with("@newsletter") {
        // Channel updates: followers can react, copy, forward and save.
        let has_text = if info.kind == MediaKind::None { !m.text.is_empty() } else { !info.caption.is_empty() };
        if has_text {
            item(ui, tr("Copy"), MsgAction::Copy);
        }
        item(ui, tr("Forward"), MsgAction::Forward);
        if info.kind != MediaKind::None {
            item(ui, tr("Open"), MsgAction::Open);
            item(ui, tr("Download"), MsgAction::SaveAs);
        }
        if !m.text.trim().is_empty() {
            item(ui, tr("Translate"), MsgAction::Translate);
        }
        item(ui, tr("Select"), MsgAction::Select);
        if rights.own_channel {
            ui.separator();
            if m.kind == "text" && btn(ui, tr("Edit")).clicked() {
                a = Some(MsgAction::Edit);
            }
            if danger_btn(ui, tr("Delete")).clicked() {
                a = Some(MsgAction::Delete);
            }
        }
        return a;
    }
    item(ui, tr("Reply"), MsgAction::Reply);
    if is_group && !m.from_me {
        let who = if m.sender_name.chars().any(char::is_alphabetic) { m.sender_name.clone() } else { pretty_jid(&m.sender) };
        item(ui, &format!("{} {who}", tr("Message")), MsgAction::OpenChat(m.sender.clone()));
        item(ui, &format!("{} {who}", tr("Mention")), MsgAction::Mention(m.sender.clone()));
    }
    let has_text = if info.kind == MediaKind::None { !m.text.is_empty() } else { !info.caption.is_empty() };
    if has_text {
        item(ui, tr("Copy"), MsgAction::Copy);
    }
    if crate::more::first_link(&m.text).is_some() {
        item(ui, tr("Copy link"), MsgAction::CopyLink);
    }
    if matches!(info.kind, MediaKind::Image | MediaKind::Sticker) || m.kind == "image" {
        item(ui, tr("Copy image"), MsgAction::CopyImage);
    }
    item(ui, tr("Forward"), MsgAction::Forward);
    if info.kind != MediaKind::None {
        item(ui, tr("Open"), MsgAction::Open);
        item(ui, tr("Download"), MsgAction::SaveAs);
    }
    if !can_pin {
        // In a group where only admins can edit, members can't pin.
    } else if pinned {
        item(ui, tr("Unpin"), MsgAction::Unpin);
    } else {
        submenu(ui, tr("Pin"), |ui| {
            for (d, t) in [(1, "24 hours"), (7, "7 days"), (30, "30 days")] {
                if btn(ui, tr(t)).clicked() {
                    a = Some(MsgAction::PinFor(d));
                }
            }
        });
    }
    let mut item = |ui: &mut egui::Ui, text: &str, act: MsgAction| {
        if btn(ui, text).clicked() {
            a = Some(act);
        }
    };
    item(ui, if m.starred { tr("Unstar") } else { tr("Star") }, MsgAction::Star(!m.starred));
    if !m.text.trim().is_empty() && !m.deleted {
        item(ui, tr("Translate"), MsgAction::Translate);
    }
    if m.from_me && m.kind == "text" && chrono::Utc::now().timestamp() - m.ts < 15 * 60 {
        item(ui, tr("Edit"), MsgAction::Edit);
    }
    if is_group && !m.from_me {
        item(ui, tr("Reply privately"), MsgAction::ReplyPrivately);
    }
    if m.from_me {
        item(ui, tr("Message info"), MsgAction::Info);
    }
    item(ui, tr("Select"), MsgAction::Select);
    if !m.from_me {
        if rights.report_to_admins {
            item(ui, tr("Report to admins"), MsgAction::ReportToAdmins);
        }
        item(ui, tr("Report"), MsgAction::Report);
    }
    ui.separator();
    if danger_btn(ui, tr("Delete")).clicked() {
        a = Some(MsgAction::Delete);
    }
    a
}

// ---------------------------------------------------------------- pieces

fn link_screen(ui: &mut egui::Ui, conn: &ConnState) {
    let avail = ui.available_size();
    let qr_side = 320.0;
    let text_w = 420.0f32.min(avail.x - qr_side - 120.0).max(260.0);
    let content_w = text_w + 64.0 + qr_side;
    ui.add_space(((avail.y - 420.0) / 2.0).max(24.0));
    ui.with_layout(row_layout().with_cross_align(Align::Min), |ui| {
        ui.add_space(((avail.x - content_w) / 2.0).max(24.0));
        ui.with_layout(col_layout(), |ui| {
            ui.set_width(text_w);
            hrow(ui, |ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                logo(ui.painter(), r);
                label(ui, "Kestrel", 19.0, TEXT());
            });
            ui.add_space(28.0);
            label(ui, tr("Link your WhatsApp"), 32.0, TEXT());
            ui.add_space(8.0);
            para(ui, tr("Kestrel becomes a linked device, like WhatsApp Web. Your phone stays the main device."), 15.0, MUTED());
            ui.add_space(26.0);
            for (i, step) in ["Open WhatsApp on your phone", "Settings  →  Linked devices  →  Link a device", "Point your phone at the code"].iter().enumerate() {
                hrow(ui, |ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                    ui.painter().circle_filled(r.center(), 13.0, RAISED());
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, (i + 1).to_string(), FontId::proportional(13.0), TEXT());
                    ui.add_space(4.0);
                    label(ui, tr(step), 15.0, TEXT());
                });
                ui.add_space(12.0);
            }
            ui.add_space(12.0);
            para(ui, tr("Messages stay on this computer. Agents get nothing until you connect one."), 13.0, MUTED());
        });
        ui.add_space(64.0);
        ui.vertical(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(qr_side), Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, 16, Color32::WHITE);
            if let ConnState::Qr { code } = conn {
                if let Ok(qr) = qrcode::QrCode::new(code.as_bytes()) {
                    let n = qr.width();
                    let inner = rect.shrink(20.0);
                    let cell = inner.width() / n as f32;
                    for (i, c) in qr.to_colors().iter().enumerate() {
                        if *c == qrcode::Color::Dark {
                            let min = inner.min + Vec2::new((i % n) as f32 * cell, (i / n) as f32 * cell);
                            p.rect_filled(Rect::from_min_size(min, Vec2::splat(cell + 0.4)), 0, Color32::BLACK);
                        }
                    }
                }
            } else {
                let g = line_galley(p, tr("Connecting…"), FontId::proportional(16.0), Color32::from_gray(110));
                p.galley(rect.center() - g.size() / 2.0, g, Color32::from_gray(110));
            }
            ui.add_space(12.0);
            ui.vertical_centered(|ui| label(ui, tr("The code refreshes automatically"), 12.5, MUTED()));
        });
    });
}

fn empty_state(ui: &mut egui::Ui, core: &Core) {
    // counting every message is slow on big histories: refresh every few seconds, not every frame
    thread_local! {
        static STATS: std::cell::RefCell<Option<(Instant, (i64, i64, i64))>> = const { std::cell::RefCell::new(None) };
    }
    let (chats, msgs, unread) = STATS.with_borrow_mut(|cache| match cache {
        Some((at, v)) if at.elapsed().as_secs() < 5 => *v,
        _ => {
            let (chats, msgs, _) = core.store.stats().unwrap_or_default();
            // unread chats, the same number as the Chats badge
            let v = (chats, msgs, core.store.unread_chats().unwrap_or(0));
            *cache = Some((Instant::now(), v));
            v
        }
    });
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() / 2.0 - 80.0).max(20.0));
        let (r, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
        logo(ui.painter(), r);
        ui.add_space(16.0);
        label(ui, tr("Select a chat"), 18.0, TEXT());
        ui.add_space(4.0);
        label(ui, &format!("{chats} {}  ·  {msgs} {}  ·  {unread} {}", tr("chats"), tr("messages"), tr("unread")), 14.0, MUTED());
        label(ui, tr("Ctrl K to search everything"), 12.5, MUTED());
    });
    // WhatsApp's footer line at the bottom of the empty pane.
    let r = ui.max_rect();
    bidi_text(ui.painter(), Pos2::new(r.center().x, r.bottom() - 36.0), Align2::CENTER_CENTER, tr("🔒 Your personal messages are end-to-end encrypted"), FontId::proportional(12.5), MUTED());
}

fn schedule_dialog() -> Dialog {
    let at = Local::now() + chrono::Duration::hours(1);
    Dialog::Schedule { date: at.format("%Y-%m-%d").to_string(), time: at.format("%H:%M").to_string() }
}

/// Room the menu arrow takes at the end of a chat row's second line.
const ROW_ARROW: f32 = 24.0;

/// Where `row_menu`'s arrow goes in a chat row.
fn chat_row_arrow(rect: Rect) -> Pos2 {
    let x = if he() { rect.left() + 28.0 } else { rect.right() - 28.0 };
    Pos2::new(x, rect.top() + 47.0)
}

#[allow(clippy::too_many_arguments)]
fn chat_row(ui: &mut egui::Ui, c: &Chat, who: &(String, Option<String>), selected: bool, typing: Option<&str>, draft: Option<&str>, h: f32, photo: Option<&egui::TextureHandle>, picked: Option<bool>, marks: (bool, Option<&str>), menu: bool) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
    // Named after the chat, not its place in the list: a menu you have open stays with its chat
    // when a new message moves the rows around.
    let resp = ui.interact(rect, uid(("chat_row", &c.jid, h as i32)), Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = ui.painter();
    let bg = rect.shrink2(Vec2::new(8.0, 2.0));
    if selected {
        p.rect_filled(bg, 10, RAISED());
    } else if resp.hovered() {
        p.rect_filled(bg, 10, HOVER());
    }
    // Everything is laid out left to right, then mirrored for Hebrew.
    let rtl = he();
    let mx = |x: f32| if rtl { rect.left() + rect.right() - x } else { x };
    let put = |g: Arc<Galley>, x: f32, y: f32, color: Color32| {
        let px = if rtl { mx(x) - g.size().x } else { x };
        p.galley(Pos2::new(px, y), g, color);
    };
    let r = 23.0;
    paint_avatar(p, Pos2::new(mx(rect.left() + 20.0 + r), rect.center().y), r, &c.name, &c.jid, photo);
    if let Some(on) = picked {
        let cb = Rect::from_center_size(Pos2::new(mx(rect.left() + 20.0 + 2.0 * r - 3.0), rect.center().y + r - 5.0), Vec2::splat(16.0));
        p.circle_filled(cb.center(), 9.0, SURFACE());
        if on {
            p.circle_filled(cb.center(), 8.0, ACCENT());
            paint_icon(p, Icon::Check, cb.shrink(3.0), ON_ACCENT());
        } else {
            p.circle_stroke(cb.center(), 7.5, Stroke::new(1.5, MUTED()));
        }
    }

    let left = rect.left() + 20.0 + 2.0 * r + 12.0;
    let right = rect.right() - 20.0;
    let top = rect.top() + 15.0;

    let time_color = if c.unread != 0 { ACCENT() } else { MUTED() };
    let tg = line_galley(p, &time_label(c.last_ts), FontId::proportional(12.0), time_color);
    let tw = tg.size().x;
    put(tg, right - tw, top + 2.0, time_color);

    let name_w = (right - tw - 10.0 - left).max(20.0);
    let (title, number) = who_galleys(p, who, 15.5, TEXT(), name_w);
    if let Some(n) = number {
        put(n.clone(), left + title.size().x + 8.0, top + (title.size().y - n.size().y) / 2.0 + 1.0, MUTED());
    }
    put(title, left, top, TEXT());

    // the menu arrow (`row_menu`) comes in from the side and pushes the badges over
    let mut badge_w = if menu && row_hot(ui, resp.id, rect) { ROW_ARROW } else { 0.0 };
    let line2 = top + 32.0;
    if c.unread > 0 {
        let txt = if c.unread > 99 { "99+".to_string() } else { c.unread.to_string() };
        let w = (12.0 + 7.0 * txt.len() as f32).max(20.0);
        let br = Rect::from_center_size(Pos2::new(mx(right - badge_w - w / 2.0), line2), Vec2::new(w, 20.0));
        p.rect_filled(br, 10, ACCENT());
        p.text(br.center(), Align2::CENTER_CENTER, txt, FontId::proportional(11.5), ON_ACCENT());
        badge_w += w + 8.0;
    } else if c.unread < 0 {
        p.circle_filled(Pos2::new(mx(right - badge_w - 8.0), line2), 7.0, ACCENT());
        badge_w += 24.0;
    }
    if marks.0 {
        let cpos = Pos2::new(mx(right - badge_w - 10.0), line2);
        p.circle_filled(cpos, 10.0, ACCENT());
        p.text(cpos, Align2::CENTER_CENTER, "@", FontId::proportional(12.5), ON_ACCENT());
        badge_w += 26.0;
    }
    if let Some(e) = marks.1 {
        p.text(Pos2::new(mx(right - badge_w - 10.0), line2), Align2::CENTER_CENTER, e, FontId::proportional(14.0), TEXT());
        badge_w += 26.0;
    }
    if c.pinned {
        paint_icon(p, Icon::Pin, Rect::from_center_size(Pos2::new(mx(right - badge_w - 6.0), line2), Vec2::splat(12.0)), MUTED());
        badge_w += 22.0;
    }
    if c.is_muted() {
        paint_icon(p, Icon::Mute, Rect::from_center_size(Pos2::new(mx(right - badge_w - 7.0), line2), Vec2::splat(13.0)), MUTED());
        badge_w += 22.0;
    }
    let (preview, pc) = match (typing, draft) {
        (Some(_), _) => (tr("typing…").to_string(), ACCENT()),
        (None, Some(d)) => (format!("{} {d}", tr("Draft:")), ACCENT()),
        (None, None) => (c.last_preview.clone(), MUTED()),
    };
    let mut left2 = left;
    if typing.is_none() && draft.is_none() && c.last_status > 0 {
        let tick = Rect::from_center_size(Pos2::new(mx(left + 9.0), line2), Vec2::new(18.0, 12.0));
        paint_ticks(p, tick, c.last_status, MUTED(), rtl);
        left2 += 22.0;
    }
    let pw = (right - left2 - badge_w).max(20.0);
    let prev = truncated(p, &preview, FontId::proportional(13.5), pc, pw);
    let y = line2 - prev.size().y / 2.0;
    put(prev, left2, y, pc);
    resp
}

/// One grey tick (sent), two grey ticks (delivered), two green ticks (read / played).
/// How many messages from `i` form a WhatsApp-style album: 4 or more photos
/// without captions from the same sender, each within 2 minutes of the one
/// before, not split by the unread divider. 0 when there's no album.
/// How the open chat is scrolled.
#[derive(Default)]
struct ChatScroll {
    /// Counts the chats opened, so each opening starts afresh.
    opened: u64,
    /// Opened, and not put in its place yet.
    fresh: bool,
    /// Where to put the list in the next frame.
    place: Option<f32>,
    /// Where it's going, until it's there.
    goal: Option<Goal>,
    tries: u8,
    /// A message near the top of the screen and how far down the list it was.
    anchor: Option<(String, f32)>,
    at_end: bool,
    /// Something was just sent from here: go down to it when it's in the list.
    follow: Option<Instant>,
    /// The store has older messages than those loaded.
    more: bool,
    /// Row heights by the row's first message, as last drawn.
    heights: HashMap<String, f32>,
}

/// Media whose data has to come from the phone.
#[derive(Default)]
struct Gaps {
    asked: HashSet<String>,
    /// The one waiting for the list to rest, and since when.
    at: Option<(String, Instant)>,
    last: Option<Instant>,
}

fn lacks_media(m: &Message) -> bool {
    m.raw.as_ref().is_none_or(|r| r.is_empty()) && !m.deleted && matches!(m.kind.as_str(), "image" | "video" | "gif" | "sticker" | "audio" | "document")
}

/// The first of `seen` without its data, and the message after it: the phone gives what's before one.
fn media_gap(msgs: &[Message], seen: impl Iterator<Item = usize>, asked: &HashSet<String>) -> Option<(usize, usize)> {
    seen.filter(|&i| msgs.get(i).is_some_and(|m| lacks_media(m) && !asked.contains(&m.id)))
        .find_map(|i| (i + 1..msgs.len()).find(|&n| msgs[n].kind != "system" && msgs[n].ts > 0).map(|n| (i, n)))
}

/// A place in the chat to go to, by message id.
enum Goal {
    End,
    Top(String),
    Middle(String),
}

/// Roughly how tall a message will be, for one that hasn't been drawn yet.
fn guess_height(m: &Message, max_w: f32, album: usize) -> f32 {
    if album > 0 {
        return 350.0;
    }
    let wide: usize = m.text.split('\n').map(|l| 1 + (l.chars().count() as f32 * 7.4 / max_w) as usize).sum();
    let text = (wide.min(40) * 20) as f32;
    let quote = if m.quoted_id.is_empty() { 0.0 } else { 52.0 };
    quote
        + match m.kind.as_str() {
            "system" => 34.0,
            "image" | "video" | "gif" => 290.0 + if m.text.is_empty() { 0.0 } else { text },
            "sticker" => 178.0,
            "audio" => 74.0,
            "document" => 90.0,
            "text" => 18.0 + text,
            _ => 100.0 + text,
        }
}

/// Which message is the first of the last `n` from others (notices like "X joined" don't count).
fn first_unread(msgs: &[Message], n: i64) -> Option<usize> {
    if n <= 0 {
        return None;
    }
    msgs.iter().enumerate().rev().filter(|(_, m)| !m.from_me && m.kind != "system").nth(n as usize - 1).map(|(i, _)| i)
}

fn album_run(msgs: &[Message], i: usize, first_unread: Option<usize>) -> usize {
    let photo = |m: &Message| m.kind == "image" && !m.deleted && m.text.trim().is_empty() && m.quoted_id.is_empty();
    let Some(m0) = msgs.get(i).filter(|m| photo(m)) else { return 0 };
    let mut n = 1;
    while let Some(m) = msgs.get(i + n) {
        let prev = &msgs[i + n - 1];
        if !photo(m) || m.from_me != m0.from_me || m.sender != m0.sender || m.ts - prev.ts > 120 || first_unread == Some(i + n) {
            break;
        }
        n += 1;
    }
    if n >= 4 { n } else { 0 }
}

fn paint_ticks(p: &Painter, r: Rect, status: i64, base: Color32, _rtl: bool) {
    if status <= 0 {
        // a small clock
        p.circle_stroke(r.center(), 5.0, Stroke::new(1.2, base));
        p.line_segment([r.center(), r.center() - Vec2::new(0.0, 3.0)], Stroke::new(1.2, base));
        p.line_segment([r.center(), r.center() + Vec2::new(2.5, 0.0)], Stroke::new(1.2, base));
        return;
    }
    let color = if status >= 3 { Color32::from_rgb(0x53, 0xBD, 0xEB) } else { base };
    let st = Stroke::new(1.5, color);
    let check = |dx: f32| {
        let a = Pos2::new(r.left() + dx, r.center().y);
        let b = Pos2::new(r.left() + dx + 3.5, r.bottom() - 2.0);
        let c = Pos2::new(r.left() + dx + 10.0, r.top() + 2.0);
        p.line_segment([a, b], st);
        p.line_segment([b, c], st);
    };
    if status == 1 {
        check(3.0);
    } else {
        check(1.0);
        check(6.0);
    }
}

/// The part of a long message around the words that were found.
fn snippet(text: &str, found: &str) -> String {
    let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let low = one.to_lowercase();
    let hit = found.to_lowercase();
    // lower-casing can change a text's length, so count characters, not bytes
    let at = if hit.is_empty() { None } else { low.find(&hit).map(|b| low[..b].chars().count()) };
    match at {
        Some(i) if i > 28 => format!("…{}", one.chars().skip(i - 18).take(200).collect::<String>()),
        _ => one.chars().take(200).collect(),
    }
}

fn search_row(ui: &mut egui::Ui, core: &Core, m: &Message, found: &str, on: bool) -> egui::Response {
    let w = ui.available_width() - 36.0;
    let back = ui.painter().add(egui::Shape::Noop);
    let resp = Frame::new()
        .inner_margin(Margin::symmetric(18, 8))
        .show(ui, |ui| {
            ui.set_width(w);
            ui.with_layout(col_layout(), |ui| {
                hrow(ui, |ui| {
                    who_label(ui, &chat_who(core, &m.chat_jid, &core.display_name(&m.chat_jid)), 14.0, TEXT(), w - 90.0, Sense::hover());
                    farrow(ui, |ui| label(ui, &time_label(m.ts), 12.0, MUTED()));
                });
                let who = if m.from_me {
                    format!("{}: ", tr("You"))
                } else if m.chat_jid.ends_with("@g.us") && !m.sender.is_empty() {
                    format!("{}: ", core.person(&m.sender).title())
                } else {
                    String::new()
                };
                let said = if m.kind == "system" { people::notice_text(core, &m.text) } else { m.text.clone() };
                let text = format!("{who}{}", snippet(&said, found));
                let g = truncated(ui.painter(), &text, FontId::proportional(13.0), MUTED(), w);
                ui.add(egui::Label::new(g));
            });
        })
        .response
        .interact(Sense::click());
    if on || resp.hovered() {
        ui.painter().set(back, egui::Shape::rect_filled(resp.rect.shrink2(Vec2::new(8.0, 0.0)), 10, if on { RAISED() } else { HOVER() }));
    }
    resp
}

/// The quoted message inside a reply bubble.
/// `text`: what was quoted, with names for the @numbers in it.
fn quote_block(ui: &mut egui::Ui, m: &Message, text: &str, w: f32, is_group: bool) -> egui::Response {
    let who = if m.quoted_sender.is_empty() {
        String::new()
    } else if m.quoted_sender.split('@').next() == m.sender.split('@').next() && !m.from_me {
        m.sender_name.clone()
    } else if is_group || !m.from_me {
        m.quoted_sender.clone()
    } else {
        String::new()
    };
    let who = if who.contains('@') { pretty_jid(&who) } else if who == "You" { tr("You").to_string() } else { who };
    let accent = color_for(&m.quoted_sender);
    Frame::new()
        .fill(Color32::from_black_alpha(45))
        .corner_radius(8)
        .inner_margin(Margin { left: if he() { 8 } else { 12 }, right: if he() { 12 } else { 8 }, top: 6, bottom: 6 })
        .show(ui, |ui| {
            ui.set_width(w - 20.0);
            ui.with_layout(col_layout(), |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                if !who.is_empty() {
                    let g = truncated(ui.painter(), &who, FontId::proportional(12.5), accent, w - 30.0);
                    ui.add(egui::Label::new(g));
                }
                let g = truncated(ui.painter(), text, FontId::proportional(13.0), MUTED(), w - 30.0);
                ui.add(egui::Label::new(g));
            });
            let r = ui.min_rect();
            let x = if he() { r.right() + 8.0 } else { r.left() - 8.0 };
            ui.painter().rect_filled(Rect::from_min_max(Pos2::new(x - 1.5, r.top() - 2.0), Pos2::new(x + 1.5, r.bottom() + 2.0)), 1, accent);
        })
        .response
        .interact(Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

enum DraftAction {
    Send,
    Edit,
    Discard,
}

fn draft_card(ui: &mut egui::Ui, d: &PendingSend) -> Option<DraftAction> {
    let mut out = None;
    Frame::new().fill(BG()).stroke(Stroke::new(1.0, LINE())).corner_radius(12).inner_margin(Margin::same(14)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.with_layout(col_layout(), |ui| {
            hrow(ui, |ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(15.0), Sense::hover());
                paint_icon(ui.painter(), Icon::Agent, r, MUTED());
                let text = format!("{} {} {}", d.agent, tr("wants to send to"), d.to_name);
                let g = truncated(ui.painter(), &text, FontId::proportional(13.0), MUTED(), ui.available_width());
                ui.add(egui::Label::new(g));
            });
            ui.add_space(4.0);
            para(ui, &d.text, 15.0, TEXT());
            ui.add_space(8.0);
            farrow(ui, |ui| {
                if primary_button(ui, tr("Approve & send")).clicked() {
                    out = Some(DraftAction::Send);
                }
                if btn(ui, tr("Edit")).clicked() {
                    out = Some(DraftAction::Edit);
                }
                if btn(ui, tr("Discard")).clicked() {
                    out = Some(DraftAction::Discard);
                }
            });
        });
    });
    out
}

fn mode_card(ui: &mut egui::Ui, title: &str, body: &str, on: bool) -> egui::Response {
    let resp = Frame::new()
        .fill(if on { RAISED() } else { SURFACE() })
        .stroke(Stroke::new(if on { 1.5 } else { 1.0 }, if on { ACCENT() } else { LINE() }))
        .corner_radius(12)
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(104.0);
            ui.with_layout(col_layout(), |ui| {
                hrow(ui, |ui| {
                    label(ui, title, 15.0, TEXT());
                    farrow(ui, |ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                        ui.painter().circle_stroke(r.center(), 7.0, Stroke::new(1.5, if on { ACCENT() } else { MUTED() }));
                        if on {
                            ui.painter().circle_filled(r.center(), 3.5, ACCENT());
                        }
                    });
                });
                ui.add_space(4.0);
                para(ui, body, 13.0, MUTED());
            });
        })
        .response
        .interact(Sense::click());
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    Frame::new()
        .fill(SURFACE())
        .stroke(Stroke::new(1.0, LINE()))
        .corner_radius(12)
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

fn section_title(ui: &mut egui::Ui, t: &str) {
    label(ui, t, 15.0, TEXT());
    ui.add_space(8.0);
}

fn section_label(ui: &mut egui::Ui, t: &str) {
    ui.add_space(8.0);
    Frame::new().inner_margin(Margin::symmetric(20, 4)).show(ui, |ui| {
        hrow(ui, |ui| label(ui, t, 11.5, MUTED()));
    });
}

fn list_link(ui: &mut egui::Ui, t: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 1.0)), 8, HOVER());
    }
    let g = line_galley(ui.painter(), t, FontId::proportional(13.5), MUTED());
    let x = if he() { rect.right() - 22.0 - g.size().x } else { rect.left() + 22.0 };
    ui.painter().galley(Pos2::new(x, rect.center().y - g.size().y / 2.0), g, MUTED());
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn chip(ui: &mut egui::Ui, text: &str, on: bool) -> egui::Response {
    let g = gal(ui, text, 13.0, if on { ON_ACCENT() } else { TEXT() });
    ui.add(egui::Button::new(g).fill(if on { ACCENT() } else { RAISED() }).corner_radius(14).min_size(Vec2::new(0.0, 28.0)))
}

fn kv(ui: &mut egui::Ui, k: &str, v: &str) {
    ui.horizontal(|ui| {
        ui.add_sized([56.0, 18.0], egui::Label::new(RichText::new(k).size(12.5).color(MUTED())));
        if ui.add(egui::Label::new(RichText::new(v).monospace().size(12.5)).sense(Sense::click())).tip(tr("Click to copy")).clicked() {
            ui.ctx().copy_text(v.to_string());
        }
    });
}

fn rail_button(ui: &mut egui::Ui, on: bool, icon: Icon, badge: Option<String>, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::click());
    let p = ui.painter();
    if on {
        p.rect_filled(rect, 12, RAISED());
    } else if resp.hovered() {
        p.rect_filled(rect, 12, HOVER());
    }
    paint_icon(p, icon, rect.shrink(12.0), if on { TEXT() } else { MUTED() });
    if let Some(b) = badge.as_deref().filter(|b| b.is_empty()) {
        let _ = b;
        // a dot: something new, no count
        p.circle_filled(Pos2::new(rect.right() - 8.0, rect.top() + 9.0), 5.0, ACCENT());
    } else if let Some(b) = badge {
        let b = if b.len() > 3 { "999+".to_string() } else { b };
        let w = (10.0 + 6.5 * b.len() as f32).max(18.0);
        let br = Rect::from_center_size(Pos2::new(rect.right() - 6.0, rect.top() + 8.0), Vec2::new(w, 18.0));
        p.rect_filled(br, 9, ACCENT());
        p.text(br.center(), Align2::CENTER_CENTER, b, FontId::proportional(10.5), ON_ACCENT());
    }
    resp.tip(tip)
}

/// An icon button that shows an on/off state (accent colour when on).
fn icon_toggle(ui: &mut egui::Ui, icon: Icon, on: bool, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
    if resp.hovered() {
        ui.painter().circle_filled(rect.center(), 16.0, RAISED());
    }
    paint_icon(ui.painter(), icon, rect.shrink(9.0), if on { ACCENT() } else { MUTED() });
    resp.tip(tip)
}

fn icon_button(ui: &mut egui::Ui, icon: Icon, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
    if resp.hovered() {
        ui.painter().circle_filled(rect.center(), 16.0, RAISED());
    }
    paint_icon(ui.painter(), icon, rect.shrink(9.0), MUTED());
    resp.tip(tip)
}

/// A button beside the message box: as tall as one line of it, so they line up.
fn composer_icon(ui: &mut egui::Ui, icon: Icon, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(34.0, 40.0), Sense::click());
    if resp.hovered() {
        ui.painter().circle_filled(rect.center(), 16.0, RAISED());
    }
    paint_icon(ui.painter(), icon, Rect::from_center_size(rect.center(), Vec2::splat(18.0)), if resp.hovered() { TEXT() } else { MUTED() });
    resp.tip(tip)
}

/// A menu line with an icon in front.
fn menu_icon(ui: &mut egui::Ui, icon: Icon, text: &str) -> egui::Response {
    let g = gal(ui, text, 14.0, TEXT());
    // in a menu the widest row sets the width, not the room there is
    let w = if ui.is_sizing_pass() || ui.layout().horizontal_justify() { ui.min_rect().width() } else { ui.available_width() };
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w.max(g.size().x + 52.0), 32.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 6, HOVER());
    }
    let x = if he() { r.right() - 19.0 } else { r.left() + 19.0 };
    paint_icon(ui.painter(), icon, Rect::from_center_size(Pos2::new(x, r.center().y), Vec2::splat(16.0)), MUTED());
    let gx = if he() { r.right() - 40.0 - g.size().x } else { r.left() + 40.0 };
    ui.painter().galley(Pos2::new(gx, r.center().y - g.size().y / 2.0), g, TEXT());
    resp
}

// ---------------------------------------------------------------- drawing

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Icon {
    Chat,
    Agent,
    Send,
    Pin,
    Gear,
    Dots,
    Clip,
    Smile,
    Close,
    Back,
    Play,
    Doc,
    Photo,
    Star,
    Mute,
    Check,
    Chevron,
    Search,
    Phone,
    Status,
    Channel,
    Community,
    NewChat,
    Archive,
    Down,
    Info,
    Sparkle,
    Bolt,
    Forward,
    Reply,
    Download,
    ZoomIn,
    ZoomOut,
    Rotate,
    Crop,
    Pen,
    Text,
    Undo,
    Plus,
    External,
    Mic,
    Pause,
    Trash,
    Key,
    Lock,
    Bell,
    Speaker,
    ArrowIn,
    ArrowOut,
    Globe,
    Keyboard,
    Link,
    Poll,
    Video,
    Screen,
    PersonAdd,
    Expand,
    Shrink,
    Flow,
    Note,
    Alarm,
    Clock,
    Tag,
    Boxes,
    Board,
    Copy,
    Branch,
    Hand,
    Web,
    Jump,
    Person,
    Ask,
    Options,
    Calendar,
    Bold,
    Italic,
    Strike,
    Code,
    List,
    ListNum,
    Quote,
    Timer,
    Run,
    Bookmark,
}

fn paint_icon(p: &Painter, icon: Icon, r: Rect, color: Color32) {
    // Arrows and send point the reading direction.
    let flip = he() && matches!(icon, Icon::Back | Icon::Forward | Icon::Reply | Icon::Undo | Icon::Jump | Icon::Send | Icon::List | Icon::ListNum | Icon::Poll);
    if let Some(lines) = icons::lines(icon) {
        // the drawings leave a margin on their 24 x 24 grid: use the whole rectangle
        let k = r.width() * 1.18 / 24.0;
        let s = Stroke::new((k * 2.0).clamp(1.4, 2.2), color);
        for (closed, pts) in lines {
            let pts: Vec<Pos2> = pts.iter().map(|(x, y)| r.center() + Vec2::new(if flip { 12.0 - x } else { x - 12.0 }, y - 12.0) * k).collect();
            p.add(if *closed { egui::Shape::closed_line(pts, s) } else { egui::Shape::line(pts, s) });
        }
        return;
    }
    let at = |x: f32, y: f32| Pos2::new(r.left() + if flip { 1.0 - x } else { x } * r.width(), r.top() + y * r.height());
    match icon {
        Icon::Send => {
            // two halves, because the shape has a notch and the painter fills convex shapes
            for y in [0.08, 0.92] {
                p.add(egui::Shape::convex_polygon(vec![at(0.1, y), at(0.96, 0.5), at(0.26, 0.5)], color, Stroke::NONE));
            }
        }
        Icon::Dots => {
            for y in [0.18, 0.5, 0.82] {
                p.circle_filled(at(0.5, y), r.width() * 0.09, color);
            }
        }
        Icon::Play => {
            p.add(egui::Shape::convex_polygon(vec![at(0.2, 0.1), at(0.9, 0.5), at(0.2, 0.9)], color, Stroke::NONE));
        }
        Icon::Pause => {
            for x in [0.32, 0.68] {
                p.rect_filled(Rect::from_center_size(at(x, 0.5), Vec2::new(r.width() * 0.17, r.height() * 0.72)), 1, color);
            }
        }
        Icon::Mic => avui::paint_mic(p, r, color),
        _ => {}
    }
}

fn last_seen_label(ts: i64) -> String {
    let Some(t) = Local.timestamp_opt(ts, 0).single() else { return String::new() };
    let now = Local::now();
    if t.date_naive() == now.date_naive() {
        format!("{} {}", tr("today at"), t.format("%H:%M"))
    } else if (now.date_naive() - t.date_naive()).num_days() == 1 {
        format!("{} {}", tr("yesterday at"), t.format("%H:%M"))
    } else {
        t.format("%d/%m/%Y %H:%M").to_string()
    }
}

/// Kestrel's logo, drawn for exactly this many pixels so that it's sharp at every size.
fn logo(p: &Painter, r: Rect) {
    let ppp = p.ctx().pixels_per_point();
    let n = (r.width() * ppp).round().max(1.0) as usize;
    let key = uid(("logo", n));
    let kept = p.ctx().data(|d| d.get_temp::<egui::TextureHandle>(key));
    let t = kept.unwrap_or_else(|| {
        let img = egui::ColorImage::from_rgba_unmultiplied([n, n], &crate::shell::mark(n));
        let t = p.ctx().load_texture(format!("logo{n}"), img, egui::TextureOptions::LINEAR);
        p.ctx().data_mut(|d| d.insert_temp(key, t.clone()));
        t
    });
    let at = Pos2::new((r.min.x * ppp).round() / ppp, (r.min.y * ppp).round() / ppp);
    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    p.image(t.id(), Rect::from_min_size(at, Vec2::splat(n as f32 / ppp)), uv, Color32::WHITE);
}

fn paint_avatar(p: &Painter, center: Pos2, r: f32, name: &str, jid: &str, photo: Option<&egui::TextureHandle>) {
    if let Some(t) = photo {
        let rect = Rect::from_center_size(center, Vec2::splat(2.0 * r));
        p.add(egui::Shape::Rect(
            egui::epaint::RectShape::filled(rect, CornerRadius::same(r.min(127.0) as u8), Color32::WHITE)
                .with_texture(t.id(), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))),
        ));
        return;
    }
    p.circle_filled(center, r, color_for(jid));
    let unknown = name == "Unknown contact" || !name.chars().any(|c| c.is_alphabetic()) || name == "Group";
    let take = if jid.ends_with("@g.us") { 1 } else { 2 };
    let initials: String = if unknown {
        String::new()
    } else {
        name.split_whitespace().filter_map(|w| w.chars().find(|c| c.is_alphanumeric())).take(take).collect()
    };
    if initials.is_empty() {
        // Simple person silhouette for unnamed contacts.
        let ink = Color32::from_rgb(0x12, 0x14, 0x16);
        p.circle_filled(center - Vec2::new(0.0, r * 0.22), r * 0.26, ink);
        p.circle_filled(center + Vec2::new(0.0, r * 0.62), r * 0.5, ink);
        return;
    }
    let g = line_galley(p, &initials.to_uppercase(), FontId::proportional(r * 0.72), Color32::from_rgb(0x12, 0x14, 0x16));
    p.galley(center - g.size() / 2.0, g, Color32::from_rgb(0x12, 0x14, 0x16));
}

/// Muted, evenly light avatar tones: they tell people apart without shouting.
fn color_for(s: &str) -> Color32 {
    let h = s.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ u32::from(b));
    const PALETTE: [Color32; 6] = [
        Color32::from_rgb(0x8F, 0xB8, 0xA6),
        Color32::from_rgb(0x9F, 0xB2, 0xCC),
        Color32::from_rgb(0xC9, 0xB0, 0x95),
        Color32::from_rgb(0xB8, 0xA5, 0xC7),
        Color32::from_rgb(0xC4, 0xA4, 0xA4),
        Color32::from_rgb(0xA9, 0xBE, 0x93),
    ];
    PALETTE[(h % PALETTE.len() as u32) as usize]
}

// ---------------------------------------------------------------- time & ids

/// Replace "@972501234567" with "@Name" where we know the name.
fn mention_names(core: &Core, text: &str) -> String {
    if !text.contains('@') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('@') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.len() >= 7 {
            // display_name falls back to the bare number when it knows no name
            let unknown = |n: &str| n.starts_with('+') || n == "Unknown contact" || n == digits;
            let name = core.display_name(&format!("{digits}@s.whatsapp.net"));
            // a private (LID) id: we may know whose it is
            let who = core.canon(&format!("{digits}@lid"));
            let name = if unknown(&name) { core.display_name(&who) } else { name };
            let number = who.strip_suffix("@s.whatsapp.net").unwrap_or(&digits);
            let unknown = |n: &str| unknown(n) || n == number;
            // Each mention is isolated so it keeps its own direction inside the
            // other language (and so the bubble can colour it and make it clickable).
            if !unknown(&name) {
                out.push_str(&format!("\u{2068}@{name}\u{2069}"));
            } else if number.len() <= 13 {
                out.push_str(&format!("\u{2066}@{}\u{2069}", text::phone_format(number)));
            } else {
                // a private (LID) id, not a phone number
                out.push_str(&format!("\u{2066}@{digits}\u{2069}"));
            }
            rest = &after[digits.len()..];
        } else {
            out.push('@');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn pretty_jid(jid: &str) -> String {
    let user = jid.split('@').next().unwrap_or(jid);
    if jid.ends_with("@s.whatsapp.net") { text::phone_display(user.split(':').next().unwrap_or(user)) } else { String::new() }
}

fn clock(ts: i64) -> String {
    Local.timestamp_opt(ts, 0).single().map(|d| d.format("%H:%M").to_string()).unwrap_or_default()
}

fn weekday(d: chrono::Weekday) -> &'static str {
    use chrono::Weekday::*;
    let en = match d {
        Mon => "Monday",
        Tue => "Tuesday",
        Wed => "Wednesday",
        Thu => "Thursday",
        Fri => "Friday",
        Sat => "Saturday",
        Sun => "Sunday",
    };
    tr(en)
}

fn full_time(ts: i64) -> String {
    Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|d| format!("{} {}", weekday(d.weekday()), d.format("%d/%m/%Y %H:%M")))
        .unwrap_or_default()
}

/// Debug builds: pin a scroll area at the offset in env var `name` (offscreen shots).
fn dev_scroll_env(name: &str) -> Option<f32> {
    if !cfg!(debug_assertions) {
        return None;
    }
    std::env::var(name).ok()?.parse().ok()
}

/// `Painter::text`, but Hebrew-safe: the text goes through the bidi-aware galley.
fn bidi_text(p: &Painter, pos: Pos2, align: Align2, text: &str, font: FontId, color: Color32) -> Rect {
    let g = line_galley(p, text, font, color);
    let r = align.anchor_size(pos, g.size());
    p.galley(r.min, g, color);
    r
}

fn time_label(ts: i64) -> String {
    if ts <= 0 {
        return String::new();
    }
    let Some(d) = Local.timestamp_opt(ts, 0).single() else { return String::new() };
    let now = Local::now();
    match (now.date_naive() - d.date_naive()).num_days() {
        0 => d.format("%H:%M").to_string(),
        1 => tr("Yesterday").into(),
        2..=6 => weekday(d.weekday()).into(),
        _ if d.year() == now.year() => d.format("%d/%m").to_string(),
        _ => d.format("%d/%m/%y").to_string(),
    }
}

fn day_label(ts: i64) -> String {
    let Some(d) = Local.timestamp_opt(ts, 0).single() else { return String::new() };
    match (Local::now().date_naive() - d.date_naive()).num_days() {
        0 => tr("Today").into(),
        1 => tr("Yesterday").into(),
        2..=6 => weekday(d.weekday()).into(),
        _ => format!("{}, {}", weekday(d.weekday()), d.format("%d/%m/%Y")),
    }
}

// ---------------------------------------------------------------- style

/// A text font. On a screen at 100% a stroke is about one pixel wide: "sharp" puts each on a pixel
/// of its own, instead of spreading it over two at half strength.
fn text_face(bytes: Vec<u8>) -> Arc<egui::FontData> {
    use egui::epaint::text::HintingTarget;
    let hinting_target = if SHARP.load(std::sync::atomic::Ordering::Relaxed) { HintingTarget::Mono } else { HintingTarget::default() };
    Arc::new(egui::FontData::from_owned(bytes).tweak(egui::FontTweak { hinting_target, ..Default::default() }))
}

pub fn setup_style(ctx: &egui::Context) {
    // Segoe UI first: native Windows look, and it covers Hebrew and Arabic.
    let mut fonts = egui::FontDefinitions::default();
    let mut loaded = Vec::new();
    for (key, file) in [("segoe", "segoeui.ttf"), ("segoe_sym", "seguisym.ttf"), ("segoe_emoji", "seguiemj.ttf")] {
        if let Ok(bytes) = std::fs::read(std::path::Path::new("C:\\Windows\\Fonts").join(file)) {
            fonts.font_data.insert(key.to_owned(), if key == "segoe" { text_face(bytes) } else { Arc::new(egui::FontData::from_owned(bytes)) });
            loaded.push(key.to_owned());
        }
    }
    if let Some(prop) = fonts.families.get_mut(&FontFamily::Proportional) {
        for k in &loaded {
            // Color emoji (Segoe UI Emoji) right after the text font, ahead of egui's
            // built-in monochrome emoji font, so emoji show in full color.
            match k.as_str() {
                "segoe" => prop.insert(0, k.clone()),
                "segoe_emoji" => prop.insert(1.min(prop.len()), k.clone()),
                _ => prop.push(k.clone()),
            }
        }
    }
    if let Some(mono) = fonts.families.get_mut(&FontFamily::Monospace) {
        mono.extend(loaded.iter().cloned());
    }
    // Bold and italic faces for *formatting* in messages.
    for (key, file, fam) in [("segoe_b", "segoeuib.ttf", "bold"), ("segoe_i", "segoeuii.ttf", "italic")] {
        let mut list = Vec::new();
        if let Ok(bytes) = std::fs::read(std::path::Path::new("C:\\Windows\\Fonts").join(file)) {
            fonts.font_data.insert(key.to_owned(), text_face(bytes));
            list.push(key.to_owned());
        }
        list.extend(loaded.iter().filter(|k| *k != "segoe").cloned());
        list.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
        fonts.families.insert(FontFamily::Name(fam.into()), list);
    }
    ctx.set_fonts(fonts);
    setup_visuals(ctx);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 6.0);
        s.spacing.button_padding = Vec2::new(12.0, 6.0);
        s.spacing.interact_size.y = 30.0;
    });
}

/// Colours for the current theme (called again when the theme changes).
fn setup_visuals(ctx: &egui::Context) {
    // A notch of the wheel moves as far as in a browser, by Windows' own "lines at a time" setting.
    // (egui's default is less than half of that.)
    let lines = crate::shell::wheel_lines();
    ctx.options_mut(|o| {
        o.input_options.line_scroll_speed = 100.0 * lines / 3.0;
        // Finding a place in a chat takes a few tries, none of which should be seen.
        o.max_passes = std::num::NonZeroUsize::new(5).unwrap();
    });
    let theme = if light() { egui::Theme::Light } else { egui::Theme::Dark };
    ctx.set_theme(if light() { egui::ThemePreference::Light } else { egui::ThemePreference::Dark });
    let mut v = if light() { egui::Visuals::light() } else { egui::Visuals::dark() };
    v.text_options.subpixel_binning = !SHARP.load(std::sync::atomic::Ordering::Relaxed);
    v.panel_fill = SURFACE();
    v.window_fill = SURFACE();
    v.extreme_bg_color = RAISED();
    v.faint_bg_color = SURFACE();
    v.override_text_color = Some(TEXT());
    v.selection.bg_fill = ACCENT().gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, ACCENT());
    v.hyperlink_color = ACCENT();
    v.text_cursor.stroke = Stroke::new(2.0, ACCENT());
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(8);
        w.bg_stroke = Stroke::NONE;
    }
    v.widgets.inactive.weak_bg_fill = RAISED();
    v.widgets.inactive.bg_fill = RAISED();
    v.widgets.hovered.weak_bg_fill = LINE();
    v.widgets.active.weak_bg_fill = if light() { Color32::from_rgb(0xD0, 0xD4, 0xD9) } else { Color32::from_rgb(0x33, 0x37, 0x3C) };
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE());
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT());
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.fg_stroke.color = TEXT();
    }
    ctx.set_visuals_of(theme, v);
}

#[derive(Default)]
struct NotifState {
    seen: std::collections::HashSet<String>,
    per_chat: HashMap<String, Instant>,
    recent: Vec<Instant>,
    away_msgs: usize,
    away_chats: std::collections::HashSet<String>,
}

fn show_toast(title: String, body: String, sound: bool) {
    if cfg!(debug_assertions) && std::env::var_os("KESTREL_SHOT").is_some() {
        eprintln!("notification: {title}");
        return;
    }
    std::thread::spawn(move || {
        let mut n = notify_rust::Notification::new();
        n.appname("Kestrel").summary(&title).body(&body.chars().take(200).collect::<String>());
        if sound {
            n.sound_name("Default");
        }
        let _ = n.show();
    });
}

/// Seconds since the last keyboard or mouse input anywhere on the PC.
#[cfg(windows)]
pub(crate) fn idle_secs() -> u64 {
    #[repr(C)]
    struct LastInputInfo {
        cb_size: u32,
        dw_time: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetLastInputInfo(plii: *mut LastInputInfo) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetTickCount() -> u32;
    }
    let mut info = LastInputInfo { cb_size: std::mem::size_of::<LastInputInfo>() as u32, dw_time: 0 };
    // SAFETY: plain Win32 calls with a correctly sized struct.
    unsafe {
        if GetLastInputInfo(&mut info) == 0 {
            return 0;
        }
        (GetTickCount().wrapping_sub(info.dw_time) / 1000) as u64
    }
}

#[cfg(not(windows))]
pub(crate) fn idle_secs() -> u64 {
    0
}

/// Writes a pasted clipboard image to `<data>/outgoing/pasted-<time>.png`.
fn save_pasted(data_dir: &std::path::Path, img: &egui::ColorImage) -> anyhow::Result<std::path::PathBuf> {
    let dir = data_dir.join("outgoing");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("pasted-{}.png", Local::now().format("%Y%m%d-%H%M%S-%3f")));
    let [w, h] = img.resolution();
    let bytes: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
    let buf = image::RgbaImage::from_raw(w as u32, h as u32, bytes).ok_or_else(|| anyhow::anyhow!("bad clipboard image"))?;
    buf.save_with_format(&path, image::ImageFormat::Png)?;
    Ok(path)
}
