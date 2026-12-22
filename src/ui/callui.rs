//! Calls on screen: the call buttons in a chat's header, the incoming-call card, the call's own
//! window (pictures, people and controls) and the strip in the main window, which stays there for
//! the whole call so you can read and write chats meanwhile.

use super::extra::text_field;
use super::moreui::MoreDialog;
use super::*;
use crate::calls::{self, Active, Person};
use crate::video::{self, CameraInfo, Live, ScreenTarget};
use std::sync::atomic::Ordering;

const DECLINE: Color32 = Color32::from_rgb(0xEA, 0x00, 0x38);
/// The app is locked with its password; a call's window stays, without your contacts.
pub(super) static LOCKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The call view is dark in both themes, like WhatsApp's.
const STAGE: Color32 = Color32::from_rgb(0x0B, 0x14, 0x1A);
const TILE: Color32 = Color32::from_rgb(0x1F, 0x2C, 0x33);
const BUTTON: Color32 = Color32::from_rgb(0x2A, 0x39, 0x42);
const ON_STAGE: Color32 = Color32::WHITE;
const DIM: Color32 = Color32::from_rgb(0x9A, 0xA6, 0xAC);
const REACTIONS: [&str; 6] = ["👍", "❤️", "😂", "😮", "😢", "🙏"];

#[derive(Default)]
pub(super) struct CallUi {
    /// Its own window or only the strip, once the user picked one for this call.
    pub(super) full: Option<bool>,
    of: Option<Instant>,
    query: String,
    /// The newest picture of each person, as a texture.
    pics: HashMap<String, (u64, egui::TextureHandle)>,
    screens: Vec<ScreenTarget>,
    pub(super) devices: Option<Devices>,
    /// Which device list is unfolded (camera, microphone, speakers).
    dev_open: Option<u8>,
    /// The mouse was last seen moving over the call (small windows hide the controls).
    moved: Option<Instant>,
}

/// Cameras, microphones and speakers, as (id, name).
#[derive(Clone, Default)]
pub(super) struct Devices {
    cams: Vec<CameraInfo>,
    mics: Vec<(String, String)>,
    speakers: Vec<(String, String)>,
}

/// What a click in the call view asks for.
enum Do {
    Hang,
    Mute(bool),
    Camera(bool),
    Share(ScreenTarget),
    StopShare,
    Hand(bool),
    React(&'static str),
    Add(String),
    Waiting(String, bool),
    IgnoreVideo,
    Fold,
    Unfold,
    Chat,
    Dismiss,
    /// Keep the call window above other windows.
    OnTop(bool),
}

impl KestrelApp {
    /// Header buttons: video and voice call.
    pub(super) fn call_button(&mut self, ui: &mut egui::Ui, jid: &str) {
        if jid.ends_with("@newsletter") || jid.ends_with("@broadcast") {
            return;
        }
        let busy = calls::active().is_some();
        for (icon, tip, with_video) in [(Icon::Phone, tr("Voice call"), false), (Icon::Video, tr("Video call"), true)] {
            if ui.add_enabled_ui(!busy, |ui| icon_button(ui, icon, tip)).inner.clicked() {
                self.start_call(jid, with_video);
            }
        }
    }

    /// Call someone. In a group you first see who will ring.
    pub(super) fn start_call(&mut self, jid: &str, with_video: bool) {
        if jid.ends_with("@g.us") {
            self.load_group(jid, false);
            self.dialog = Some(Dialog::More(MoreDialog::GroupCall { group: Some(jid.to_string()), video: with_video, picked: None, query: String::new() }));
            return;
        }
        let (core, j) = (self.core.clone(), jid.to_string());
        self.spawn(async move { calls::start(core, &j, with_video).await });
        self.egui_ctx.request_repaint();
    }

    /// The ringtone loops while a call rings (Settings → Notifications),
    /// also behind the lock screen.
    pub(super) fn ring_tick(&mut self) {
        let ringing = calls::ringing().is_some();
        let tone = if ringing { self.core.cfg().ringtone } else { String::new() };
        crate::ringtone::ring(ringing, &tone, &self.core.data_dir);
    }

