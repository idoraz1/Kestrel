//! A chat in its own window (right-click a chat → "Open in new window", or double-click it).
//!
//! Every such window is a small `KestrelApp` of its own over the same core, showing only the
//! conversation, its side panel and dialogs. The main window keeps what there should be one of:
//! notifications, ringing, calls, the chat list and settings.

use super::*;
use egui::{ViewportBuilder, ViewportCommand, ViewportId};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct ChatWindow {
    id: ViewportId,
    jid: String,
    title: String,
    app: Arc<Mutex<KestrelApp>>,
    closed: Arc<AtomicBool>,
    /// Where it opens; cascades so several windows don't cover each other.
    at: Option<Pos2>,
}

impl ChatWindow {
    pub(super) fn is(&self, jid: &str) -> bool {
        self.jid == jid
    }
}

/// The call's own window: also a small app over the same core. It redraws at the video's speed
/// while the main window, with all your chats, doesn't have to.
pub(super) struct CallWindow {
    id: ViewportId,
    of: std::time::Instant,
    title: String,
    app: Arc<Mutex<KestrelApp>>,
    closed: Arc<AtomicBool>,
    size: Vec2,
    at: Option<Pos2>,
}

/// What a chat window hands to the main one.
pub(super) enum ToMain {
    /// The call window was put away; the call goes on in the strip.
    FoldCall,
    /// Open another chat.
    Chat(String),
    /// Show another part of Kestrel.
    Show { view: View, section: u8, rule: Option<crate::automation::Rule> },
    /// The window closed with this text still unsent, or with a message picked to answer.
    Draft(String, String, Option<Box<Message>>),
    /// Show this message of another chat.
    Message(String, String),
    /// "Reply privately": answer this message in that person's chat.
    Answer(String, Box<Message>),
}

static TO_MAIN: Mutex<Vec<ToMain>> = Mutex::new(Vec::new());
/// Chats open in their own window, and whether that window has the keyboard.
static OPEN: Mutex<Vec<(String, bool)>> = Mutex::new(Vec::new());

/// You're looking at this chat in its own window: no notification, and it counts as read.
pub(super) fn watching(jid: &str) -> bool {
    OPEN.lock().is_ok_and(|o| o.iter().any(|(j, f)| j == jid && *f))
}

fn note(jid: &str, state: Option<bool>) {
    if let Ok(mut o) = OPEN.lock() {
        o.retain(|(j, _)| j != jid);
        if let Some(f) = state {
            o.push((jid.to_string(), f));
        }
    }
}

