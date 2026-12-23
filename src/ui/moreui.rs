//! Chat lists, link previews while typing, the GIF and sticker panel, groups in
//! common and "add contact", photo/video status with reactions and mute, channel
//! create/find/mute/react, community create and add groups, event replies, and
//! the extra settings: wallpaper, link previews, sounds, reaction alerts, default
//! message timer and app lock.

use super::*;
use whatsapp_rust::wacore::proto_helpers::MessageExt;
use super::extra::{info_block, text_field, wrap_row};
use crate::more::{ChatList, LinkPreview};
use std::collections::HashSet;
use std::path::PathBuf;

pub(super) enum PrevState {
    /// Waiting for typing to pause before fetching.
    Waiting(Instant),
    Loading,
    Ready(LinkPreview, Option<egui::TextureHandle>),
    Failed,
}

pub(super) struct ComposePreview {
    pub url: String,
    pub state: PrevState,
}

#[derive(Default)]
pub(super) struct MoreState {
    pub lists: Vec<ChatList>,
    pub lists_at: Option<Instant>,
    pub cur_list: Option<String>,
    pub preview: Option<ComposePreview>,
    /// The link whose preview you closed (✕) — not fetched again.
    pub preview_off: Option<String>,
    /// Emoji panel tab: 0 emoji, 1 GIFs, 2 stickers.
    pub panel_tab: u8,
    /// Recent GIFs and stickers from your chats, loaded when the panel opens.
    pub recent: Option<(Vec<Message>, Vec<Message>)>,
    pub common: HashMap<String, Option<Vec<(String, String)>>>,
    pub status_muted: Option<HashSet<String>>,
    pub locked: bool,
    pub lock_checked: bool,
    pub lock_input: String,
    pub lock_error: bool,
    /// Group chats with an unread @mention of you.
    pub mention_chats: HashSet<String>,
    /// Chats where someone reacted to your message since you last opened them.
    pub reacted: HashMap<String, String>,
    /// Dev only: scroll Settings this far (offscreen checks).
    pub dev_scroll: Option<f32>,
    /// Upcoming events per group (message id, name, start, end), re-read every 10 s.
    pub events: HashMap<String, (Instant, Vec<(String, String, i64, i64)>)>,
    /// Event banners you closed this session.
    pub events_hidden: HashSet<String>,
    /// The misspelled word you right-clicked in the message box: the word,
    /// which of its occurrences, and Windows' suggestions.
    pub spell_pick: Option<(String, usize, Vec<String>)>,
}

pub(super) enum MoreDialog {
    NewList { name: String, query: String, picked: Vec<String> },
    RenameList { id: String, name: String },
    AddContact { jid: String, first: String, last: String },
    NewChannel { name: String, description: String },
    FindChannel { link: String, found: Option<crate::features::Channel>, busy: bool },
    NewCommunity { name: String, description: String },
    AddGroups { community: String, name: String, query: String, picked: Vec<String> },
    MediaStatus { path: PathBuf, caption: String },
    AppLock { pass: String, again: String },
    /// Who to ring in a group call. `picked` is filled in once the members are known.
    GroupCall { group: Option<String>, video: bool, picked: Option<Vec<String>>, query: String },
    CallLink { video: bool, url: Option<String>, busy: bool },
    JoinCall { url: String },
    /// A message box being written, to send to the open chat.
    Box(crate::desk::BoxMsg),
    /// My About: `secs` is how long it shows (0 = until changed).
    About { text: String, emoji: String, secs: u64 },
    /// Who sees my status. `found` holds the contacts matching `query` (looked up when it changes).
    StatusPrivacy { mode: i32, picked: Vec<String>, query: String, found: Vec<crate::store::Contact>, found_q: Option<String>, note: Option<String> },
}

/// Solid chat wallpapers: (name, dark, light).
pub(super) const WALLPAPERS: [(&str, u32, u32); 9] = [
    ("Default", 0, 0),
    ("Night", 0x0D1418, 0xDCE3E8),
    ("Forest", 0x0F1F1A, 0xD7EAD9),
    ("Ocean", 0x0E1A26, 0xD3E4F0),
    ("Plum", 0x1E1424, 0xEADCEB),
    ("Sand", 0x1F1A12, 0xEFE6D3),
    ("Rose", 0x24151A, 0xF3DDE1),
    ("Slate", 0x161A1F, 0xE1E5EA),
    ("Teal", 0x0C1F21, 0xD2ECEA),
];

fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// The chat background for the chosen wallpaper.
pub(super) fn wallpaper_color(name: &str) -> Color32 {
    match WALLPAPERS.iter().find(|w| w.0 == name && w.1 != 0) {
        Some(w) => rgb(if light() { w.2 } else { w.1 }),
        None => BG(),
    }
}

fn hash_pass(salt: &str, pass: &str) -> String {
    use sha2::Digest;
    let mut h = sha2::Sha256::digest(format!("{salt}:{pass}").as_bytes()).to_vec();
    for _ in 0..50_000 {
        h = sha2::Sha256::digest(&h).to_vec();
    }
    h.iter().map(|b| format!("{b:02x}")).collect()
}

fn make_lock(pass: &str) -> String {
    let salt: String = format!("{:x}", std::collections::hash_map::RandomState::new().hash_one(std::time::SystemTime::now()));
    format!("{salt}${}", hash_pass(&salt, pass))
}

fn check_lock(stored: &str, pass: &str) -> bool {
    stored.split_once('$').is_some_and(|(salt, h)| hash_pass(salt, pass) == h)
}

use std::hash::BuildHasher as _;

/// The file id of a sticker or GIF, so the same one shows once.
fn media_sha(m: &Message) -> Option<Vec<u8>> {
    let raw = crate::wa::decode_raw(m)?;
    let b = raw.get_base_message();
    b.sticker_message.as_option().and_then(|s| s.file_sha256.clone()).or_else(|| b.video_message.as_option().and_then(|v| v.file_sha256.clone()))
}

impl KestrelApp {
    // ---------------------------------------------------------------- lists