    /// Call signalling from the engine (ringing, connected, ended…).
    pub(super) fn on_call_event(&mut self, jid: &str, state: &str) {
        if state == "ringing" {
            if !self.focused {
                let what = match calls::ringing() {
                    Some(r) => ring_text(&r),
                    None => tr("Incoming voice call"),
                };
                show_toast(self.core.display_name(jid), what.to_string(), true);
            }
            self.egui_ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Critical));
        }
        self.egui_ctx.request_repaint();
    }

    /// The call has (or should have) its own window. Voice calls start as only the strip.
    pub(super) fn call_is_full(&self, call: &Active) -> bool {
        self.call_ui.full.unwrap_or_else(|| call.is_group() || call.link.is_some() || call.video.load(Ordering::Relaxed))
    }

    /// Main window, every frame: a new call starts with a fresh view.
    pub(super) fn call_tick(&mut self) {
        match calls::active() {
            Some(call) if self.call_ui.of != Some(call.started) => {
                self.call_ui = CallUi { of: Some(call.started), devices: self.call_ui.devices.take(), ..Default::default() };
            }
            None if self.call_ui.of.is_some() => self.call_ui = CallUi { devices: self.call_ui.devices.take(), ..Default::default() },
            _ => {}
        }
    }

    /// The call as a strip above everything in the main window, so it covers nothing.
    pub(super) fn call_strip(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        calls::set_ui(&ctx);
        if let Some(call) = calls::active() {
            if let Some(a) = self.call_bar(ui, &call) {
                self.call_do(&call, a);
            }
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    /// The incoming-call card, over everything else.
    pub(super) fn call_overlay(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.ring_card(&ctx);
    }

    /// One frame of the call's own window (this app holds only what that window shows).
    pub(super) fn call_window_ui(&mut self, ui: &mut egui::Ui) {
        self.window_start(ui);
        self.media.pump(ui.ctx());
        self.drain_events();
        ui.painter().rect_filled(ui.ctx().content_rect(), 0, STAGE);
        if let Some(call) = calls::active() {
            if let Some(a) = self.call_view(ui, &call) {
                self.call_do(&call, a);
            }
            // the clock
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        self.toast_overlay(ui);
    }

    /// A name for the call screens; numbers you haven't saved are written like phone numbers.
    fn call_name(&self, jid: &str) -> String {
        super::people::chat_who(&self.core, jid, &self.core.display_name(jid)).0
    }

    fn call_do(&mut self, call: &Arc<Active>, act: Do) {
        let core = self.core.clone();
        match act {
            Do::Hang => self.spawn(async { calls::hang_up_current().await; Ok(()) }),
            Do::Mute(on) => self.spawn(async move { calls::set_muted(on).await; Ok(()) }),
            Do::Camera(on) => {
                call.clear_problem();
                self.spawn(async move { calls::set_camera(core, on).await })
            }
            Do::Share(t) => self.spawn(async move { calls::share_screen(core, t).await }),
            Do::StopShare => self.spawn(async move { calls::stop_sharing(core, false).await }),
            Do::Hand(up) => self.spawn(async move { calls::raise_hand(up).await }),
            Do::React(e) => {
                if let Err(e) = calls::react(e) {
                    self.toast = Some((e.to_string(), DANGER, Instant::now()));
                }
            }
            Do::Add(j) => {
                self.notify(&format!("{} {}…", tr("Calling"), self.core.display_name(&j)));
                self.spawn(async move { calls::add_person(&j).await })
            }
            Do::Waiting(j, admit) => self.spawn(async move { calls::answer_waiting(&j, admit).await }),
            Do::IgnoreVideo => calls::ignore_video_request(),
            Do::Fold => self.to_main(windows::ToMain::FoldCall),
            Do::Unfold => {
                self.call_ui.full = Some(true);
                self.call_window_front();
            }
            Do::Dismiss => call.clear_problem(),
            Do::OnTop(on) => {
                core.update_config(|c| c.call_on_top = on);
                self.egui_ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
            // from the call's own window: the chat opens in the main one
            Do::Chat if self.solo.is_some() => self.to_main(windows::ToMain::Chat(call.jid.clone())),
            Do::Chat => {
                self.view = View::Chats;
                if !call.jid.is_empty() && self.selected.as_deref() != Some(call.jid.as_str()) {
                    self.open_chat(call.jid.clone());
                }
            }
        }
    }

    // ------------------------------------------------------------ ringing

    fn ring_card(&mut self, ctx: &egui::Context) {
        let Some(r) = calls::ringing() else { return };
        let name = self.call_name(&r.jid);
        let caller = (r.caller != r.jid).then(|| self.call_name(&r.caller));
        // None: decline; Some(camera on)
        let mut act: Option<Option<bool>> = None;
        egui::Area::new(uid("call_ring")).anchor(Align2::CENTER_TOP, Vec2::new(0.0, 70.0)).order(egui::Order::Tooltip).show(ctx, |ui| {
            Frame::new().fill(SURFACE()).corner_radius(16).inner_margin(Margin::same(18)).stroke(Stroke::new(1.0, LINE())).show(ui, |ui| {
                ui.set_width(340.0);
                ui.vertical_centered(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(72.0), Sense::hover());
                    // a soft pulse while it rings
                    let k = (r.since.elapsed().as_secs_f32() * 2.2).sin() * 0.5 + 0.5;
                    ui.painter().circle_stroke(rect.center(), 34.0 + k * 4.0, Stroke::new(2.0, ACCENT().gamma_multiply(0.6 - k * 0.4)));
                    self.avatar_at(ui, rect.center(), 30.0, &name, &r.jid);
                    ui.add_space(8.0);
                    label(ui, &name, 18.0, TEXT());
                    if let Some(c) = &caller {
                        label(ui, c, 14.0, TEXT());
                    }
                    label(ui, ring_text(&r), 13.5, MUTED());
                    ui.add_space(14.0);
                    let n = if r.video { 3.0 } else { 2.0 };
                    let gap = if r.video { 34.0 } else { 60.0 };
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        // (a gap is never followed by item spacing)
                        ui.add_space(((ui.available_width() - n * 48.0 - (n - 1.0) * gap) / 2.0).max(0.0));
                        if round_button(ui, DECLINE, Icon::Phone, true, tr("Decline"), 48.0).clicked() {
                            act = Some(None);
                        }
                        if r.video && round_button(ui, MUTED().gamma_multiply(0.7), Icon::Phone, false, tr("Accept without your camera"), 48.0).clicked() {
                            act = Some(Some(false));
                        }
                        let icon = if r.video { Icon::Video } else { Icon::Phone };
                        if round_button(ui, ACCENT(), icon, false, tr("Accept"), 48.0).clicked() {
                            act = Some(Some(r.video));
                        }
                    });
                });
            });
        });
        let (core, id) = (self.core.clone(), r.call_id.clone());
        match act {
            Some(Some(camera)) => self.spawn(async move { calls::accept(core, &id, camera).await }),
            Some(None) => self.spawn(async move { calls::decline(&core, &id).await }),
            None => {}
        }
        ctx.request_repaint_after(Duration::from_millis(50));
    }

    // ------------------------------------------------------------ in a call

    fn call_title(&self, call: &Active) -> String {
        if !call.jid.is_empty() {
            return self.call_name(&call.jid);
        }
        let names: Vec<String> = call.people.lock().map(|p| p.iter().map(|p| self.call_name(&p.jid)).collect()).unwrap_or_default();
        if names.is_empty() { tr("Call link").to_string() } else { names.join(", ") }
    }

    fn call_problem(call: &Active) -> Option<String> {
        const KNOWN: [&str; 7] = [
            crate::av::MIC_BLOCKED,
            crate::av::NO_MIC,
            video::CAM_BLOCKED,
            video::NO_CAM,
            video::CAM_BUSY,
            "They didn't turn on video.",
            "The connection to WhatsApp's call server was lost.",
        ];
        let e = call.problem()?;
        Some(KNOWN.iter().find(|k| **k == e).map(|k| tr(k).to_string()).unwrap_or(e))
    }

    /// The newest picture as a texture (uploaded only when it changed).
    fn call_picture(&mut self, ctx: &egui::Context, who: &str, live: &Live) -> Option<egui::TextureHandle> {
        let seq = live.seq();
        if let Some((s, t)) = self.call_ui.pics.get(who) {
            if *s == seq {
                return Some(t.clone());
            }
        }
        let Some(img) = live.get() else {
            self.call_ui.pics.remove(who);
            return None;
        };
        match self.call_ui.pics.get_mut(who) {
            Some((s, t)) => {
                t.set(img, egui::TextureOptions::LINEAR);
                *s = seq;
                Some(t.clone())
            }
            None => {
                let t = ctx.load_texture(format!("call-{who}"), img, egui::TextureOptions::LINEAR);
                self.call_ui.pics.insert(who.to_string(), (seq, t.clone()));
                Some(t)
            }
        }
    }

    /// The strip in the main window: who, how long, mute, hang up and the way to the call window.
    fn call_bar(&mut self, ui: &mut egui::Ui, call: &Arc<Active>) -> Option<Do> {
        let ctx = ui.ctx().clone();
        let name = self.call_title(call);
        let ended = call.ended.load(Ordering::Relaxed);
        let muted = call.muted.load(Ordering::Relaxed);
        let mut act = None;
        let pic = if call.video.load(Ordering::Relaxed) {
            let first = call.incoming.all().into_iter().find(|(w, l)| w != "me" && l.get().is_some());
            first.and_then(|(w, l)| self.call_picture(&ctx, &w, &l))
        } else {
            None
        };
        egui::Panel::top("call_strip").frame(Frame::new().fill(SURFACE()).inner_margin(Margin::symmetric(16, 8))).show(ui, |ui| {
            hrow(ui, |ui| {
                let size = if pic.is_some() { Vec2::new(64.0, 40.0) } else { Vec2::splat(40.0) };
                let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                match &pic {
                    Some(t) => paint_picture(ui, rect, t, true, 8),
                    None => self.avatar_at(ui, rect.center(), 18.0, &name, &call.jid),
                }
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).tip(if pic.is_some() { tr("Show the call window") } else { tr("Open chat") }).clicked() {
                    act = Some(if pic.is_some() { Do::Unfold } else { Do::Chat });
                }
                ui.add_space(4.0);
                ui.with_layout(col_layout(), |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add_space(1.0);
                    let g = truncated(ui.painter(), &name, FontId::proportional(15.0), TEXT(), 260.0);
                    ui.add(egui::Label::new(g));
                    let (st, color) = match Self::call_problem(call) {
                        Some(e) if !ended => (e, DANGER),
                        _ => (status_text(call), if ended { DANGER } else { ACCENT() }),
                    };
                    let g = truncated(ui.painter(), &st, FontId::proportional(12.5), color, (ui.available_width() - 420.0).max(120.0));
                    ui.add(egui::Label::new(g)).tip(st);
                });
                farrow(ui, |ui| {
                    if ended {
                        return;
                    }
                    if round_button(ui, DECLINE, Icon::Phone, true, tr("End call"), 40.0).clicked() {
                        act = Some(Do::Hang);
                    }
                    ui.add_space(4.0);
                    if small_button(ui, Ctl::Icon(Icon::Expand), false, tr("Show the call window")) {
                        act = Some(Do::Unfold);
                    }
                    let tip = if muted { tr("Unmute microphone") } else { tr("Mute microphone") };
                    if small_button(ui, Ctl::Mic, muted, tip) {
                        act = Some(Do::Mute(!muted));
                    }
                    if call.asks_video() {
                        ui.add_space(8.0);
                        if primary_button(ui, tr("Turn on video")).clicked() {
                            act = Some(Do::Camera(true));
                        }
                        if btn(ui, tr("Not now")).clicked() {
                            act = Some(Do::IgnoreVideo);
                        }
                        label(ui, tr("They want to switch to video."), 13.0, TEXT());
                    }
                });
            });
        });
        act
    }

    /// The call window: pictures, people and controls.
    fn call_view(&mut self, ui: &mut egui::Ui, call: &Arc<Active>) -> Option<Do> {
        let ctx = ui.ctx().clone();
        let all = ctx.content_rect();
        let mut act = None;
        let bg = ui.interact(all, uid("call_stage"), Sense::click());
        let name = self.call_title(call);
        let ended = call.ended.load(Ordering::Relaxed);
        // A small window (kept above your other work) is all picture; the controls come with the mouse.
        let small = all.height() < 400.0;
        if ctx.input(|i| i.pointer.is_moving() && i.pointer.has_pointer()) || self.call_ui.moved.is_none() {
            self.call_ui.moved = Some(Instant::now());
        }
        let near = ctx.input(|i| i.pointer.has_pointer()) && self.call_ui.moved.is_some_and(|t| t.elapsed() < Duration::from_secs(3));
        let controls = !small || near || egui::Popup::is_any_open(&ctx) || call.connected.lock().is_ok_and(|c| c.is_none());

        let stage = if small { all.shrink(6.0) } else { Rect::from_min_max(Pos2::new(all.left() + 16.0, all.top() + 64.0), Pos2::new(all.right() - 16.0, all.bottom() - 92.0)) };
        if call.is_group() || call.link.is_some() {
            self.call_grid(ui, call, stage);
        } else {
            self.call_two(ui, call, stage, &name);
        }
        self.call_reactions(ui, call, stage);

        // top: who and how long, back to the chats, keep on top
        if controls {
            if small {
                ui.painter().rect_filled(Rect::from_min_max(all.min, Pos2::new(all.right(), all.top() + 58.0)), 0, STAGE.gamma_multiply(0.75));
                ui.painter().rect_filled(Rect::from_min_max(Pos2::new(all.left(), all.bottom() - 66.0), all.max), 0, STAGE.gamma_multiply(0.75));
            }
            let mx = |x: f32| if he() { all.left() + all.right() - x } else { x };
            let corner = |ui: &mut egui::Ui, x: f32, icon: Icon, lit: bool, id: &str, tip: &str| {
                let r = Rect::from_center_size(Pos2::new(mx(x), all.top() + 32.0), Vec2::splat(36.0));
                let resp = ui.interact(r, uid(id), Sense::click());
                if resp.hovered() || lit {
                    ui.painter().circle_filled(r.center(), 18.0, BUTTON);
                }
                paint_icon(ui.painter(), icon, r.shrink(9.0), if lit { ACCENT() } else { ON_STAGE });
                resp.on_hover_cursor(egui::CursorIcon::PointingHand).tip(tip).clicked()
            };
            if corner(ui, all.left() + 34.0, Icon::Shrink, false, "call_fold", tr("Close this window (the call goes on)")) {
                act = Some(Do::Fold);
            }
            if !call.jid.is_empty() && corner(ui, all.left() + 74.0, Icon::Chat, false, "call_chat", tr("Open chat")) {
                act = Some(Do::Chat);
            }
            let on_top = self.core.cfg().call_on_top;
            if corner(ui, all.right() - 34.0, Icon::Pin, on_top, "call_top", if on_top { tr("Stop keeping this window on top") } else { tr("Keep this window on top") }) {
                act = Some(Do::OnTop(!on_top));
            }
            let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            if corner(ui, all.right() - 74.0, if full { Icon::Shrink } else { Icon::Expand }, false, "call_full", tr("Full screen")) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
            }
            let t = truncated(ui.painter(), &name, FontId::proportional(16.0), ON_STAGE, (all.width() - 220.0).max(40.0));
            ui.painter().galley(Pos2::new(all.center().x - t.size().x / 2.0, all.top() + 14.0), t, ON_STAGE);
            let st = line_galley(ui.painter(), &status_text(call), FontId::proportional(13.0), if ended { DANGER } else { DIM });
            ui.painter().galley(Pos2::new(all.center().x - st.size().x / 2.0, all.top() + 36.0), st, DIM);
            if !ended {
                self.call_controls(ui, call, all, &mut act);
            }
        }
        self.call_notes(ui, call, all, &mut act);
        // double-click the picture, F11 and Esc: full screen, like a video player
        let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        let esc = full && ctx.input(|i| i.key_pressed(Key::Escape));
        if bg.double_clicked() || esc || ctx.input(|i| i.key_pressed(Key::F11)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
        }
        if !ended && !ctx.egui_wants_keyboard_input() {
            if ctx.input(|i| i.key_pressed(Key::M)) {
                act = Some(Do::Mute(!call.muted.load(Ordering::Relaxed)));
            }
            if ctx.input(|i| i.key_pressed(Key::V)) {
                act = Some(Do::Camera(!call.mine().is_some_and(|m| !m.1)));
            }
        }
        act
    }

    /// One-to-one: them large, you in the corner.
    fn call_two(&mut self, ui: &mut egui::Ui, call: &Arc<Active>, stage: Rect, name: &str) {
        let ctx = ui.ctx().clone();
        match self.call_picture(&ctx, &call.jid, &call.incoming.of(&call.jid)) {
            Some(t) => paint_picture(ui, stage, &t, false, 12),
            None => {
                self.avatar_at(ui, stage.center() - Vec2::new(0.0, 14.0), 74.0, name, &call.jid);
                if call.video.load(Ordering::Relaxed) && call.connected.lock().is_ok_and(|c| c.is_some()) {
                    let g = line_galley(ui.painter(), tr("Their camera is off"), FontId::proportional(13.5), DIM);
                    ui.painter().galley(Pos2::new(stage.center().x - g.size().x / 2.0, stage.center().y + 76.0), g, DIM);
                }
            }
        }
        if let Some((live, _)) = call.mine() {
            let size = Vec2::new(220.0, 138.0).min(stage.size() * 0.4);
            let x = if he() { stage.left() + 12.0 } else { stage.right() - 12.0 - size.x };
            let me = Rect::from_min_size(Pos2::new(x, stage.bottom() - 12.0 - size.y), size);
            ui.painter().rect_filled(me.expand(2.0), 12, STAGE);
            ui.painter().rect_filled(me, 10, TILE);
            if let Some(t) = self.call_picture(&ctx, "me", &live) {
                paint_picture(ui, me, &t, true, 10);
            }
        }
    }

    /// A group: everyone in tiles; a shared screen gets most of the room.
    fn call_grid(&mut self, ui: &mut egui::Ui, call: &Arc<Active>, stage: Rect) {
        let mut people = call.people.lock().map(|p| p.clone()).unwrap_or_default();
        // those who are in first
        people.sort_by_key(|p| !p.connected);
        let mine = call.mine();
        let me = Person {
            jid: "me".into(),
            connected: true,
            muted: call.muted.load(Ordering::Relaxed),
            hand: call.hand.load(Ordering::Relaxed),
            sharing: mine.as_ref().is_some_and(|m| m.1),
        };
        let sharer = people.iter().find(|p| p.sharing).cloned();
        people.push(me);
        let mut grid = stage;
        if let Some(s) = &sharer {
            let big = Rect::from_min_max(stage.min, Pos2::new(stage.right(), stage.bottom() - 130.0));
            self.call_tile(ui, call, s, big, false);
            grid.min.y = big.bottom() + 8.0;
            people.retain(|p| p.jid != s.jid);
        }
        let shown = people.len().min(calls::MAX_PEOPLE);
        let (cols, rows) = if sharer.is_some() { (shown.max(1), 1) } else { grid_shape(shown, grid.size()) };
        let gap = 8.0;
        let size = Vec2::new((grid.width() - gap * (cols - 1) as f32) / cols as f32, (grid.height() - gap * (rows - 1) as f32) / rows as f32);
        for (i, p) in people.iter().take(shown).enumerate() {
            let (row, col) = (i / cols, i % cols);
            // the last row sits in the middle
            let in_row = if row == rows - 1 { shown - row * cols } else { cols };
            let pad = (cols - in_row) as f32 * (size.x + gap) / 2.0;
            let x = grid.left() + pad + col as f32 * (size.x + gap);
            let r = Rect::from_min_size(Pos2::new(x, grid.top() + row as f32 * (size.y + gap)), size);
            let r = if he() { Rect::from_min_size(Pos2::new(grid.left() + grid.right() - r.right(), r.top()), size) } else { r };
            self.call_tile(ui, call, p, r, true);
        }
    }

    fn call_tile(&mut self, ui: &mut egui::Ui, call: &Arc<Active>, p: &Person, r: Rect, fill: bool) {
        let ctx = ui.ctx().clone();
        let is_me = p.jid == "me";
        let name = if is_me { tr("You").to_string() } else { self.call_name(&p.jid) };
        ui.painter().rect_filled(r, 12, TILE);
        let live = if is_me { call.mine().map(|m| m.0) } else { Some(call.incoming.of(&p.jid)) };
        match live.and_then(|l| self.call_picture(&ctx, &p.jid, &l)) {
            Some(t) => paint_picture(ui, r, &t, fill && !p.sharing, 12),
            None => {
                let rad = (r.height().min(r.width()) * 0.24).clamp(16.0, 60.0);
                let who = if is_me { self.my_users().first().map(|u| format!("{u}@s.whatsapp.net")).unwrap_or_default() } else { p.jid.clone() };
                self.avatar_at(ui, r.center() - Vec2::new(0.0, 6.0), rad, &name, &who);
            }
        }
        if !p.connected {
            ui.painter().rect_filled(r, 12, Color32::from_black_alpha(130));
            let g = line_galley(ui.painter(), tr("Ringing…"), FontId::proportional(13.0), ON_STAGE);
            ui.painter().galley(Pos2::new(r.center().x - g.size().x / 2.0, r.top() + 12.0), g, ON_STAGE);
        }
        if p.hand {
            ui.painter().rect_stroke(r.shrink(1.0), 12, Stroke::new(2.0, Color32::from_rgb(0xF5, 0xC5, 0x42)), egui::StrokeKind::Inside);
            let g = line_galley(ui.painter(), "✋", FontId::proportional(22.0), ON_STAGE);
            let x = if he() { r.right() - 12.0 - g.size().x } else { r.left() + 12.0 };
            ui.painter().galley(Pos2::new(x, r.top() + 10.0), g, ON_STAGE);
        }
        // name tag, with a crossed microphone when muted
        let g = truncated(ui.painter(), &name, FontId::proportional(13.0), ON_STAGE, (r.width() - 60.0).max(24.0));
        let mic = if p.muted { 20.0 } else { 0.0 };
        let tag = Vec2::new(g.size().x + 16.0 + mic, 24.0);
        let x = if he() { r.right() - 8.0 - tag.x } else { r.left() + 8.0 };
        let tr_ = Rect::from_min_size(Pos2::new(x, r.bottom() - 32.0), tag);
        ui.painter().rect_filled(tr_, 8, Color32::from_black_alpha(150));
        let gx = if he() { tr_.right() - 8.0 - g.size().x } else { tr_.left() + 8.0 };
        ui.painter().galley(Pos2::new(gx, tr_.center().y - g.size().y / 2.0), g, ON_STAGE);
        if p.muted {
            let mx = if he() { tr_.left() + 13.0 } else { tr_.right() - 13.0 };
            let m = Rect::from_center_size(Pos2::new(mx, tr_.center().y), Vec2::splat(14.0));
            paint_ctl(ui.painter(), Ctl::Mic, m, ON_STAGE, true);
        }
    }

    /// Emoji drifting up over the call.
    fn call_reactions(&mut self, ui: &mut egui::Ui, call: &Arc<Active>, stage: Rect) {
        let list = call.reactions.lock().map(|r| r.clone()).unwrap_or_default();
        let still = std::env::var_os("KESTREL_SHOT").is_some();
        for (i, (who, emoji, at)) in list.iter().enumerate() {
            let t = if still { 0.3 } else { at.elapsed().as_secs_f32() / 4.0 };
            if t >= 1.0 {
                continue;
            }
            let fade = 1.0 - ((t - 0.7) / 0.3).clamp(0.0, 1.0);
            let x = stage.left() + 60.0 + (i % 4) as f32 * 90.0;
            let y = stage.bottom() - 60.0 - t * stage.height() * 0.45;
            let e = line_galley(ui.painter(), emoji, FontId::proportional(34.0), ON_STAGE);
            ui.painter().add(egui::epaint::TextShape::new(Pos2::new(x - e.size().x / 2.0, y), e, ON_STAGE).with_opacity_factor(fade));
            let name = if who.is_empty() { tr("You").to_string() } else { self.call_name(who) };
            let g = truncated(ui.painter(), &name, FontId::proportional(12.0), ON_STAGE, 86.0);
            let bg = Rect::from_center_size(Pos2::new(x, y + 52.0), g.size() + Vec2::new(12.0, 4.0));
            ui.painter().rect_filled(bg, 8, Color32::from_black_alpha((150.0 * fade) as u8));
            ui.painter().add(egui::epaint::TextShape::new(bg.center() - g.size() / 2.0, g, ON_STAGE).with_opacity_factor(fade));
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
    }

    fn call_controls(&mut self, ui: &mut egui::Ui, call: &Arc<Active>, all: Rect, act: &mut Option<Do>) {
        let mine = call.mine();
        let sharing = mine.as_ref().is_some_and(|m| m.1);
        let camera = mine.is_some() && !sharing;
        let muted = call.muted.load(Ordering::Relaxed);
        let hand = call.hand.load(Ordering::Relaxed);
        let group = call.is_group();
        let n = if group { 8 } else { 6 };
        // a narrow window gets smaller buttons, never cut-off ones
        let k = ((all.width() - 24.0) / (n as f32 * 48.0 + (n - 1) as f32 * 14.0)).clamp(0.5, 1.0);
        let (size, gap) = (48.0 * k, 14.0 * k);
        let w = n as f32 * size + (n - 1) as f32 * gap;
        let row = Rect::from_center_size(Pos2::new(all.center().x, all.bottom() - if all.height() < 400.0 { 34.0 } else { 46.0 }), Vec2::new(w, size));
        // menus open upwards and never reach past the window's top
        let menu_h = (row.top() - all.top() - 44.0).clamp(80.0, 420.0);
        let stage_button = |ui: &mut egui::Ui, what: Ctl, on: bool, off: bool, tip: &str| stage_button(ui, size, what, on, off, tip);
        let mut row_ui = ui.new_child(egui::UiBuilder::new().max_rect(row).layout(row_layout()));
        let ui = &mut row_ui;
        ui.spacing_mut().item_spacing.x = gap;

        // lit = on; dark with a line through it = off
        if stage_button(ui, Ctl::Icon(Icon::Video), camera, !camera, if camera { tr("Turn off camera   (V)") } else { tr("Turn on camera   (V)") }).clicked() {
            *act = Some(Do::Camera(!camera));
        }
        if stage_button(ui, Ctl::Mic, false, muted, if muted { tr("Unmute microphone   (M)") } else { tr("Mute microphone   (M)") }).clicked() {
            *act = Some(Do::Mute(!muted));
        }
        let share = stage_button(ui, Ctl::Icon(Icon::Screen), sharing, false, if sharing { tr("Stop sharing your screen") } else { tr("Share your screen") });
        if sharing {
            if share.clicked() {
                *act = Some(Do::StopShare);
            }
        } else {
            if share.clicked() {
                self.task(async { Ok(tokio::task::spawn_blocking(video::screens).await?) }, |app, s| app.call_ui.screens = s);
            }
            menu_above(&share).show(|ui| {
                ui.set_width(300.0_f32.min(all.width() - 40.0));
                let (screens, windows): (Vec<_>, Vec<_>) = self.call_ui.screens.iter().partition(|s| !s.window);
                ScrollArea::vertical().max_height(menu_h).min_scrolled_height(menu_h).show(ui, |ui| {
                    label(ui, tr("Share a screen"), 13.0, MUTED());
                    for (i, s) in screens.iter().enumerate() {
                        if list_row(ui, &format!("{} {} ({})", tr("Screen"), i + 1, s.name)) {
                            *act = Some(Do::Share((*s).clone()));
                            ui.close();
                        }
                    }
                    ui.add_space(6.0);
                    label(ui, tr("Or one window"), 13.0, MUTED());
                    for s in &windows {
                        if list_row(ui, &s.name) {
                            *act = Some(Do::Share((*s).clone()));
                            ui.close();
                        }
                    }
                    para(ui, tr("Everyone in the call sees it until you stop."), 12.0, MUTED());
                });
            });
        }
        if group {
            if stage_button(ui, Ctl::Emoji("✋"), hand, false, if hand { tr("Lower your hand") } else { tr("Raise your hand") }).clicked() {
                *act = Some(Do::Hand(!hand));
            }
            let r = stage_button(ui, Ctl::Icon(Icon::Smile), false, false, tr("React"));
            menu_above(&r).show(|ui| {
                ui.horizontal(|ui| {
                    for e in REACTIONS {
                        let g = line_galley(ui.painter(), e, FontId::proportional(24.0), TEXT());
                        if ui.add(egui::Button::new(g).frame(false)).clicked() {
                            *act = Some(Do::React(e));
                            ui.close();
                        }
                    }
                });
            });
        }
        let add = stage_button(ui, Ctl::Icon(Icon::PersonAdd), false, false, tr("Add people"));
        if add.clicked() {
            self.call_ui.query.clear();
            if call.jid.ends_with("@g.us") {
                self.load_group(&call.jid, false);
            }
        }
        // (behind the app lock your contacts stay hidden)
        menu_above(&add).show(|ui| {
            ui.set_width(300.0_f32.min(all.width() - 40.0));
            if LOCKED.load(Ordering::Relaxed) {
                para(ui, tr("Unlock Kestrel to add people."), 13.0, MUTED());
                return;
            }
            super::extra::search_field(ui, &mut self.call_ui.query, tr("Search name or number"));
            ui.add_space(4.0);
            let inside: Vec<String> = call.people.lock().map(|p| p.iter().filter(|p| p.connected).map(|p| p.jid.clone()).collect()).unwrap_or_default();
            // from a group's call, its members come first
            let members: Vec<(String, String)> = match self.groups.get(&call.jid) {
                Some(g) if self.call_ui.query.trim().is_empty() => g.participants.iter().filter(|p| p.name != "You").map(|p| (p.jid.clone(), p.name.clone())).collect(),
                _ => self.core.store.people(&self.call_ui.query, 40).unwrap_or_default().into_iter().map(|c| (c.jid, c.name)).collect(),
            };
            ScrollArea::vertical().max_height((menu_h - 50.0).clamp(60.0, 320.0)).min_scrolled_height((menu_h - 50.0).clamp(60.0, 320.0)).show(ui, |ui| {
                for (jid, name) in members.iter().filter(|(j, _)| !inside.contains(j) && *j != call.jid) {
                    if list_row(ui, name) {
                        *act = Some(Do::Add(jid.clone()));
                        ui.close();
                    }
                }
            });
        });
        let dev = stage_button(ui, Ctl::Icon(Icon::Gear), false, false, tr("Camera, microphone and speakers"));
        if dev.clicked() {
            self.load_devices();
        }
        menu_above(&dev).show(|ui| {
            ui.set_width(320.0_f32.min(all.width() - 40.0));
            ScrollArea::vertical().max_height(menu_h).min_scrolled_height(menu_h).show(ui, |ui| self.device_pickers(ui, true));
        });
        if round_button(ui, DECLINE, Icon::Phone, true, tr("End call"), size).clicked() {
            *act = Some(Do::Hang);
        }
    }

    /// Questions and problems, above the controls: video requests, the waiting room, errors.
    fn call_notes(&mut self, ui: &mut egui::Ui, call: &Arc<Active>, all: Rect, act: &mut Option<Do>) {
        let waiting = call.waiting.lock().map(|w| w.clone()).unwrap_or_default();
        let problem = Self::call_problem(call);
        if !call.asks_video() && waiting.is_empty() && problem.is_none() {
            return;
        }
        let w = 440.0_f32.min(all.width() - 40.0);
        let h = 44.0 * (call.asks_video() as usize + waiting.len().min(4) + problem.is_some() as usize) as f32 + 20.0;
        let r = Rect::from_min_size(Pos2::new(all.center().x - w / 2.0, all.top() + 66.0), Vec2::new(w, h));
        ui.painter().rect_filled(r, 12, SURFACE());
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(Vec2::new(14.0, 10.0))).layout(col_layout()));
        let ui = &mut inner;
        if call.asks_video() {
            hrow(ui, |ui| {
                label(ui, tr("They want to switch to video."), 14.0, TEXT());
                farrow(ui, |ui| {
                    if primary_button(ui, tr("Turn on video")).clicked() {
                        *act = Some(Do::Camera(true));
                    }
                    if btn(ui, tr("Not now")).clicked() {
                        *act = Some(Do::IgnoreVideo);
                    }
                });
            });
        }
        for j in waiting.iter().take(4) {
            let name = self.call_name(j);
            hrow(ui, |ui| {
                let g = truncated(ui.painter(), &format!("{name} {}", tr("wants to join")), FontId::proportional(14.0), TEXT(), w - 200.0);
                ui.add(egui::Label::new(g));
                farrow(ui, |ui| {
                    if primary_button(ui, tr("Let in")).clicked() {
                        *act = Some(Do::Waiting(j.clone(), true));
                    }
                    if btn(ui, tr("Decline")).clicked() {
                        *act = Some(Do::Waiting(j.clone(), false));
                    }
                });
            });
        }
        if let Some(e) = problem {
            hrow(ui, |ui| {
                let g = truncated(ui.painter(), &e, FontId::proportional(13.0), DANGER, w - 80.0);
                ui.add(egui::Label::new(g)).tip(e);
                farrow(ui, |ui| {
                    if icon_button(ui, Icon::Close, tr("Close")).clicked() {
                        *act = Some(Do::Dismiss);
                    }
                });
            });
        }
    }

    // ------------------------------------------------------------ devices

    /// Look up what's plugged in (nothing is turned on).
    pub(super) fn load_devices(&mut self) {
        self.task(
            async {
                Ok(tokio::task::spawn_blocking(|| Devices { cams: video::cameras(), mics: calls::audio_devices(true), speakers: calls::audio_devices(false) }).await?)
            },
            |app, d| app.call_ui.devices = Some(d),
        );
    }

    /// Camera, microphone and speakers for calls (also in Settings → Video & voice): one line
    /// each with what's in use; a click unfolds that list and folds the others.
    pub(super) fn device_pickers(&mut self, ui: &mut egui::Ui, in_call: bool) {
        let Some(d) = self.call_ui.devices.clone() else {
            label(ui, tr("Loading…"), 13.0, MUTED());
            return;
        };
        let cfg = self.core.cfg();
        let cams: Vec<(String, String)> = d.cams.iter().map(|c| (c.id.clone(), c.name.clone())).collect();
        ui.spacing_mut().item_spacing.y = 2.0;
        for (title, icon, list, now, which) in [
            (tr("Camera"), Ctl::Icon(Icon::Video), &cams, &cfg.call_camera, 0u8),
            (tr("Microphone"), Ctl::Mic, &d.mics, &cfg.call_mic, 1),
            (tr("Speakers"), Ctl::Icon(Icon::Speaker), &d.speakers, &cfg.call_speaker, 2),
        ] {
            // a device that's gone falls back to Windows' own choice
            let using = list.iter().find(|(id, _)| id == now).map(|(_, n)| n.as_str());
            let open = self.call_ui.dev_open == Some(which) && !list.is_empty();
            let shown = if list.is_empty() { tr("None found") } else { using.unwrap_or(tr("Windows' default")) };
            if device_head(ui, icon, title, shown, open) && !list.is_empty() {
                self.call_ui.dev_open = if open { None } else { Some(which) };
            }
            if !open {
                continue;
            }
            let mut pick = pick_row(ui, tr("Windows' default"), using.is_none()).then(String::new);
            for (id, name) in list {
                if pick_row(ui, name, id == now) {
                    pick = Some(id.clone());
                }
            }
            if let Some(id) = pick {
                if which == 0 {
                    calls::switch_camera(&id);
                }
                self.core.update_config(|c| match which {
                    0 => c.call_camera = id,
                    1 => c.call_mic = id,
                    _ => c.call_speaker = id,
                });
                self.call_ui.dev_open = None;
            }
            ui.add_space(6.0);
        }
        if in_call {
            ui.add_space(4.0);
            para(ui, tr("A new microphone or speakers are used from the next call."), 12.0, MUTED());
        }
    }

    // ------------------------------------------------------------ dialogs

    /// Who to ring in a group call. `picked` starts as the whole group (when it fits).
    pub(super) fn group_call_dialog(&mut self, ui: &mut egui::Ui, group: &Option<String>, with_video: &mut bool, picked: &mut Option<Vec<String>>, query: &mut String) -> bool {
        let mut keep = true;
        let title = match group {
            Some(g) => self.core.display_name(g),
            None => tr("New group call").to_string(),
        };
        label(ui, &title, 18.0, TEXT());
        ui.add_space(8.0);
        hrow(ui, |ui| {
            for (v, t) in [(false, "Voice call"), (true, "Video call")] {
                if chip(ui, tr(t), *with_video == v).clicked() {
                    *with_video = v;
                }
            }
        });
        ui.add_space(8.0);
        text_field(ui, query, tr("Search"), uid("gcq"));
        let q = query.trim().to_lowercase();
        let members: Option<Vec<(String, String)>> =
            group.as_ref().and_then(|g| self.groups.get(g)).map(|g| g.participants.iter().filter(|p| p.name != "You").map(|p| (p.jid.clone(), p.name.clone())).collect());
        if group.is_some() && members.is_none() {
            label(ui, tr("Loading…"), 13.0, MUTED());
        }
        let limit = calls::MAX_PEOPLE - 1;
        if picked.is_none() {
            match &members {
                Some(m) => *picked = Some(if m.len() <= limit { m.iter().map(|p| p.0.clone()).collect() } else { Vec::new() }),
                None if group.is_none() => *picked = Some(Vec::new()),
                None => {}
            }
        }
        let people: Vec<(String, String)> = match &members {
            Some(m) => m.iter().filter(|p| q.is_empty() || p.1.to_lowercase().contains(&q)).cloned().collect(),
            None if group.is_none() => self.core.store.people(&q, 60).unwrap_or_default().into_iter().map(|c| (c.jid, c.name)).collect(),
            None => Vec::new(),
        };
        let sel = picked.get_or_insert_with(Vec::new);
        if let Some(m) = &members {
            let mut everyone = sel.len() == m.len();
            if m.len() <= limit && m.len() > 1 && toggle_row(ui, tr("Everyone"), &mut everyone) {
                *sel = if everyone { m.iter().map(|p| p.0.clone()).collect() } else { Vec::new() };
            }
        }
        ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
            for (jid, name) in &people {
                let mut on = sel.contains(jid);
                if toggle_row(ui, name, &mut on) {
                    if !on {
                        sel.retain(|j| j != jid);
                    } else if sel.len() < limit {
                        sel.push(jid.clone());
                    }
                }
            }
        });
        ui.add_space(6.0);
        label(ui, &format!("{}: {}/{limit}", tr("Will ring"), sel.len()), 12.5, MUTED());
        ui.add_space(6.0);
        let sel = sel.clone();
        farrow(ui, |ui| {
            if !sel.is_empty() && primary_button(ui, tr("Call")).clicked() {
                let (core, v, g) = (self.core.clone(), *with_video, group.clone());
                let whole = members.as_ref().is_some_and(|m| m.len() == sel.len());
                self.spawn(async move {
                    match g {
                        Some(g) if whole => calls::start(core, &g, v).await,
                        g => calls::start_with(core, &sel, g.as_deref(), v).await,
                    }
                });
                keep = false;
            }
            if btn(ui, tr("Cancel")).clicked() {
                keep = false;
            }
        });
        // left untouched until the members are known
        if group.is_some() && members.is_none() {
            *picked = None;
        }
        keep
    }

    /// A link anyone with WhatsApp can join by.
    pub(super) fn call_link_dialog(&mut self, ui: &mut egui::Ui, with_video: &mut bool, url: &mut Option<String>, busy: &mut bool) -> bool {
        let mut keep = true;
        label(ui, tr("Call link"), 18.0, TEXT());
        ui.add_space(4.0);
        para(ui, tr("Anyone with WhatsApp can use this link to join the call. Only share it with people you trust."), 13.5, MUTED());
        ui.add_space(10.0);
        hrow(ui, |ui| {
            for (v, t) in [(true, "Video"), (false, "Voice")] {
                if chip(ui, tr(t), *with_video == v).clicked() && *with_video != v {
                    (*with_video, *url) = (v, None);
                }
            }
        });
        ui.add_space(10.0);
        match url.clone() {
            None => farrow(ui, |ui| {
                if *busy {
                    label(ui, tr("Creating…"), 13.5, MUTED());
                } else if primary_button(ui, tr("Create link")).clicked() {
                    *busy = true;
                    let (core, v) = (self.core.clone(), *with_video);
                    self.task(async move { Ok(calls::create_link(&core, v).await.map_err(|e| e.to_string())) }, move |app, made| {
                        let mut failed = None;
                        if let Some(Dialog::More(MoreDialog::CallLink { video, url, busy })) = &mut app.dialog {
                            *busy = false;
                            match made {
                                Ok(l) if *video == v => *url = Some(l),
                                Ok(_) => {}
                                Err(e) => failed = Some(e),
                            }
                        }
                        if let Some(e) = failed {
                            app.toast = Some((e, DANGER, Instant::now()));
                        }
                    });
                }
                if btn(ui, tr("Cancel")).clicked() {
                    keep = false;
                }
            }),
            Some(link) => {
                para(ui, &link, 14.0, ACCENT());
                ui.add_space(12.0);
                farrow(ui, |ui| {
                    if primary_button(ui, tr("Join")).clicked() {
                        let (core, l) = (self.core.clone(), link.clone());
                        self.spawn(async move { calls::join_link(core, &l).await });
                        keep = false;
                    }
                    if btn(ui, tr("Copy link")).clicked() {
                        ui.ctx().copy_text(link.clone());
                        self.notify(tr("Copied"));
                    }
                    // into the message box: you see it before it goes out
                    if self.selected.is_some() && btn(ui, tr("Put in this chat")).clicked() {
                        if !self.composer.is_empty() && !self.composer.ends_with(char::is_whitespace) {
                            self.composer.push(' ');
                        }
                        self.composer.push_str(&link);
                        self.view = View::Chats;
                        keep = false;
                    }
                });
            }
        }
        keep
    }

    /// Before joining: opening a link shouldn't put you on the air by itself.
    pub(super) fn join_call_dialog(&mut self, ui: &mut egui::Ui, url: &str) -> bool {
        let mut keep = true;
        let with_video = calls::link_kind(url).unwrap_or(false);
        label(ui, if with_video { tr("Join this video call?") } else { tr("Join this voice call?") }, 18.0, TEXT());
        ui.add_space(6.0);
        para(ui, if with_video { tr("Your microphone and camera turn on. Others in the call see your name and number.") } else { tr("Your microphone turns on. Others in the call see your name and number.") }, 13.5, MUTED());
        ui.add_space(12.0);
        farrow(ui, |ui| {
            if primary_button(ui, tr("Join")).clicked() {
                let (core, l) = (self.core.clone(), url.to_string());
                self.spawn(async move { calls::join_link(core, &l).await });
                keep = false;
            }
            if btn(ui, tr("Copy link")).clicked() {
                ui.ctx().copy_text(url.to_string());
                keep = false;
            }
            if btn(ui, tr("Cancel")).clicked() {
                keep = false;
            }
        });
        keep
    }
}