impl KestrelApp {
    /// Hand something to the main window and bring it forward.
    pub(super) fn to_main(&self, what: ToMain) {
        let front = !matches!(what, ToMain::Draft(..));
        if let Ok(mut q) = TO_MAIN.lock() {
            q.push(what);
        }
        if front {
            self.egui_ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Minimized(false));
            self.egui_ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus);
        }
        self.egui_ctx.request_repaint_of(ViewportId::ROOT);
    }

    pub(super) fn keep_all_notes(&mut self) {
        self.keep_note();
        for w in &self.windows {
            if let Ok(mut a) = w.app.lock() {
                a.keep_note();
            }
        }
    }

    /// Open a chat in its own window, or bring that window forward.
    pub(super) fn open_window(&mut self, jid: &str) {
        self.open_window_with(jid, None);
    }

    /// `answer`: a message from another chat to answer there.
    pub(super) fn open_window_with(&mut self, jid: &str, answer: Option<Message>) {
        if self.solo.is_some() || chanui::is_channel(jid) {
            return;
        }
        if let Some(w) = self.windows.iter().find(|w| w.jid == jid) {
            self.egui_ctx.send_viewport_cmd_to(w.id, ViewportCommand::Minimized(false));
            self.egui_ctx.send_viewport_cmd_to(w.id, ViewportCommand::Focus);
            // a search result: scroll that window to it
            if let (Some(m), Ok(mut app)) = (self.jump_to.take(), w.app.lock()) {
                app.jump_to = Some(m);
            }
            if let (Some(q), Ok(mut app)) = (answer, w.app.lock()) {
                app.reply_to = Some(q);
            }
            self.egui_ctx.request_repaint_of(w.id);
            return;
        }
        // One place to write: the chat moves out of the main window, draft and all.
        if self.selected.as_deref() == Some(jid) {
            self.close_chat();
        }
        let (draft, reply) = (self.drafts.remove(jid), self.replies.remove(jid));
        self.window_count += 1;
        let n = self.window_count;
        let id = ViewportId::from_hash_of(("chat-window", n));
        let mut app = KestrelApp::build(self.egui_ctx.clone(), self.core.clone(), n, id);
        app.solo = Some(jid.to_string());
        app.groups = self.groups.clone();
        app.presence = self.presence.clone();
        app.more.lists = self.more.lists.clone();
        app.chats = self.core.store.get_chat(jid).ok().flatten().into_iter().collect();
        app.open_chat(jid.to_string());
        app.composer = draft.unwrap_or_default();
        app.reply_to = answer.or(reply);
        let at = self.egui_ctx.input(|i| i.viewport().outer_rect).map(|r| r.min + Vec2::splat(60.0 + 30.0 * (self.windows.len() % 8) as f32));
        note(jid, Some(false));
        self.windows.push(ChatWindow { id, jid: jid.to_string(), title: self.core.display_name(jid), app: Arc::new(Mutex::new(app)), closed: Default::default(), at });
        self.egui_ctx.request_repaint();
    }

    /// Main window, every frame: keep the chat windows open and take what they hand over.
    pub(super) fn windows_tick(&mut self, ctx: &egui::Context) {
        let asks = TO_MAIN.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
        for a in asks {
            match a {
                ToMain::Chat(j) => {
                    self.view = View::Chats;
                    self.open_chat(j);
                }
                ToMain::FoldCall => self.call_ui.full = Some(false),
                ToMain::Show { view, section, rule } => {
                    self.view = view;
                    self.set_sec = section;
                    if rule.is_some() {
                        self.ai.rule_edit = rule;
                    }
                }
                ToMain::Draft(j, text, reply) => {
                    if let Some(q) = reply {
                        self.replies.insert(j.clone(), *q);
                    }
                    if !text.trim().is_empty() {
                        self.drafts.insert(j, text);
                    }
                }
                ToMain::Message(j, id) => {
                    self.view = View::Chats;
                    self.go_to(j, id);
                }
                ToMain::Answer(j, q) => {
                    self.view = View::Chats;
                    self.answer_in(j, *q);
                }
            }
        }
        self.windows.retain(|w| {
            let open = !w.closed.load(Ordering::Relaxed);
            if !open {
                note(&w.jid, None);
            }
            open
        });
        self.call_window_tick(ctx);
        // Locked: the windows go away and come back as they were.
        if self.more.locked {
            return;
        }
        for w in &mut self.windows {
            let mut b = ViewportBuilder::default().with_icon(crate::shell::window_icon()).with_title(w.title.clone()).with_inner_size([560.0, 720.0]).with_min_inner_size([420.0, 380.0]);
            if let Some(p) = w.at {
                b = b.with_position(p);
            }
            // Dev-only screenshot mode: off the screen, never in front.
            if cfg!(debug_assertions) && std::env::var_os("KESTREL_SHOT").is_some() {
                b = b.with_active(false).with_position([-3000.0, 40.0]).with_taskbar(false);
            }
            let (app, closed) = (w.app.clone(), w.closed.clone());
            ctx.show_viewport_deferred(w.id, b, move |ui, _| {
                let Ok(mut app) = app.lock() else { return };
                app.solo_ui(ui);
                if ui.ctx().input(|i| i.viewport().close_requested()) || app.selected.is_none() {
                    app.leave_window();
                    if !closed.swap(true, Ordering::Relaxed) {
                        ui.ctx().request_repaint_of(ViewportId::ROOT);
                    }
                }
            });
        }
    }

    /// Main window, every frame: open, keep or close the call's window.
    fn call_window_tick(&mut self, ctx: &egui::Context) {
        self.call_tick();
        callui::LOCKED.store(self.more.locked, Ordering::Relaxed);
        // Its X hangs up: a microphone and camera must not stay on behind a closed window.
        if self.call_win.as_ref().is_some_and(|w| w.closed.load(Ordering::Relaxed)) {
            self.call_ui.full = Some(false);
        }
        let Some(call) = crate::calls::active().filter(|c| self.call_is_full(c)) else {
            if self.call_win.take().is_some() {
                crate::calls::set_window(None);
            }
            return;
        };
        if self.call_win.as_ref().is_none_or(|w| w.of != call.started) {
            self.window_count += 1;
            let n = self.window_count;
            let id = ViewportId::from_hash_of(("call-window", n));
            let mut app = KestrelApp::build(self.egui_ctx.clone(), self.core.clone(), n, id);
            // nothing of the chat windows' or main window's own jobs
            app.solo = Some(String::new());
            app.groups = self.groups.clone();
            app.call_ui.devices = self.call_ui.devices.clone();
            let big = call.is_group() || call.link.is_some() || call.video.load(Ordering::Relaxed);
            let size = if big { Vec2::new(940.0, 640.0) } else { Vec2::new(460.0, 560.0) };
            // over the main window's upper corner, so your chats stay in sight
            let at = ctx.input(|i| i.viewport().outer_rect).map(|r| Pos2::new((r.right() - size.x - 40.0).max(r.left() + 40.0), r.top() + 80.0));
            let title = if call.jid.is_empty() { tr("Call").to_string() } else { self.core.display_name(&call.jid) };
            self.call_win = Some(CallWindow { id, of: call.started, title, app: Arc::new(Mutex::new(app)), closed: Default::default(), size, at });
            crate::calls::set_ui(ctx);
            crate::calls::set_window(Some(id));
        }
        let Some(w) = &self.call_win else { return };
        let mut b = ViewportBuilder::default().with_icon(crate::shell::window_icon()).with_title(format!("{} · Kestrel", w.title)).with_inner_size(w.size).with_min_inner_size([300.0, 220.0]);
        b = b.with_window_level(if self.core.cfg().call_on_top { egui::WindowLevel::AlwaysOnTop } else { egui::WindowLevel::Normal });
        if let Some(p) = w.at {
            b = b.with_position(p);
        }
        // Dev-only screenshot mode: off the screen, never in front.
        if cfg!(debug_assertions) && std::env::var_os("KESTREL_SHOT").is_some() {
            if let Some((x, y)) = std::env::var("KESTREL_CALL_SIZE").ok().and_then(|v| v.split_once('x').map(|(a, b)| (a.parse().unwrap_or(940.0), b.parse().unwrap_or(640.0)))) {
                b = b.with_inner_size([x, y]);
            }
            b = b.with_active(false).with_position([-3000.0, 40.0]).with_taskbar(false).with_window_level(egui::WindowLevel::Normal);
        }
        let (app, closed) = (w.app.clone(), w.closed.clone());
        ctx.show_viewport_deferred(w.id, b, move |ui, _| {
            let Ok(mut app) = app.lock() else { return };
            app.call_window_ui(ui);
            if ui.ctx().input(|i| i.viewport().close_requested()) && !closed.swap(true, Ordering::Relaxed) {
                app.core.rt.spawn(crate::calls::hang_up_current());
                ui.ctx().request_repaint_of(ViewportId::ROOT);
            }
            if crate::calls::active().is_none() {
                ui.ctx().request_repaint_of(ViewportId::ROOT);
            }
            if cfg!(debug_assertions) && std::env::var_os("KESTREL_SHOT").is_some() && std::env::var_os("KESTREL_CALL_MAIN").is_none() {
                app.frames += 1;
                app.shoot(ui);
            }
        });
    }

    /// Bring the call window forward (it may be behind others or minimised).
    pub(super) fn call_window_front(&self) {
        if let Some(w) = &self.call_win {
            self.egui_ctx.send_viewport_cmd_to(w.id, ViewportCommand::Minimized(false));
            self.egui_ctx.send_viewport_cmd_to(w.id, ViewportCommand::Focus);
        }
    }

    /// The window is closing: stop sound and recording, and keep unsent text.
    fn leave_window(&mut self) {
        self.av.audio = None;
        self.av.video = None;
        self.cancel_recording();
        self.camera = None;
        self.keep_note();
        if let Some((jid, text, reply)) = self.put_down() {
            if !text.is_empty() || reply.is_some() {
                self.to_main(ToMain::Draft(jid, text, reply.map(Box::new)));
            }
        }
    }

    /// One frame of a chat window.
    pub(super) fn solo_ui(&mut self, ui: &mut egui::Ui) {
        let Some(jid) = self.solo.clone() else { return };
        self.frame_start(ui);
        note(&jid, Some(self.focused));
        self.media.pump(ui.ctx());
        self.audio_tick(ui.ctx());
        self.drain_events();
        self.lists_tick();
        self.refresh();
        self.shortcuts(ui);
        self.conversation(ui);
        self.dialogs(ui);
        self.forward_dialog(ui);
        self.confirm_dialog(ui);
        self.image_viewer(ui);
        self.pdf_viewer(ui);
        self.camera_view(ui);
        self.toast_overlay(ui);
        if cfg!(debug_assertions) && self.window > 0 && std::env::var_os("KESTREL_SHOT").is_some() {
            self.frames += 1;
            self.shoot(ui);
        }
        // "Set up a rule", "Settings"…: those live in the main window
        if self.view != View::Chats {
            let view = std::mem::replace(&mut self.view, View::Chats);
            let rule = self.ai.rule_edit.take();
            self.to_main(ToMain::Show { view, section: self.set_sec, rule });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chat window's state is drawn from egui's window callback, which has to be `Send`.
    #[test]
    fn chat_windows_can_live_in_their_own_viewport() {
        fn is_send<T: Send>() {}
        is_send::<KestrelApp>();
    }

    #[test]
    fn a_focused_chat_window_silences_its_chat() {
        note("a@s.whatsapp.net", Some(false));
        assert!(!watching("a@s.whatsapp.net"));
        note("a@s.whatsapp.net", Some(true));
        assert!(watching("a@s.whatsapp.net") && !watching("b@s.whatsapp.net"));
        note("a@s.whatsapp.net", None);
        assert!(!watching("a@s.whatsapp.net"));
    }

    #[test]
    fn widget_ids_differ_between_windows() {
        let main = uid("composer");
        WINDOW.set(3);
        let other = uid("composer");
        WINDOW.set(0);
        assert_ne!(main, other);
        assert_eq!(main, uid("composer"));
    }
}