    /// Keep the chat lists fresh (they change on the phone too).
    pub(super) fn lists_tick(&mut self) {
        if !matches!(self.conn, ConnState::Connected { .. }) {
            return;
        }
        if self.more.lists_at.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
            return;
        }
        self.more.lists_at = Some(Instant::now());
        let core = self.core.clone();
        let (tx, ctx) = (self.done_tx.clone(), self.wake.clone());
        self.core.rt.spawn(async move {
            if let Ok(lists) = core.wa.lists(&core).await {
                let _ = tx.send(Box::new(move |app: &mut KestrelApp| {
                    app.more.lists = lists;
                    if app.filter == Filter::List {
                        app.chats_dirty = true;
                    }
                }));
                ctx.request_repaint();
            }
        });
    }

    pub(super) fn reload_lists(&mut self) {
        self.more.lists_at = None;
    }

    /// Chips for your lists after All / Unread / Favorites / Groups, and "+" for a new one.
    pub(super) fn list_chips(&mut self, ui: &mut egui::Ui) {
        let lists = self.more.lists.clone();
        for l in &lists {
            let on = self.filter == Filter::List && self.more.cur_list.as_deref() == Some(l.id.as_str());
            let r = chip(ui, &l.name, on);
            if r.clicked() {
                self.filter = Filter::List;
                self.more.cur_list = Some(l.id.clone());
                self.chats_dirty = true;
            }
            // the list you're in shows an arrow for its menu; any list opens it on right-click
            let mut menu = |ui: &mut egui::Ui| {
                if btn(ui, tr("Edit list name")).clicked() {
                    self.dialog = Some(Dialog::More(MoreDialog::RenameList { id: l.id.clone(), name: l.name.clone() }));
                }
                if danger_btn(ui, tr("Delete list")).clicked() {
                    let (core, id) = (self.core.clone(), l.id.clone());
                    self.task(async move { core.wa.delete_list(&id).await }, |app, _| {
                        app.filter = Filter::All;
                        app.chats_dirty = true;
                        app.reload_lists();
                    });
                }
            };
            rmenu(&r, |ui| menu(ui));
            if on {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(18.0, 28.0), Sense::hover());
                let a = ui.interact(rect, uid(("list_arrow", &l.id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).tip(tr("Edit or delete this list"));
                paint_icon(ui.painter(), Icon::Chevron, Rect::from_center_size(rect.center(), Vec2::splat(11.0)), if a.hovered() { TEXT() } else { MUTED() });
                menu_of(&a).show(|ui| menu(ui));
            }
        }
        if chip(ui, "+", false).tip(tr("New list")).clicked() {
            self.dialog = Some(Dialog::More(MoreDialog::NewList { name: String::new(), query: String::new(), picked: Vec::new() }));
        }
    }

    pub(super) fn filter_list(&self, chats: &mut Vec<Chat>) {
        let ids: HashSet<&str> = self
            .more
            .cur_list
            .as_ref()
            .and_then(|id| self.more.lists.iter().find(|l| &l.id == id))
            .map(|l| l.chats.iter().map(String::as_str).collect())
            .unwrap_or_default();
        chats.retain(|c| ids.contains(c.jid.as_str()));
    }

    pub(super) fn set_in_list(&mut self, list: &str, chat: &str, on: bool) {
        let (core, l, c) = (self.core.clone(), list.to_string(), chat.to_string());
        // show it at once; the next refresh confirms it
        if let Some(x) = self.more.lists.iter_mut().find(|x| x.id == list) {
            x.chats.retain(|j| j != chat);
            if on {
                x.chats.push(chat.to_string());
            }
        }
        self.chats_dirty = true;
        self.task(async move { core.wa.set_in_list(&core, &l, &c, on).await }, |app, _| app.reload_lists());
    }

    // ---------------------------------------------------------------- link preview while typing

    /// Above the message box: the preview of the link you are typing, with ✕ to send without it.
    pub(super) fn link_preview_bar(&mut self, ui: &mut egui::Ui) {
        let link = if self.core.cfg().link_previews && self.editing.is_none() { crate::more::first_link(&self.composer) } else { None };
        let Some(url) = link.filter(|u| self.more.preview_off.as_deref() != Some(u.as_str())) else {
            self.more.preview = None;
            return;
        };
        if self.more.preview.as_ref().map(|p| p.url.as_str()) != Some(url.as_str()) {
            self.more.preview = Some(ComposePreview { url: url.clone(), state: PrevState::Waiting(Instant::now()) });
        }
        let Some(p) = self.more.preview.as_mut() else { return };
        if let PrevState::Waiting(t) = p.state {
            if t.elapsed() < Duration::from_millis(700) {
                ui.ctx().request_repaint_after(Duration::from_millis(150));
                return;
            }
            p.state = PrevState::Loading;
            let (u, tx, ctx) = (url.clone(), self.done_tx.clone(), self.wake.clone());
            self.core.rt.spawn(async move {
                let u2 = u.clone();
                let res = tokio::task::spawn_blocking(move || crate::more::fetch_preview(&u2)).await.ok().and_then(|r| r.ok());
                let _ = tx.send(Box::new(move |app: &mut KestrelApp| {
                    let Some(p) = app.more.preview.as_mut().filter(|p| p.url == u) else { return };
                    p.state = match res {
                        Some(lp) => {
                            let tex = image::load_from_memory(&lp.thumb).ok().map(|img| {
                                let rgba = img.to_rgba8();
                                let ci = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
                                app.egui_ctx.load_texture("compose-link", ci, egui::TextureOptions::LINEAR)
                            });
                            PrevState::Ready(lp, tex)
                        }
                        None => PrevState::Failed,
                    };
                }));
                ctx.request_repaint();
            });
        }
        let (title, desc, tex) = match &p.state {
            PrevState::Ready(lp, tex) => (lp.title.clone(), lp.description.clone(), tex.clone()),
            PrevState::Loading => (tr("Loading preview…").to_string(), url.clone(), None),
            _ => return,
        };
        let mut close = false;
        Frame::new().fill(RAISED()).corner_radius(10).inner_margin(Margin::same(8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            hrow(ui, |ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
                match &tex {
                    Some(t) => {
                        let ts = t.resolution_vec2();
                        let s = ts.x.min(ts.y);
                        let uv = Rect::from_center_size(Pos2::new(0.5, 0.5), Vec2::new(s / ts.x, s / ts.y));
                        egui::Image::from_texture(t).uv(uv).corner_radius(6).paint_at(ui, r);
                    }
                    None => {
                        ui.painter().rect_filled(r, 6, LINE());
                        paint_icon(ui.painter(), Icon::External, r.shrink(20.0), MUTED());
                    }
                }
                ui.with_layout(col_layout(), |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let w = (ui.available_width() - 40.0).max(60.0);
                    ui.add(egui::Label::new(truncated(ui.painter(), &title, FontId::proportional(14.0), TEXT(), w)));
                    if !desc.is_empty() {
                        ui.add(egui::Label::new(truncated(ui.painter(), &desc, FontId::proportional(12.5), MUTED(), w)));
                    }
                    let host = url.split("://").last().unwrap_or(&url).split('/').next().unwrap_or("").to_string();
                    label(ui, &host, 12.0, MUTED());
                });
                farrow(ui, |ui| {
                    if icon_button(ui, Icon::Close, tr("Send without preview")).clicked() {
                        close = true;
                    }
                });
            });
        });
        ui.add_space(8.0);
        if close {
            self.more.preview_off = Some(url);
            self.more.preview = None;
        }
    }

    /// The fetched preview for `text`, if it's ready (used when sending).
    pub(super) fn take_preview_for(&mut self, text: &str) -> Option<LinkPreview> {
        let p = self.more.preview.take()?;
        self.more.preview_off = None;
        match p.state {
            PrevState::Ready(lp, _) if text.contains(&p.url) => Some(lp),
            _ => None,
        }
    }

    // ---------------------------------------------------------------- emoji / GIF / sticker panel

    /// Tabs: emoji, GIFs and stickers (from your chats — click one to send it again).
    pub(super) fn emoji_panel(&mut self, ui: &mut egui::Ui) -> Option<&'static str> {
        ui.set_width(340.0);
        hrow(ui, |ui| {
            // the panel opens in a popup, whose style has almost no button padding
            ui.spacing_mut().button_padding = Vec2::new(12.0, 4.0);
            ui.spacing_mut().item_spacing.x = 6.0;
            for (i, t) in [(0u8, "Emoji"), (1, "GIFs"), (2, "Stickers")] {
                if chip(ui, tr(t), self.more.panel_tab == i).clicked() {
                    self.more.panel_tab = i;
                }
            }
        });
        ui.add_space(6.0);
        if self.more.panel_tab == 0 {
            return self.emoji_grid(ui, 270.0);
        }
        if self.more.recent.is_none() {
            let store = &self.core.store;
            let mut seen = HashSet::new();
            let gifs: Vec<Message> = store
                .recent_kind("video", 600)
                .unwrap_or_default()
                .into_iter()
                .filter(|m| media_info(m).kind == MediaKind::Gif)
                .filter(|m| seen.insert(media_sha(m).unwrap_or_else(|| m.id.clone().into_bytes())))
                .take(60)
                .collect();
            let stickers: Vec<Message> = store
                .recent_kind("sticker", 600)
                .unwrap_or_default()
                .into_iter()
                .filter(|m| seen.insert(media_sha(m).unwrap_or_else(|| m.id.clone().into_bytes())))
                .take(60)
                .collect();
            self.more.recent = Some((gifs, stickers));
        }
        let (gifs, stickers) = self.more.recent.clone().unwrap_or_default();
        let items = if self.more.panel_tab == 1 { gifs } else { stickers };
        if items.is_empty() {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| {
                para(ui, if self.more.panel_tab == 1 { tr("GIFs you send and receive show up here.") } else { tr("Stickers you send and receive show up here.") }, 13.5, MUTED());
            });
            ui.add_space(20.0);
            return None;
        }
        let ctx = ui.ctx().clone();
        let mut send: Option<Message> = None;
        ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::splat(4.0);
                let side = if self.more.panel_tab == 1 { 104.0 } else { 78.0 };
                for m in &items {
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
                    if !ui.is_rect_visible(r) {
                        continue;
                    }
                    let info = media_info(m);
                    let tex = if self.more.panel_tab == 2 {
                        match self.media.full(&ctx, &self.core, m) {
                            Some(Tex::Ready(t)) => Some(t.clone()),
                            _ => None,
                        }
                    } else {
                        match self.media.thumb(&ctx, m, info.thumb.clone()) {
                            Some(Tex::Ready(t)) => Some(t.clone()),
                            _ => None,
                        }
                    };
                    if resp.hovered() {
                        ui.painter().rect_filled(r, 8, HOVER());
                    }
                    match tex {
                        Some(t) => {
                            let ts = t.resolution_vec2();
                            if self.more.panel_tab == 1 {
                                let s = ts.x.min(ts.y);
                                let uv = Rect::from_center_size(Pos2::new(0.5, 0.5), Vec2::new(s / ts.x, s / ts.y));
                                egui::Image::from_texture(&t).uv(uv).corner_radius(6).paint_at(ui, r.shrink(2.0));
                                ui.painter().text(r.left_bottom() + Vec2::new(6.0, -6.0), Align2::LEFT_BOTTOM, "GIF", FontId::proportional(10.5), Color32::WHITE);
                            } else {
                                let k = (r.width() - 8.0) / ts.x.max(ts.y);
                                egui::Image::from_texture(&t).paint_at(ui, Rect::from_center_size(r.center(), ts * k));
                            }
                        }
                        None => {
                            ui.painter().rect_filled(r.shrink(2.0), 6, RAISED());
                        }
                    }
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        send = Some(m.clone());
                    }
                }
            });
        });
        if let (Some(m), Some(jid)) = (send, self.selected.clone()) {
            let (core, quote) = (self.core.clone(), self.reply_to.take());
            self.spawn(async move { core.wa.send_again(&core, &jid, &m, quote.as_ref()).await.map(|_| ()) });
            self.scroll_bottom = true;
            ui.close();
        }
        None
    }

    // ---------------------------------------------------------------- contact info extras

    /// "Add contact" for numbers you haven't saved, and the groups you share.
    pub(super) fn contact_extras(&mut self, ui: &mut egui::Ui, jid: &str) {
        if self.core.store.contact_name(jid).is_none() && jid.ends_with("@s.whatsapp.net") {
            info_block(ui, |ui| {
                if btn(ui, &format!("+  {}", tr("Add contact"))).clicked() {
                    self.dialog = Some(Dialog::More(MoreDialog::AddContact { jid: jid.to_string(), first: String::new(), last: String::new() }));
                }
            });
        }
    }

    /// "N groups in common", below the chat settings like WhatsApp.
    pub(super) fn groups_in_common(&mut self, ui: &mut egui::Ui, jid: &str) {
        if !self.more.common.contains_key(jid) && matches!(self.conn, ConnState::Connected { .. }) {
            self.more.common.insert(jid.to_string(), None);
            let (core, j) = (self.core.clone(), jid.to_string());
            let j2 = j.clone();
            self.task(async move { core.wa.groups_in_common(&core, &j).await }, move |app, v| {
                app.more.common.insert(j2, Some(v));
            });
        }
        let Some(Some(groups)) = self.more.common.get(jid).cloned() else { return };
        if groups.is_empty() {
            return;
        }
        let mut open = None;
        info_block(ui, |ui| {
            let title = if groups.len() == 1 { tr("1 group in common").to_string() } else { format!("{} {}", groups.len(), tr("groups in common")) };
            label(ui, &title, 13.0, MUTED());
            ui.add_space(4.0);
            for (gj, gn) in groups.iter().take(30) {
                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(r, 8, HOVER());
                }
                let mx = |x: f32| if he() { r.left() + r.right() - x } else { x };
                self.avatar_at(ui, Pos2::new(mx(r.left() + 20.0), r.center().y), 16.0, gn, gj);
                let g = truncated(ui.painter(), gn, FontId::proportional(14.5), TEXT(), r.width() - 60.0);
                let x = if he() { mx(r.left() + 46.0) - g.size().x } else { r.left() + 46.0 };
                ui.painter().galley(Pos2::new(x, r.center().y - g.size().y / 2.0), g, TEXT());
                if resp.clicked() {
                    open = Some(gj.clone());
                }
            }
        });
        if let Some(j) = open {
            self.open_chat(j);
        }
    }

    // ---------------------------------------------------------------- status extras

    pub(super) fn status_muted_set(&mut self) -> HashSet<String> {
        if self.more.status_muted.is_none() {
            self.more.status_muted = Some(self.core.store.status_muted_jids().unwrap_or_default().into_iter().collect());
        }
        self.more.status_muted.clone().unwrap_or_default()
    }

    /// Pick a photo or video for your status.
    pub(super) fn pick_status_media(&self) {
        let done = self.done_tx.clone();
        std::thread::spawn(move || {
            let Some(path) = rfd::FileDialog::new().add_filter("Photos & videos", &["jpg", "jpeg", "png", "webp", "mp4", "mov", "m4v", "3gp"]).pick_file() else { return };
            let _ = done.send(Box::new(move |app: &mut KestrelApp| app.dialog = Some(Dialog::More(MoreDialog::MediaStatus { path, caption: String::new() }))));
        });
    }

    /// Quick reactions under someone's status, and mute for their updates.
    pub(super) fn status_actions(&mut self, ui: &mut egui::Ui, m: &Message, area: Rect, w: f32) {
        let muted = self.status_muted_set().contains(&m.sender);
        // mute / unmute, top right
        let mx = if he() { area.center().x - w / 2.0 } else { area.center().x + w / 2.0 - 120.0 };
        let mr = Rect::from_min_size(Pos2::new(mx, area.top() + 26.0), Vec2::new(120.0, 26.0));
        let resp = ui.interact(mr, uid("status_mute"), Sense::click());
        let txt = if muted { tr("Unmute") } else { tr("Mute") };
        ui.painter().rect_filled(mr, 13, if resp.hovered() { Color32::from_white_alpha(40) } else { Color32::from_white_alpha(20) });
        bidi_text(ui.painter(), mr.center(), Align2::CENTER_CENTER, txt, FontId::proportional(13.0), Color32::WHITE);
        if resp.tip(tr("Hide this contact's status updates")).clicked() {
            let (core, j) = (self.core.clone(), m.sender.clone());
            self.task(async move { core.wa.mute_status(&core, &j, !muted).await }, move |app, _| {
                app.more.status_muted = None;
                app.notify(if muted { tr("Status updates unmuted") } else { tr("Status updates muted") });
            });
        }
        // reactions, just above the reply box
        let row = Rect::from_center_size(Pos2::new(area.center().x, area.bottom() - 86.0), Vec2::new(6.0 * 44.0, 40.0));
        for (i, e) in QUICK_REACTIONS.iter().enumerate() {
            let r = Rect::from_min_size(row.min + Vec2::new(i as f32 * 44.0, 0.0), Vec2::splat(40.0));
            let resp = ui.interact(r, uid(("status_react", i)), Sense::click());
            if resp.hovered() {
                ui.painter().circle_filled(r.center(), 20.0, Color32::from_white_alpha(40));
            }
            ui.painter().text(r.center(), Align2::CENTER_CENTER, *e, FontId::proportional(22.0), Color32::WHITE);
            if resp.clicked() {
                let (core, mm, emoji) = (self.core.clone(), m.clone(), e.to_string());
                self.task(async move { core.wa.react_status(&mm, &emoji).await }, |app, _| app.notify(tr("Sent")));
            }
        }
    }

    // ---------------------------------------------------------------- events

    /// Going / Maybe / Not going under an event.
    pub(super) fn event_rsvp(&mut self, ui: &mut egui::Ui, m: &Message) {
        let mine = self.core.store.votes(&m.chat_jid, &m.id).unwrap_or_default().into_iter().find(|(v, _)| v == "me").and_then(|(_, o)| o.into_iter().next()).unwrap_or_default();
        ui.add_space(4.0);
        hrow(ui, |ui| {
            for (n, key, t) in [(1u8, "going", "Going"), (3, "maybe", "Maybe"), (2, "not_going", "Not going")] {
                if chip(ui, tr(t), mine == key).clicked() {
                    let (core, mm) = (self.core.clone(), m.clone());
                    self.task(async move { core.wa.respond_event(&core, &mm, n).await }, |app, _| {
                        app.msgs_dirty = true;
                        app.notify(tr("Response sent"));
                    });
                }
            }
        });
    }

    // ---------------------------------------------------------------- badges

    /// Someone reacted to one of your messages.
    pub(super) fn on_reaction(&mut self, chat: &str, sender: &str, emoji: &str, text: &str) {
        let open = self.selected.as_deref() == Some(chat) && self.focused;
        if open {
            let _ = self.core.store.set_reacted(chat, "");
        } else {
            self.more.reacted.insert(chat.to_string(), emoji.to_string());
        }
        self.chats_dirty = true;
        let cfg = self.core.cfg();
        if open || !cfg.notifications || !cfg.notify_reactions {
            return;
        }
        if self.core.store.get_chat(chat).ok().flatten().is_some_and(|c| c.is_muted()) {
            return;
        }
        let who = self.core.person(sender).title();
        let body = if cfg.notification_previews && !text.is_empty() {
            format!("{} {emoji} {} \"{}\"", tr("Reacted"), tr("to:"), text.chars().take(80).collect::<String>())
        } else {
            format!("{} {emoji}", tr("Reacted"))
        };
        show_toast(who, body, cfg.notification_sound);
    }

    /// @mention and reaction marks for the chat list.
    /// Spell check in the message box (red wavy lines; right-click a word for
    /// suggestions) and "Replace text with emoji" as you type.
    pub(super) fn composer_spelling(&mut self, ui: &egui::Ui, edited: &super::editbox::Edited, id: Id) {
        let (out, shown) = (&edited.out, &edited.shown);
        let (emoji, spell) = {
            let c = self.core.cfg();
            (c.emoji_replace, c.spell_check)
        };
        if emoji && out.response.changed() {
            let n = self.composer.chars().count();
            let at_end = out.cursor_range.is_none_or(|r| r.primary.index.0 == n);
            if at_end {
                if let Some(t) = crate::spell::replace_last_emoticon(&self.composer, " ") {
                    self.composer = t;
                    let mut st = out.state.clone();
                    st.cursor.set_char_range(Some(egui::text::CCursorRange::one(rich::ccursor(self.composer.chars().count()))));
                    st.store(ui.ctx(), id);
                }
            }
        }
        if !spell || self.composer.trim().is_empty() {
            self.more.spell_pick = None;
            super::smallui::edit_menu(&out.response, &self.composer, |_| {});
            return;
        }
        // the word still being typed isn't judged yet
        let typing = if self.composer.ends_with(char::is_alphanumeric) {
            self.composer.rsplit(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '’')).next().unwrap_or("").to_string()
        } else {
            String::new()
        };
        let spans = super::text::misspelled_spans(shown, &typing);
        // where TextEdit paints the galley: right-aligned (Hebrew) galleys start left of 0
        let off = out.galley_pos.to_vec2() - Vec2::new(shown.rect.left(), 0.0);
        let p = ui.painter().with_clip_rect(out.text_clip_rect);
        for sp in &spans {
            super::text::squiggle(&p, sp.rect.left() + off.x, sp.rect.right() + off.x, sp.baseline + off.y + 2.5);
        }
        if out.response.secondary_clicked() {
            self.more.spell_pick = out.response.interact_pointer_pos().and_then(|pos| {
                let local = pos - off;
                let i = spans.iter().position(|s| s.rect.expand(2.0).contains(local))?;
                let w = spans[i].word.clone();
                let k = spans[..i].iter().filter(|s| s.word == w).count();
                let sugg = crate::spell::suggestions(&w, 5);
                Some((w, k, sugg))
            });
        }
        let Some((w, k, sugg)) = self.more.spell_pick.clone() else {
            super::smallui::edit_menu(&out.response, &self.composer, |_| {});
            return;
        };
        let (mut fix, mut done) = (None, false);
        super::smallui::edit_menu(&out.response, &self.composer, |ui| {
            if sugg.is_empty() {
                label(ui, tr("No suggestions"), 13.0, MUTED());
            }
            for s in &sugg {
                if btn(ui, s).clicked() {
                    fix = Some(s.clone());
                }
            }
            ui.separator();
            if btn(ui, tr("Add to dictionary")).clicked() {
                crate::spell::add(&w);
                done = true;
            }
            if btn(ui, tr("Ignore")).clicked() {
                crate::spell::ignore(&w);
                done = true;
            }
            ui.separator();
        });
        if let Some(s) = fix {
            self.composer = crate::spell::replace_word(&self.composer, &w, k, &s);
            done = true;
        }
        if done {
            self.more.spell_pick = None;
        }
    }

    /// Your own user parts (phone number and hidden LID), as they appear in @mentions.
    pub(super) fn my_users(&self) -> Vec<String> {
        let mut me: Vec<String> = Vec::new();
        if let Ok(c) = self.core.wa.client() {
            for j in [c.pn(), c.lid()].into_iter().flatten() {
                me.push(j.user.to_string());
            }
        }
        if cfg!(debug_assertions) {
            if let Ok(n) = std::env::var("KESTREL_FAKE_ME") {
                me.push(n);
            }
        }
        me
    }

    /// "Notify for: Highlights": a mention of you, a reply to one of your
    /// messages, or a message from someone in your address book.
    pub(super) fn is_highlight(&self, m: &Message) -> bool {
        let me = self.my_users();
        if me.iter().any(|u| !u.is_empty() && m.text.contains(&format!("@{u}"))) {
            return true;
        }
        if !m.quoted_id.is_empty() {
            let user = m.quoted_sender.split(['@', ':']).next().unwrap_or("");
            if me.iter().any(|u| !u.is_empty() && u == user) {
                return true;
            }
            if self.core.store.find_message(&m.chat_jid, &m.quoted_id).ok().flatten().is_some_and(|q| q.from_me) {
                return true;
            }
        }
        self.core.store.is_saved_contact(&m.sender)
    }

    pub(super) fn refresh_marks(&mut self) {
        let me = self.my_users();
        self.more.mention_chats = self.core.store.mention_chats(&me).unwrap_or_default().into_iter().collect();
        self.more.reacted = self.core.store.reacted_chats().unwrap_or_default().into_iter().collect();
    }

    /// Opening a chat clears its reaction mark.
    pub(super) fn clear_marks(&mut self, jid: &str) {
        if self.more.reacted.remove(jid).is_some() {
            let _ = self.core.store.set_reacted(jid, "");
        }
        self.more.recent = None;
        self.more.preview = None;
        self.more.preview_off = None;
    }

    // ---------------------------------------------------------------- app lock

    pub(super) fn lock_tick(&mut self, ui: &egui::Ui) {
        let cfg = self.core.cfg();
        if cfg!(debug_assertions) && std::env::var("KESTREL_FAKE_LOCK").is_ok() {
            self.more.locked = true;
            return;
        }
        if !self.more.lock_checked {
            self.more.lock_checked = true;
            if !cfg.app_lock.is_empty() {
                self.lock_now();
            }
        }
        if cfg.app_lock.is_empty() {
            self.more.locked = false;
            return;
        }
        // not in the middle of a call: nobody touches the mouse while talking
        if !self.more.locked && crate::calls::active().is_none() && cfg.app_lock_minutes > 0 && idle_secs() >= cfg.app_lock_minutes as u64 * 60 {
            self.lock_now();
        }
        if !self.more.locked && ui.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::ALT, Key::L)) {
            self.lock_now();
        }
        if !self.more.locked {
            ui.ctx().request_repaint_after(Duration::from_secs(30));
        }
    }

    pub(super) fn lock_now(&mut self) {
        if self.core.cfg().app_lock.is_empty() {
            return;
        }
        self.more.locked = true;
        self.more.lock_input.clear();
        self.more.lock_error = false;
        self.viewer = None;
        self.camera = None;
        self.pdf = None;
    }

    /// Everything hidden until the password is entered.
    pub(super) fn lock_screen(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::no_frame().frame(Frame::new().fill(BG())).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() / 2.0 - 150.0).max(20.0));
                let (r, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
                logo(ui.painter(), r);
                ui.add_space(16.0);
                label(ui, tr("Kestrel is locked"), 22.0, TEXT());
                ui.add_space(6.0);
                label(ui, tr("Enter your password to unlock"), 14.0, MUTED());
                ui.add_space(16.0);
                let resp = ui.add(TextEdit::singleline(&mut self.more.lock_input).password(true).desired_width(260.0).margin(Margin::symmetric(12, 9)).hint_text(tr("Password")));
                resp.request_focus();
                if self.more.lock_error {
                    ui.add_space(6.0);
                    label(ui, tr("Wrong password"), 13.0, DANGER);
                }
                ui.add_space(12.0);
                let go = primary_button(ui, tr("Unlock")).clicked() || (resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
                if go {
                    if check_lock(&self.core.cfg().app_lock, &self.more.lock_input) {
                        self.more.locked = false;
                        self.more.lock_input.clear();
                    } else {
                        self.more.lock_error = true;
                        self.more.lock_input.clear();
                    }
                }
            });
        });
    }

    // ---------------------------------------------------------------- settings

    /// Wallpaper and link previews (Chats section).
    pub(super) fn chat_settings_extra(&mut self, ui: &mut egui::Ui) {
        let cfg = self.core.cfg();
        let mut v = cfg.link_previews;
        if toggle_row(ui, tr("Link previews (also when you send a link)"), &mut v) {
            self.core.update_config(|c| c.link_previews = v);
            let core = self.core.clone();
            self.spawn(async move { core.wa.set_link_previews(v).await });
        }
        let mut v = cfg.emoji_replace;
        if toggle_row(ui, tr("Replace text with emoji (:) becomes 🙂)"), &mut v) {
            self.core.update_config(|c| c.emoji_replace = v);
        }
        let mut v = cfg.spell_check;
        if toggle_row(ui, tr("Check spelling while typing"), &mut v) {
            self.core.update_config(|c| c.spell_check = v);
        }
        if cfg.spell_check {
            para(ui, tr("Uses Windows' own dictionaries for the languages installed on this PC. Right-click an underlined word for suggestions."), 12.5, MUTED());
        }
        let mut v = cfg.suggest_replies;
        if toggle_row(ui, tr("Suggest my quick replies when a message fits one"), &mut v) {
            self.core.update_config(|c| c.suggest_replies = v);
        }
        let mut v = cfg.biz_buttons;
        if toggle_row(ui, tr("Allow WhatsApp Business buttons in message boxes"), &mut v) {
            self.core.update_config(|c| c.biz_buttons = v);
        }
        if v {
            para(ui, tr("These are made for business accounts. From a personal number they may not show on every phone, and WhatsApp may limit numbers that use them. Polls and numbered lists always work."), 12.5, MUTED());
        }
        ui.add_space(6.0);
        label(ui, tr("Chat wallpaper"), 14.0, TEXT());
        wrap_row(ui, |ui| {
            for (name, dark, lightc) in WALLPAPERS {
                let (r, resp) = ui.allocate_exact_size(Vec2::new(46.0, 34.0), Sense::click());
                let fill = if dark == 0 { BG() } else { rgb(if light() { lightc } else { dark }) };
                ui.painter().rect_filled(r, 6, fill);
                let on = cfg.wallpaper == name || (cfg.wallpaper.is_empty() && name == "Default");
                ui.painter().rect_stroke(r, 6, Stroke::new(if on { 2.5 } else { 1.0 }, if on { ACCENT() } else { LINE() }), egui::StrokeKind::Inside);
                if resp.tip(tr(name)).clicked() {
                    self.core.update_config(|c| c.wallpaper = name.to_string());
                }
            }
        });
    }

    /// Sounds and reaction alerts (Notifications section).
    pub(super) fn notification_settings_extra(&mut self, ui: &mut egui::Ui) {
        let cfg = self.core.cfg();
        let mut v = cfg.notification_sound;
        if toggle_row(ui, tr("Play a sound for new messages"), &mut v) {
            self.core.update_config(|c| c.notification_sound = v);
        }
        let mut v = cfg.notify_reactions;
        if toggle_row(ui, tr("Notify me when someone reacts to my messages"), &mut v) {
            self.core.update_config(|c| c.notify_reactions = v);
        }
        let mut v = cfg.tray;
        if toggle_row(ui, tr("Keep running next to the clock when I close the window"), &mut v) {
            self.core.update_config(|c| c.tray = v);
        }
        if v {
            para(ui, tr("Messages, flows and agents go on working. Click the Kestrel icon next to the clock to open it again, or right-click it to quit."), 12.5, MUTED());
        }
        ui.add_space(6.0);
        label(ui, tr("Ringtone for incoming calls"), 14.0, TEXT());
        wrap_row(ui, |ui| {
            for (v, t) in crate::ringtone::TONES {
                let on = cfg.ringtone == v || (v == "classic" && !crate::ringtone::TONES.iter().any(|(x, _)| *x == cfg.ringtone));
                if chip(ui, tr(t), on).clicked() {
                    self.core.update_config(|c| c.ringtone = v.to_string());
                    crate::ringtone::play_once(v, &self.core.data_dir);
                }
            }
        });
        para(ui, tr("Click one to hear it."), 12.5, MUTED());
    }

    /// Settings → Video & voice.
    pub(super) fn call_settings(&mut self, ui: &mut egui::Ui) {
        if self.call_ui.devices.is_none() {
            self.load_devices();
        }
        card(ui, |ui| ui.with_layout(col_layout(), |ui| {
            self.device_pickers(ui, false);
            if btn(ui, tr("Look for new devices")).clicked() {
                self.load_devices();
            }
            ui.add_space(4.0);
            para(ui, tr("The camera only turns on in a video call or when you take a photo."), 12.5, MUTED());
        }));
    }

    /// Default message timer and app lock.
    pub(super) fn privacy_settings_extra(&mut self, ui: &mut egui::Ui) {
        let cfg = self.core.cfg();
        // who sees my status: set on the phone, followed when posting from here
        card(ui, |ui| {
            ui.with_layout(col_layout(), |ui| {
                label(ui, tr("Status privacy"), 14.0, TEXT());
                let now = match self.core.wa.status_privacy() {
                    None => tr("My contacts (your phone's setting hasn't synced yet)").to_string(),
                    Some((1, p)) => format!("{} · {} {}", tr("My contacts except…"), p.len(), tr("excluded")),
                    Some((0 | 3 | 4, p)) => format!("{} · {} {}", tr("Only share with…"), p.len(), tr("people")),
                    Some(_) => tr("My contacts").to_string(),
                };
                label(ui, &now, 13.5, ACCENT());
                para(ui, tr("Statuses you post from Kestrel go to the same people."), 12.5, MUTED());
                if btn(ui, tr("Change")).clicked() {
                    self.open_status_privacy();
                }
            });
        });
        ui.add_space(10.0);
        card(ui, |ui| {
            ui.with_layout(col_layout(), |ui| {
                label(ui, tr("Default message timer"), 14.0, TEXT());
                para(ui, tr("New chats you start will have disappearing messages with this timer."), 12.5, MUTED());
                hrow(ui, |ui| {
                    for (secs, t) in [(0u32, "Off"), (24 * 3600, "24 hours"), (7 * 24 * 3600, "7 days"), (90 * 24 * 3600, "90 days")] {
                        if chip(ui, tr(t), cfg.default_timer == secs).clicked() {
                            let core = self.core.clone();
                            self.task(async move { core.wa.client()?.set_default_disappearing_mode(secs).await.map_err(|e| anyhow::anyhow!("{e}")) }, move |app, _| {
                                app.core.update_config(|c| c.default_timer = secs);
                            });
                        }
                    }
                });
                ui.add_space(10.0);
                label(ui, tr("App lock"), 14.0, TEXT());
                para(ui, tr("Ask for a password when Kestrel opens, and after you've been away. Ctrl+Alt+L locks it right away."), 12.5, MUTED());
                hrow(ui, |ui| {
                    if cfg.app_lock.is_empty() {
                        if btn(ui, tr("Set a password")).clicked() {
                            self.dialog = Some(Dialog::More(MoreDialog::AppLock { pass: String::new(), again: String::new() }));
                        }
                    } else {
                        if btn(ui, tr("Change password")).clicked() {
                            self.dialog = Some(Dialog::More(MoreDialog::AppLock { pass: String::new(), again: String::new() }));
                        }
                        if btn(ui, tr("Lock now")).clicked() {
                            self.lock_now();
                        }
                        if danger_btn(ui, tr("Turn off")).clicked() {
                            self.core.update_config(|c| c.app_lock.clear());
                        }
                    }
                });
                if !cfg.app_lock.is_empty() {
                    hrow(ui, |ui| {
                        label(ui, tr("Lock after"), 13.0, MUTED());
                        for (m, t) in [(1u32, "1 minute"), (15, "15 minutes"), (60, "1 hour"), (0, "Only at start")] {
                            if chip(ui, tr(t), cfg.app_lock_minutes == m).clicked() {
                                self.core.update_config(|c| c.app_lock_minutes = m);
                            }
                        }
                    });
                }
            });
        });
        ui.add_space(24.0);
    }

    // ---------------------------------------------------------------- dialogs

    /// Returns false when the dialog should close.
    pub(super) fn more_dialog(&mut self, ui: &mut egui::Ui, d: &mut MoreDialog) -> bool {
        let mut keep = true;
        match d {
            MoreDialog::NewList { name, query, picked } => {
                label(ui, tr("New list"), 18.0, TEXT());
                ui.add_space(10.0);
                text_field(ui, name, tr("List name, like Work or Family"), uid("ln"));
                ui.add_space(8.0);
                label(ui, tr("Add chats"), 13.0, MUTED());
                text_field(ui, query, tr("Search"), uid("lq"));
                let q = query.to_lowercase();
                ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for c in self.chats.iter().filter(|c| q.is_empty() || c.name.to_lowercase().contains(&q)).take(200) {
                        let mut on = picked.contains(&c.jid);
                        if toggle_row(ui, &c.name, &mut on) {
                            if on {
                                picked.push(c.jid.clone());
                            } else {
                                picked.retain(|j| j != &c.jid);
                            }
                        }
                    }
                });
                ui.add_space(10.0);
                farrow(ui, |ui| {
                    if !name.trim().is_empty() && primary_button(ui, tr("Create")).clicked() {
                        let (core, n, p) = (self.core.clone(), name.trim().to_string(), picked.clone());
                        self.task(async move { core.wa.create_list(&core, &n, &p).await }, |app, id| {
                            app.reload_lists();
                            app.filter = Filter::List;
                            app.more.cur_list = Some(id);
                            app.chats_dirty = true;
                        });
                        keep = false;
                    }
                    if btn(ui, tr("Cancel")).clicked() {
                        keep = false;
                    }
                });
            }
            MoreDialog::RenameList { id, name } => {
                label(ui, tr("Edit list name"), 18.0, TEXT());
                ui.add_space(10.0);
                text_field(ui, name, tr("List name"), uid("lrn"));
                ui.add_space(10.0);
                farrow(ui, |ui| {
                    if !name.trim().is_empty() && primary_button(ui, tr("Save")).clicked() {
                        let (core, i, n) = (self.core.clone(), id.clone(), name.trim().to_string());
                        self.task(async move { core.wa.rename_list(&i, &n).await }, |app, _| app.reload_lists());
                        keep = false;
                    }
                    if btn(ui, tr("Cancel")).clicked() {
                        keep = false;
                    }
                });
            }
            MoreDialog::AddContact { jid, first, last } => {
                // opened from "New contact" the number is typed here; from a chat it's known
                let typed = !jid.contains('@');
                label(ui, tr(if typed { "New contact" } else { "Add contact" }), 18.0, TEXT());
                ui.add_space(4.0);
                if typed {
                    text_field(ui, jid, tr("Phone number with country code"), uid("acp"));
                } else {
                    label(ui, &pretty_jid(jid), 14.0, MUTED());
                }
                ui.add_space(10.0);
                text_field(ui, first, tr("First name"), uid("acf"));
                text_field(ui, last, tr("Last name"), uid("acl"));
                para(ui, tr("Saved to your phone's contacts too."), 12.5, MUTED());
                ui.add_space(10.0);
                let digits: String = jid.chars().filter(|c| c.is_ascii_digit()).collect();
                let ready = !(first.trim().is_empty() && last.trim().is_empty()) && (!typed || digits.len() >= 7);
                farrow(ui, |ui| {
                    if ready && primary_button(ui, tr("Save")).clicked() {
                        let (core, j, f, l) = (self.core.clone(), jid.clone(), first.clone(), last.clone());
                        let (typed, digits) = (typed, digits.clone());
                        self.task(
                            async move {
                                let j = if typed {
                                    match core.wa.check_number(&digits).await? {
                                        Some(j) => j,
                                        None => anyhow::bail!("{}", tr("This number isn't on WhatsApp")),
                                    }
                                } else {
                                    j
                                };
                                core.wa.save_contact(&core, &j, &f, &l).await?;
                                Ok::<String, anyhow::Error>(j)
                            },
                            move |app, j: String| {
                                app.chats_dirty = true;
                                app.new_chat_dirty = true;
                                app.notify(tr("Contact saved"));
                                if typed {
                                    app.left = Left::Chats;
                                    app.open_chat(j);
                                }
                            },
                        );
                        keep = false;
                    }
                    if btn(ui, tr("Cancel")).clicked() {
                        keep = false;
                    }
                });
            }
            MoreDialog::About { text, emoji, secs } => keep = self.about_dialog(ui, text, emoji, secs),
            MoreDialog::NewChannel { name, description } => {
                label(ui, tr("Create channel"), 18.0, TEXT());
                ui.add_space(4.0);
                para(ui, tr("Channels are one-way: you post, followers read and react. Anyone with the link can follow."), 12.5, MUTED());
                ui.add_space(10.0);
                text_field(ui, name, tr("Channel name"), uid("chn"));
                text_field(ui, description, tr("Description (optional)"), uid("chd"));
                ui.add_space(10.0);
                farrow(ui, |ui| {
                    if !name.trim().is_empty() && primary_button(ui, tr("Create")).clicked() {
                        let (core, n, ds) = (self.core.clone(), name.trim().to_string(), description.trim().to_string());
                        self.task(async move { core.wa.create_channel(&n, &ds).await }, |app, _| {
                            app.chan.list_at = None;
                            app.notify(tr("Channel created"));
                        });
                        keep = false;
                    }
                    if btn(ui, tr("Cancel")).clicked() {
                        keep = false;
                    }
                });
            }
            MoreDialog::FindChannel { link, found, busy } => {
                label(ui, tr("Find a channel"), 18.0, TEXT());
                ui.add_space(4.0);
                para(ui, tr("Paste a channel link (whatsapp.com/channel/…)."), 12.5, MUTED());
                ui.add_space(10.0);
                let r = text_field(ui, link, "https://whatsapp.com/channel/…", uid("chf"));
                let go = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if let Some(c) = found.clone() {
                    ui.add_space(10.0);
                    card(ui, |ui| {
                        ui.with_layout(col_layout(), |ui| {
                            label(ui, &if c.verified { format!("{} ✔", c.name) } else { c.name.clone() }, 16.0, TEXT());
                            label(ui, &format!("{} {}", crate::chan::compact(c.followers), tr("followers")), 12.5, MUTED());
                            if !c.description.is_empty() {
                                para(ui, &c.description, 13.0, TEXT());
                            }
                        });
                    });
                }
                ui.add_space(10.0);
                farrow(ui, |ui| {
                    if let Some(c) = found.clone() {
                        if primary_button(ui, tr("Follow")).clicked() {
                            let (core, j) = (self.core.clone(), c.jid.clone());
                            let j2 = j.clone();
                            self.task(async move { core.wa.follow_channel(&j).await }, move |app, _| {
                                app.chan.list_at = None;
                                app.open_channel(&j2);
                                app.notify(tr("Following"));
                            });
                            keep = false;
                        }
                        if btn(ui, tr("View")).clicked() {
                            // Look before following, like WhatsApp's channel preview.
                            self.open_channel(&c.jid);
                            keep = false;
                        }
                    }
                    if (go || btn(ui, tr("Look up")).clicked()) && !link.trim().is_empty() && !*busy {
                        *busy = true;
                        let (core, l) = (self.core.clone(), link.trim().to_string());
                        let (errs, done) = (self.errors_tx.clone(), self.done_tx.clone());
                        self.core.rt.spawn(async move {
                            let res = core.wa.find_channel(&l).await;
                            let _ = done.send(Box::new(move |app: &mut KestrelApp| {
                                if let Some(Dialog::More(MoreDialog::FindChannel { found, busy, .. })) = &mut app.dialog {
                                    *busy = false;
                                    match res {
                                        Ok(c) => *found = Some(c),
                                        Err(e) => drop(errs.send(e.to_string())),
                                    }
                                }
                            }));
                        });
                    }
                    if *busy {
                        ui.spinner();
                    }
                    if btn(ui, tr("Cancel")).clicked() {
                        keep = false;
                    }
                });
            }
            MoreDialog::NewCommunity { name, description } => {
                label(ui, tr("New community"), 18.0, TEXT());
                ui.add_space(4.0);
                para(ui, tr("Bring related groups together, with an announcements group for everyone."), 12.5, MUTED());
                ui.add_space(10.0);
                text_field(ui, name, tr("Community name"), uid("cmn"));
                text_field(ui, description, tr("Description (optional)"), uid("cmd"));
                ui.add_space(10.0);
                farrow(ui, |ui| {
                    if !name.trim().is_empty() && primary_button(ui, tr("Create")).clicked() {
                        let (core, n, ds) = (self.core.clone(), name.trim().to_string(), description.trim().to_string());
                        self.task(async move { core.wa.create_community(&core, &n, &ds).await }, |app, _| {
                            app.communities_loaded = false;
                            app.notify(tr("Community created"));
                        });
                        keep = false;
                    }
                    if btn(ui, tr("Cancel")).clicked() {
                        keep = false;
                    }
                });
            }
            MoreDialog::AddGroups { community, name, query, picked } => {
                label(ui, &format!("{} · {name}", tr("Add groups")), 18.0, TEXT());
                ui.add_space(4.0);
                para(ui, tr("You can add groups where you're an admin."), 12.5, MUTED());
                text_field(ui, query, tr("Search"), uid("agq"));
                let q = query.to_lowercase();
                ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for c in self.chats.iter().filter(|c| c.is_group && c.jid != *community && (q.is_empty() || c.name.to_lowercase().contains(&q))).take(200) {
                        let mut on = picked.contains(&c.jid);
                        if toggle_row(ui, &c.name, &mut on) {
                            if on {
                                picked.push(c.jid.clone());
                            } else {
                                picked.retain(|j| j != &c.jid);
                            }
                        }
                    }
                });
                ui.add_space(10.0);
                farrow(ui, |ui| {
                    if !picked.is_empty() && primary_button(ui, tr("Add")).clicked() {
                        let (core, cj, p) = (self.core.clone(), community.clone(), picked.clone());
                        self.task(async move { core.wa.add_groups_to_community(&cj, &p).await }, |app, _| {
                            app.communities_loaded = false;
                            app.notify(tr("Groups added"));
                        });
                        keep = false;
                    }
                    if btn(ui, tr("Cancel")).clicked() {
                        keep = false;
                    }
                });
            }
            MoreDialog::MediaStatus { path, caption } => {
                label(ui, tr("Post to status"), 18.0, TEXT());
                ui.add_space(8.0);
                let ctx = ui.ctx().clone();
                if super::sendmedia::is_video(path) {
                    if let Some(Tex::Ready(t)) = self.media.video_thumb(&ctx, path) {
                        let ts = t.resolution_vec2();
                        let k = (400.0 / ts.x).min(260.0 / ts.y);
                        ui.add(egui::Image::from_texture(t).fit_to_exact_size(ts * k).corner_radius(8));
                    }
                } else if let Some(Tex::Ready(t)) = self.media.file(&ctx, path) {
                    let ts = t.resolution_vec2();
                    let k = (400.0 / ts.x).min(260.0 / ts.y);
                    ui.add(egui::Image::from_texture(t).fit_to_exact_size(ts * k).corner_radius(8));
                }
                ui.add_space(8.0);
                text_field(ui, caption, tr("Add a caption"), uid("stc"));
                para(ui, tr("Your saved contacts can see it for 24 hours."), 12.5, MUTED());
                ui.add_space(10.0);
                farrow(ui, |ui| {
                    if primary_button(ui, tr("Post")).clicked() {
                        let (core, p, c) = (self.core.clone(), path.clone(), caption.trim().to_string());
                        self.task(async move { core.wa.post_media_status(&core, &p, &c).await }, |app, _| {
                            app.status_dirty = true;
                            app.notify(tr("Posted"));
                        });
                        keep = false;
                    }
                    if btn(ui, tr("Cancel")).clicked() {
                        keep = false;
                    }
                });
            }
            MoreDialog::StatusPrivacy { mode, picked, query, found, found_q, note } => {
                label(ui, tr("Status privacy"), 18.0, TEXT());
                ui.add_space(4.0);
                para(ui, tr("Who can see my status updates"), 13.0, MUTED());
                ui.add_space(6.0);
                let fixed = note.is_some();
                for (k, t) in [(2, "My contacts"), (1, "My contacts except…"), (0, "Only share with…")] {
                    if radio_row(ui, tr(t), *mode == k) && !fixed && *mode != k {
                        *mode = k;
                        picked.clear();
                    }
                }
                if let Some(n) = note.as_deref() {
                    ui.add_space(6.0);
                    para(ui, n, 12.5, DANGER);
                }
                if *mode != 2 && !fixed {
                    ui.add_space(8.0);
                    let head = if *mode == 1 { tr("Hide my status from") } else { tr("Share my status with") };
                    label(ui, &format!("{head} · {} {}", picked.len(), tr("selected")), 13.0, MUTED());
                    text_field(ui, query, tr("Search"), uid("spq"));
                    if found_q.as_deref() != Some(query.as_str()) {
                        *found = self.core.store.people(query.trim(), 300).unwrap_or_default();
                        *found_q = Some(query.clone());
                    }
                    ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                        // the people already chosen first, then the rest
                        let canon = |j: &str| self.core.canon(j);
                        let mut rows: Vec<(String, String)> = picked.iter().map(|j| (j.clone(), self.core.display_name(j))).collect();
                        rows.extend(found.iter().filter(|c| !picked.contains(&canon(&c.jid))).map(|c| (canon(&c.jid), c.name.clone())));
                        for (j, n) in rows {
                            let mut on = picked.contains(&j);
                            let shown = if n.is_empty() || n == j.split('@').next().unwrap_or("") { super::text::phone_display(j.split('@').next().unwrap_or("")) } else { n };
                            if toggle_row(ui, &shown, &mut on) {
                                if on {
                                    picked.push(j);
                                } else {
                                    picked.retain(|x| x != &j);
                                }
                            }
                        }
                    });
                }
                ui.add_space(8.0);
                para(ui, tr("Changes to your privacy settings won't affect status updates that you've sent already."), 12.0, MUTED());
                ui.add_space(10.0);
                farrow(ui, |ui| {
                    let ok = !fixed && !(*mode == 0 && picked.is_empty());
                    if ok && primary_button(ui, tr("Save")).clicked() {
                        let (core, m, p) = (self.core.clone(), *mode, picked.clone());
                        self.task(async move { core.wa.set_status_privacy(&core, m, &p).await }, |app, _| app.notify(tr("Status privacy updated")));
                        keep = false;
                    }
                    if btn(ui, tr("Cancel")).clicked() {
                        keep = false;
                    }
                });
            }
            MoreDialog::GroupCall { group, video, picked, query } => keep = self.group_call_dialog(ui, group, video, picked, query),
            MoreDialog::CallLink { video, url, busy } => keep = self.call_link_dialog(ui, video, url, busy),
            MoreDialog::JoinCall { url } => keep = self.join_call_dialog(ui, url),
            MoreDialog::Box(b) => keep = self.box_dialog(ui, b),
            MoreDialog::AppLock { pass, again } => {
                label(ui, tr("App lock password"), 18.0, TEXT());
                ui.add_space(4.0);
                para(ui, tr("Kept only on this computer. If you forget it, unlink and link Kestrel again."), 12.5, MUTED());
                ui.add_space(10.0);
                ui.add(TextEdit::singleline(pass).password(true).hint_text(tr("Password")).desired_width(f32::INFINITY).margin(Margin::symmetric(10, 7)));
                ui.add(TextEdit::singleline(again).password(true).hint_text(tr("Repeat password")).desired_width(f32::INFINITY).margin(Margin::symmetric(10, 7)));
                let ok = pass.chars().count() >= 4 && pass == again;
                if !again.is_empty() && pass != again {
                    label(ui, tr("The passwords don't match"), 12.5, DANGER);
                }
                ui.add_space(10.0);
                farrow(ui, |ui| {
                    if ok && primary_button(ui, tr("Save")).clicked() {
                        let lock = make_lock(pass);
                        self.core.update_config(|c| c.app_lock = lock);
                        self.notify(tr("App lock is on"));
                        keep = false;
                    }
                    if btn(ui, tr("Cancel")).clicked() {
                        keep = false;
                    }
                });
            }
        }
        keep
    }
}