// ---------------------------------------------------------------- drawing

fn ring_text(r: &calls::Ringing) -> &'static str {
    match (r.group, r.video) {
        (true, true) => tr("Incoming group video call"),
        (true, false) => tr("Incoming group voice call"),
        (false, true) => tr("Incoming video call"),
        (false, false) => tr("Incoming voice call"),
    }
}

/// The call's status in the app's language ("0:42" stays as it is).
fn status_text(call: &Active) -> String {
    let s = call.status();
    for k in ["Calling…", "Ringing…", "Connecting…", "Call ended", "Waiting to be let in…"] {
        if s == k {
            return tr(k).to_string();
        }
    }
    s
}

/// Columns and rows that make `n` tiles as large as possible (tiles look best at 4:3).
fn grid_shape(n: usize, area: Vec2) -> (usize, usize) {
    let n = n.max(1);
    (1..=n)
        .map(|c| (c, n.div_ceil(c)))
        .max_by(|a, b| {
            let fit = |(c, r): (usize, usize)| (area.x / c as f32 / 4.0).min(area.y / r as f32 / 3.0);
            fit(*a).total_cmp(&fit(*b))
        })
        .unwrap_or((1, 1))
}

/// A picture inside `r`: whole (`fill` false) or cropped to cover it.
fn paint_picture(ui: &egui::Ui, r: Rect, t: &egui::TextureHandle, fill: bool, radius: u8) {
    let s = t.resolution_vec2();
    if s.x < 1.0 || s.y < 1.0 {
        return;
    }
    let (k, uv);
    if fill {
        k = r;
        let scale = (r.width() / s.x).max(r.height() / s.y);
        let part = Vec2::new(r.width() / (s.x * scale), r.height() / (s.y * scale));
        uv = Rect::from_center_size(Pos2::new(0.5, 0.5), part);
    } else {
        k = Rect::from_center_size(r.center(), s * (r.width() / s.x).min(r.height() / s.y));
        uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    }
    egui::Image::from_texture((t.id(), s)).uv(uv).corner_radius(radius).paint_at(ui, k);
}

#[derive(Clone, Copy)]
enum Ctl {
    Mic,
    Icon(Icon),
    Emoji(&'static str),
}

fn paint_ctl(p: &Painter, what: Ctl, r: Rect, color: Color32, off: bool) {
    match what {
        Ctl::Mic => super::avui::paint_mic(p, r, color),
        Ctl::Icon(i) => paint_icon(p, i, r, color),
        Ctl::Emoji(e) => {
            let g = line_galley(p, e, FontId::proportional(r.height()), color);
            p.galley(r.center() - g.size() / 2.0, g, color);
        }
    }
    if off {
        p.line_segment([r.left_top(), r.right_bottom()], Stroke::new((r.width() * 0.1).max(1.5), color));
    }
}

/// A device kind with the one in use; the arrow shows whether its list is unfolded.
fn device_head(ui: &mut egui::Ui, icon: Ctl, title: &str, using: &str, open: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 48.0), Sense::click());
    if resp.hovered() || open {
        ui.painter().rect_filled(r, 8, HOVER());
    }
    let mx = |x: f32| if he() { r.left() + r.right() - x } else { x };
    paint_ctl(ui.painter(), icon, Rect::from_center_size(Pos2::new(mx(r.left() + 22.0), r.center().y), Vec2::splat(18.0)), MUTED(), false);
    let put = |ui: &egui::Ui, g: Arc<Galley>, y: f32, c: Color32| {
        let x = if he() { mx(r.left() + 44.0) - g.size().x } else { r.left() + 44.0 };
        ui.painter().galley(Pos2::new(x, y), g, c);
    };
    let w = r.width() - 84.0;
    put(ui, truncated(ui.painter(), title, FontId::proportional(12.0), MUTED(), w), r.top() + 6.0, MUTED());
    let g = truncated(ui.painter(), using, FontId::proportional(14.0), TEXT(), w);
    put(ui, g, r.top() + 22.0, TEXT());
    let a = Rect::from_center_size(Pos2::new(mx(r.right() - 18.0), r.center().y), Vec2::splat(12.0));
    if open {
        ui.painter().line(vec![a.left_center() + Vec2::new(0.0, 3.0), a.center_top() + Vec2::new(0.0, 3.0), a.right_center() + Vec2::new(0.0, 3.0)], Stroke::new(1.8, MUTED()));
    } else {
        paint_icon(ui.painter(), Icon::Chevron, a, MUTED());
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).tip(using).clicked()
}