impl KestrelApp {
    /// Status ⋮ → Status privacy, or Settings → Privacy → Change: starts from the phone's setting.
    pub(super) fn open_status_privacy(&mut self) {
        let (mode, people, note) = match self.core.wa.status_privacy() {
            None if cfg!(debug_assertions) && std::env::var_os("KESTREL_SHOT").is_some() => (1, Vec::new(), None),
            None => (2, Vec::new(), Some(tr("Your phone's setting hasn't reached Kestrel yet. Open Status privacy on the phone once, then try again.").to_string())),
            Some((m @ (3 | 4), p)) => (m, p, Some(tr("Your status goes to close friends or a custom list. Change it on your phone.").to_string())),
            Some((m, p)) => (m, p, None),
        };
        let picked: Vec<String> = people.iter().map(|j| self.core.canon(j)).collect();
        self.dialog = Some(Dialog::More(MoreDialog::StatusPrivacy { mode, picked, query: String::new(), found: Vec::new(), found_q: None, note }));
    }

    /// Dev-only screens for offscreen checks (`KESTREL_OPEN=...`). True when `open` was one of them.
    pub(super) fn dev_more(&mut self, open: &str) -> bool {
        let (kind, rest) = open.split_once(':').unwrap_or((open, ""));
        let (a, b) = rest.split_once('|').unwrap_or((rest, ""));
        match kind {
            "lists" => {
                let groups: Vec<String> = self.chats.iter().filter(|c| c.is_group).map(|c| c.jid.clone()).take(2).collect();
                let mut work = groups.clone();
                work.push(a.to_string());
                self.more.lists = vec![
                    ChatList { id: "1".into(), name: "Work".into(), chats: work },
                    ChatList { id: "2".into(), name: "Family".into(), chats: vec![a.to_string()] },
                    ChatList { id: "3".into(), name: "Friends".into(), chats: groups },
                ];
                self.more.lists_at = Some(Instant::now() + Duration::from_secs(3600));
                self.filter = Filter::List;
                self.more.cur_list = Some("1".into());
                self.chats_dirty = true;
                if !b.is_empty() {
                    self.open_chat(b.to_string());
                }
            }
            "emoji" => {
                self.open_chat(a.to_string());
                self.open_emoji = true;
                self.more.panel_tab = b.parse().unwrap_or(1);
            }
            "compose" => {
                self.open_chat(a.to_string());
                self.composer = b.to_string();
                let thumb = std::fs::read(self.core.data_dir.join("media").join("trip.jpg")).ok().and_then(|bytes| {
                    let img = image::load_from_memory(&bytes).ok()?.thumbnail(300, 300);
                    let mut out = Vec::new();
                    img.to_rgb8().write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Jpeg).ok()?;
                    Some(out)
                });
                let url = crate::more::first_link(b).unwrap_or_default();
                let lp = LinkPreview { url: url.clone(), title: "Weekend trip — Galilee hikes and where to stay".into(), description: "Six easy trails, three cabins and a map of everything.".into(), thumb: thumb.unwrap_or_default() };
                let tex = image::load_from_memory(&lp.thumb).ok().map(|img| {
                    let rgba = img.to_rgba8();
                    let ci = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
                    self.egui_ctx.load_texture("compose-link", ci, egui::TextureOptions::LINEAR)
                });
                self.more.preview = Some(ComposePreview { url, state: PrevState::Ready(lp, tex) });
            }
            "camera" => {
                self.open_chat(a.to_string());
                self.demo_camera(b == "taken");
            }
            "ring" => crate::calls::demo_ring(a, false),
            "ringvideo" => crate::calls::demo_ring(a, true),
            "incall" => {
                self.open_chat(a.to_string());
                crate::calls::demo_active(a, false, &[]);
            }
            "videocall" => {
                self.open_chat(a.to_string());
                crate::calls::demo_active(a, true, &[]);
            }
            // groupcall:<group>|<person>,<person>…
            "groupcall" => {
                self.open_chat(a.to_string());
                crate::calls::demo_active(a, true, &b.split(',').filter(|p| !p.is_empty()).collect::<Vec<_>>());
            }
            "groupring" => {
                self.open_chat(a.to_string());
                self.start_call(a, false);
            }
            "calllink" => {
                self.view = View::Calls;
                self.dialog = Some(Dialog::More(MoreDialog::CallLink { video: true, url: (!a.is_empty()).then(|| "https://call.whatsapp.com/video/DemoLink12345678".to_string()), busy: false }));
            }
            // box:<chat>[|<n>]: the message box editor with a ready-made box
            "box" => {
                self.open_chat(a.to_string());
                self.dialog = Some(Dialog::More(MoreDialog::Box(super::boxui::demo_box(b.parse().unwrap_or(0)))));
            }
            // desk:<chat>, replies:<chat>, aitab:<n>: with demo data in this copy only
            "desk" | "replies" | "aitab" => {
                self.demo_desk();
                if kind == "aitab" {
                    self.view = View::Automations;
                    self.ai.tab = a.parse().unwrap_or(0);
                } else {
                    self.open_chat(a.to_string());
                    if kind == "desk" {
                        self.right = Right::Desk;
                    } else {
                        self.small.replies = Some((a.to_string(), ["Sure, 8pm works for me!", "Could we make it 8:30 instead?", "I can't tonight. How about tomorrow?"].map(|t| tr(t).to_string()).to_vec()));
                    }
                }
            }
            "joincall" => self.dialog = Some(Dialog::More(MoreDialog::JoinCall { url: "https://call.whatsapp.com/video/DemoLink12345678".into() })),
            "statusview" => {
                self.view = View::Status;
                self.status_view = Some((a.to_string(), 0, Instant::now()));
            }
            "settingsat" => {
                self.view = View::Settings;
                self.more.dev_scroll = a.parse().ok();
            }
            // settings section by index (0 profile … 9 help), for shots
            "settings" => {
                self.view = View::Settings;
                let (sec, at) = a.split_once('@').unwrap_or((a, ""));
                self.set_sec = sec.parse().unwrap_or(0).min(10);
                self.more.dev_scroll = at.parse().ok();
            }
            "callinfo" => {
                self.view = View::Calls;
                self.calls_ui_select(a);
            }
            "community" => {
                self.view = View::Communities;
                // offline shots have no communities: make one out of the demo groups
                if self.communities.is_empty() && std::env::var_os("KESTREL_OFFLINE").is_some() {
                    self.communities_loaded = true;
                    let name = |j: &str| self.chats.iter().find(|c| c.jid == j).map(|c| c.name.clone()).unwrap_or_else(|| "Parking".into());
                    let groups: Vec<(String, String)> = ["120363000000001@g.us", "120363000000002@g.us", "120363000000077@g.us"].iter().map(|j| (j.to_string(), name(j))).collect();
                    self.communities.push(crate::features::Community {
                        jid: "120363000000099@g.us".into(),
                        name: "Building 4".into(),
                        groups,
                        sizes: vec![6, 14, 31],
                        announcements: "120363000000098@g.us".into(),
                        members: 48,
                        joined: vec![true, true, false],
                    });
                    // you own it, so the admin controls show
                    self.groups.insert("120363000000099@g.us".into(), crate::features::GroupInfo {
                        jid: "120363000000099@g.us".into(),
                        subject: "Building 4".into(),
                        participants: vec![crate::features::Participant { jid: String::new(), name: "You".into(), admin: 2, label: String::new() }],
                        i_am_admin: true,
                        is_community: true,
                        locked: true,
                        ..Default::default()
                    });
                }
                self.comm_select(a);
            }
            "channel" => self.open_channel(a),
            // a channel you run (offline preview of the admin posting box)
            "chanadmin" => {
                self.open_channel(a);
                if b == "info" {
                    self.right = Right::Info;
                    let f = |n: &str, role: &str| crate::admin::Follower { jid: format!("{n}@lid"), name: n.into(), role: role.into() };
                    self.admin.followers.insert(a.to_string(), vec![f("Maya Cohen", "admin"), f("Daniel", "subscriber")]);
                }
                match self.channels.iter_mut().find(|c| c.jid == a) {
                    Some(c) => c.role = "owner".into(),
                    None => self.channels.push(crate::features::Channel { jid: a.into(), name: self.core.display_name(a), role: "owner".into(), ..Default::default() }),
                }
            }
            "statusprivacy" => self.open_status_privacy(),
            "dialog" => {
                self.dialog = Some(Dialog::More(match a {
                    "newlist" => MoreDialog::NewList { name: "Work".into(), query: String::new(), picked: self.chats.iter().take(2).map(|c| c.jid.clone()).collect() },
                    "channel" => MoreDialog::NewChannel { name: "Kestrel news".into(), description: String::new() },
                    "community" => MoreDialog::NewCommunity { name: "Building 4".into(), description: "Neighbours and the house committee".into() },
                    "about" => MoreDialog::About { text: tr("At work").into(), emoji: "💼".into(), secs: 8 * 3600 },
                    "contact" => MoreDialog::AddContact { jid: b.to_string(), first: String::new(), last: String::new() },
                    _ => MoreDialog::AppLock { pass: String::new(), again: String::new() },
                }));
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_password_checks() {
        let s = make_lock("1234");
        assert!(check_lock(&s, "1234"));
        assert!(!check_lock(&s, "1235"));
        assert!(!check_lock("", "1234"));
    }
}