/// One choice in an unfolded list, ticked when it's the one in use.
fn pick_row(ui: &mut egui::Ui, text: &str, on: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 8, HOVER());
    }
    let mx = |x: f32| if he() { r.left() + r.right() - x } else { x };
    if on {
        paint_icon(ui.painter(), Icon::Check, Rect::from_center_size(Pos2::new(mx(r.left() + 22.0), r.center().y), Vec2::splat(12.0)), ACCENT());
    }
    let color = if on { ACCENT() } else { TEXT() };
    let g = truncated(ui.painter(), text, FontId::proportional(13.5), color, r.width() - 54.0);
    let x = if he() { mx(r.left() + 44.0) - g.size().x } else { r.left() + 44.0 };
    ui.painter().galley(Pos2::new(x, r.center().y - g.size().y / 2.0), g, color);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).tip(text).clicked()
}

/// A control in the call view.
fn stage_button(ui: &mut egui::Ui, size: f32, what: Ctl, on: bool, off: bool, tip: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let fill = if on { ON_STAGE } else { BUTTON };
    ui.painter().circle_filled(r.center(), size / 2.0, if resp.hovered() { fill.gamma_multiply(0.85) } else { fill });
    paint_ctl(ui.painter(), what, Rect::from_center_size(r.center(), Vec2::splat(size * 0.42)), if on { STAGE } else { ON_STAGE }, off);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).tip(tip)
}

/// A control in the call bar. True when clicked.
fn small_button(ui: &mut egui::Ui, what: Ctl, off: bool, tip: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
    ui.painter().circle_filled(r.center(), 20.0, if off { TEXT() } else { RAISED() });
    paint_ctl(ui.painter(), what, r.shrink(11.0), if off { SURFACE() } else { TEXT() }, off);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).tip(tip).clicked()
}

/// A menu that opens above its button and stays while you use it.
fn menu_above(r: &egui::Response) -> egui::Popup<'_> {
    menu_of(r).align(egui::RectAlign::TOP).gap(10.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
}

/// A name in a list. True when clicked.
fn list_row(ui: &mut egui::Ui, text: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 8, HOVER());
    }
    let g = truncated(ui.painter(), text, FontId::proportional(14.0), TEXT(), r.width() - 16.0);
    let x = if he() { r.right() - 8.0 - g.size().x } else { r.left() + 8.0 };
    ui.painter().galley(Pos2::new(x, r.center().y - g.size().y / 2.0), g, TEXT());
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// A round coloured button (with the handset turned down for decline / end).
fn round_button(ui: &mut egui::Ui, fill: Color32, icon: Icon, down: bool, tip: &str, size: f32) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let fill = if resp.hovered() { fill.gamma_multiply(0.85) } else { fill };
    ui.painter().circle_filled(r.center(), size / 2.0, fill);
    if down {
        paint_hangup(ui.painter(), r.center(), Color32::WHITE);
    } else {
        paint_icon(ui.painter(), icon, Rect::from_center_size(r.center(), Vec2::splat(22.0)), Color32::WHITE);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).tip(tip)
}

/// The handset lying flat with its ends turned down: "hang up".
fn paint_hangup(p: &Painter, c: Pos2, color: Color32) {
    let center = c + Vec2::new(0.0, 6.0);
    let pts: Vec<Pos2> = (0..=20)
        .map(|i| {
            let a = (200.0 + 140.0 * i as f32 / 20.0_f32).to_radians();
            center + Vec2::new(a.cos() * 11.0, a.sin() * 9.0)
        })
        .collect();
    p.add(egui::Shape::line(pts, Stroke::new(4.0, color)));
    for s in [-1.0f32, 1.0] {
        let e = center + Vec2::new(s * 10.3, -3.1);
        p.rect_filled(Rect::from_center_size(e + Vec2::new(s * 0.5, 2.5), Vec2::new(6.0, 5.0)), 2, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn call_tiles_fill_the_window() {
        let wide = Vec2::new(1200.0, 700.0);
        assert_eq!(grid_shape(1, wide), (1, 1));
        assert_eq!(grid_shape(2, wide), (2, 1));
        assert_eq!(grid_shape(4, wide), (2, 2));
        // a tall window stacks people instead
        assert_eq!(grid_shape(2, Vec2::new(500.0, 900.0)), (1, 2));
        for n in 1..=32 {
            let (c, r) = grid_shape(n, wide);
            assert!(c * r >= n && c * (r - 1) < n, "{n} people in {c}x{r}");
        }
    }
}
