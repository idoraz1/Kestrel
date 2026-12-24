//! Everything around the chat itself: contact/group info, search in chat,
//! new chat / new group, Status, Channels, Communities, Calls, profile,
//! privacy and the attach dialogs.


use super::*;
use whatsapp_rust::wacore::proto_helpers::MessageExt;
use crate::features::{GroupInfo, PRIVACY};
use crate::store::{Contact, Receipt};

pub(super) enum Left {
    Chats,
    NewChat,
    NewGroupPick,
    NewGroupName,
}

#[derive(PartialEq, Clone, Copy)]
pub(super) enum Right {
    None,
    Info,
    Search,
    Ai,
    /// Your note, reminders and board column for the open chat.
    Desk,
}

pub(super) enum Dialog {
    /// `to`: where it goes when it isn't the open chat (a channel you run).
    Poll { question: String, options: Vec<String>, multi: bool, to: Option<String> },
    /// `end` is an optional "HH:MM" on the same day; `place` free text; `call` adds a call
    /// link: 0 none, 1 voice, 2 video.
    Event { name: String, description: String, date: String, time: String, end: String, place: String, call: u8 },
    Location { lat: String, lon: String, name: String },
    Contact { query: String },
    MsgInfo { msg: Message, receipts: Vec<Receipt> },
    AddMembers { jid: String, query: String, picked: Vec<(String, String)> },
    Report { jid: String, name: String, block: bool },
    EditText { title: &'static str, field: EditField, value: String, multiline: bool },
    /// Send the composer text later.
    Schedule { date: String, time: String },
    /// Lists, contacts, channels, communities, status and app lock (see `moreui.rs`).
    More(super::moreui::MoreDialog),
}

#[derive(Clone)]
pub(super) enum EditField {
    GroupSubject(String),
    GroupDescription(String),
    MyName,
    StatusText,
    /// My tag in this group.
    MyLabel(String),
    ChannelName(String),
    ChannelDescription(String),
    /// Channel and update.
    ChannelPost(String, String),
}

/// Background work that changes app state when it finishes.
pub(super) type Done = Box<dyn FnOnce(&mut KestrelApp) + Send>;

const DISAPPEAR: [(u32, &str); 4] = [(0, "Off"), (24 * 3600, "24 hours"), (7 * 24 * 3600, "7 days"), (90 * 24 * 3600, "90 days")];
const STATUS_COLORS: [u32; 6] = [0xFF1E6E4F, 0xFF2F4F7F, 0xFF7A3E65, 0xFF8A5A1E, 0xFF374151, 0xFF0F766E];

impl KestrelApp {
    /// Run `fut` on Tokio; on success hand its result to `done` on the UI thread.
    pub(super) fn task<T: Send + 'static>(
        &self,
        fut: impl std::future::Future<Output = anyhow::Result<T>> + Send + 'static,
        done: impl FnOnce(&mut KestrelApp, T) + Send + 'static,
    ) {
        let (tx, errs, ctx) = (self.done_tx.clone(), self.errors_tx.clone(), self.wake.clone());
        self.core.rt.spawn(async move {
            match fut.await {
                Ok(v) => drop(tx.send(Box::new(move |app: &mut KestrelApp| done(app, v)))),
                Err(e) => drop(errs.send(e.to_string())),
            }
            ctx.request_repaint();
        });
    }

    /// Paint a contact/group photo (or initials) and fetch it if needed.
    pub(super) fn avatar_at(&mut self, ui: &egui::Ui, center: Pos2, r: f32, name: &str, jid: &str) {
        let tex = self.media.avatar(ui.ctx(), &self.core, jid);
        paint_avatar(ui.painter(), center, r, name, jid, tex.as_ref());
    }

    pub(super) fn load_group(&mut self, jid: &str, force: bool) {
        if !jid.ends_with("@g.us") || (!force && (self.groups.contains_key(jid) || self.group_loading.contains(jid))) {
            return;
        }
        if !force && !self.online() {
            return; // asked for again once connected
        }
        self.group_loading.insert(jid.to_string());
        let (core, j) = (self.core.clone(), jid.to_string());
        let j2 = j.clone();
        self.task(async move { core.wa.group_info(&core, &j).await }, move |app, info: GroupInfo| {
            app.group_loading.remove(&j2);
            app.groups.insert(j2, info);
        });
    }

    // ------------------------------------------------------------ info panel

    pub(super) fn info_panel(&mut self, ui: &mut egui::Ui, jid: &str, chat: Option<&Chat>, name: &str) {
        beside(ui, "info", 380.0)
            .show(ui, |ui| {
                let ui = &mut fixed_child(ui);
                Frame::new().inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
                    hrow(ui, |ui| {
                        if icon_button(ui, Icon::Close, tr("Close")).clicked() {
                            self.right = Right::None;
                        }
                        label(ui, if jid.ends_with("@g.us") { tr("Group info") } else { tr("Contact info") }, 16.0, TEXT());
                    });
                });
                let mut sa = ScrollArea::vertical().auto_shrink([false, false]);
                if let Some(y) = dev_scroll_env("KESTREL_INFO_SCROLL") {
                    sa = sa.vertical_scroll_offset(y);
                }
                sa.show(ui, |ui| {
                    if jid.ends_with("@g.us") {
                        self.load_group(jid, false);
                    }
                    ui.vertical_centered(|ui| {
                        ui.add_space(10.0);
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(140.0), Sense::click());
                        self.avatar_at(ui, r.center(), 70.0, name, jid);
                        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                        // whoever may edit the group can change its photo, like WhatsApp
                        let edit = self.groups.get(jid).is_some_and(|g| g.i_am_admin || !g.locked);
                        if edit {
                            menu_of(&resp.tip(tr("Change group photo"))).show(|ui| self.photo_menu(ui, super::cameraui::For::Of(jid.to_string()), Some(jid)));
                        } else if resp.clicked() {
                            self.view_avatar(jid);
                        }
                        ui.add_space(10.0);
                        title(ui, self.groups.get(jid).map(|g| g.subject.as_str()).filter(|s| !s.is_empty()).unwrap_or(&super::people::chat_who(&self.core, jid, name).0), 20.0, 3);
                        if jid.ends_with("@g.us") {
                            let n = self.groups.get(jid).map(|g| g.participants.len()).unwrap_or(0);
                            if n > 0 {
                                label(ui, &format!("{} · {n} {}", tr("Group"), tr("members")), 13.5, MUTED());
                            }
                        } else {
                            label(ui, &pretty_jid(jid), 14.0, MUTED());
                        }
                        ui.add_space(10.0);
                        hrow(ui, |ui| {
                            ui.add_space(((ui.available_width() - 3.0 * 96.0 - 2.0 * ui.spacing().item_spacing.x) / 2.0).max(0.0));
                            if super::chanui::info_action(ui, Icon::Phone, tr("Voice")).clicked() {
                                self.start_call(jid, false);
                            }
                            if super::chanui::info_action(ui, Icon::Video, tr("Video")).clicked() {
                                self.start_call(jid, true);
                            }
                            if super::chanui::info_action(ui, Icon::Search, tr("Search")).clicked() {
                                self.right = Right::Search;
                                self.focus_chat_search = true;
                            }
                        });
                        ui.add_space(10.0);
                    });
                    ui.separator();
                    // WhatsApp's order: about/description, media, starred,
                    // notifications and chat settings, encryption, then members
                    // (or groups in common), then exit/block/report/delete.
                    let group = jid.ends_with("@g.us");
                    if group {
                        self.group_sections(ui, jid);
                    } else {
                        self.contact_sections(ui, jid);
                    }
                    self.media_sections(ui, jid);
                    self.chat_settings(ui, jid, chat, name);
                    if group {
                        self.group_members(ui, jid);
                    } else {
                        self.groups_in_common(ui, jid);
                    }
                    self.danger_sections(ui, jid, chat, name);
                });
            });
    }

    fn contact_sections(&mut self, ui: &mut egui::Ui, jid: &str) {
        if !self.abouts.contains_key(jid) {
            self.abouts.insert(jid.to_string(), String::new());
            let (core, j) = (self.core.clone(), jid.to_string());
            let j2 = j.clone();
            self.task(async move { Ok(core.wa.about(&core, &j).await.unwrap_or_default()) }, move |app, a: String| {
                app.abouts.insert(j2, a);
            });
        }
        let about = self.abouts.get(jid).cloned().unwrap_or_default();
        info_block(ui, |ui| {
            label(ui, tr("About"), 13.0, MUTED());
            para(ui, if about.is_empty() { "—" } else { &about }, 14.5, TEXT());
        });
        self.contact_extras(ui, jid);
    }

    fn group_sections(&mut self, ui: &mut egui::Ui, jid: &str) {
        let Some(g) = self.groups.get(jid).cloned() else {
            info_block(ui, |ui| {
                label(ui, tr("Loading…"), 14.0, MUTED());
            });
            return;
        };
        let can_edit = g.i_am_admin || !g.locked;
        info_block(ui, |ui| {
            hrow(ui, |ui| {
                label(ui, tr("Group name"), 13.0, MUTED());
                if can_edit {
                    farrow(ui, |ui| {
                        if btn(ui, tr("Edit")).clicked() {
                            self.dialog = Some(Dialog::EditText { title: "Group name", field: EditField::GroupSubject(jid.into()), value: g.subject.clone(), multiline: false });
                        }
                    });
                }
            });
            para(ui, &g.subject, 15.0, TEXT());
            ui.add_space(8.0);
            hrow(ui, |ui| {
                label(ui, tr("Description"), 13.0, MUTED());
                if can_edit {
                    farrow(ui, |ui| {
                        if btn(ui, tr("Edit")).clicked() {
                            self.dialog = Some(Dialog::EditText { title: "Description", field: EditField::GroupDescription(jid.into()), value: g.description.clone(), multiline: true });
                        }
                    });
                }
            });
            para(ui, if g.description.is_empty() { "—" } else { &g.description }, 14.0, TEXT());
            if g.created > 0 {
                ui.add_space(6.0);
                let by = if g.creator.is_empty() { String::new() } else { format!("{} {}, ", tr("Created by"), g.creator) };
                para(ui, &format!("{by}{}", full_time(g.created)), 12.5, MUTED());
            }
        });
        if g.limit_sharing {
            info_block(ui, |ui| {
                label(ui, &format!("🔒  {}", tr("Advanced chat privacy is on")), 14.0, TEXT());
                para(ui, tr("This group asked that its messages aren't exported or used with AI outside the chat."), 12.5, MUTED());
            });
        }
        self.events_block(ui, jid);
    }

    /// Group permissions (admins) and the member list.
    fn group_members(&mut self, ui: &mut egui::Ui, jid: &str) {
        let Some(g) = self.groups.get(jid).cloned() else { return };
        if g.i_am_admin {
            info_block(ui, |ui| {
                label(ui, tr("Group settings"), 13.0, MUTED());
                for (key, text, on) in [
                    ("locked", "Only admins can edit group info", g.locked),
                    ("announce", "Only admins can send messages", g.announce),
                    ("add", "Only admins can add members", !g.members_can_add),
                    ("approval", "Approve new members", g.approval),
                    ("link", "Only admins can share the invite link", g.link_admins_only),
                    ("reports", "Members can report messages to admins", g.admin_reports),
                    ("limit", "Advanced chat privacy", g.limit_sharing),
                ] {
                    let mut v = on;
                    if toggle_row(ui, tr(text), &mut v) {
                        let (core, j) = (self.core.clone(), jid.to_string());
                        let j2 = j.clone();
                        self.task(async move { core.wa.group_setting(&j, key, v).await }, move |app, _| app.load_group(&j2, true));
                    }
                }
            });
        }
        if g.i_am_admin && g.approval {
            self.join_requests_block(ui, jid);
        }
        if g.i_am_admin && g.admin_reports {
            self.reports_block(ui, jid);
        }
        // Participants
        let me_admin = g.i_am_admin;
        info_block(ui, |ui| {
            let mine = g.participants.iter().find(|p| p.name == "You").map(|p| p.label.clone()).unwrap_or_default();
            self.my_label_row(ui, jid, &mine);
            hrow(ui, |ui| {
                label(ui, &format!("{} {}", g.participants.len(), tr("members")), 13.0, MUTED());
            });
            if (me_admin || g.members_can_add) && list_link(ui, &format!("+  {}", tr("Add member"))).clicked() {
                self.dialog = Some(Dialog::AddMembers { jid: jid.into(), query: String::new(), picked: Vec::new() });
            }
            if me_admin || !g.link_admins_only {
                if list_link(ui, &format!("🔗  {}", tr("Invite via link"))).clicked() {
                    let (core, j) = (self.core.clone(), jid.to_string());
                    self.task(async move { core.wa.group_invite_link(&j, false).await }, |app, link: String| {
                        app.copy_later = Some(link);
                        app.notify(tr("Invite link copied"));
                    });
                }
            }
            if me_admin {
                if list_link(ui, &format!("↻  {}", tr("Reset invite link"))).clicked() {
                    let (core, j) = (self.core.clone(), jid.to_string());
                    self.task(async move { core.wa.group_invite_link(&j, true).await }, |app, link: String| {
                        app.copy_later = Some(link);
                        app.notify(tr("New invite link copied. The old link no longer works."));
                    });
                }
            }
            if g.participants.len() > 8 {
                text_field(ui, &mut self.member_search, tr("Search members"), uid("member_search"));
            }
            let q = self.member_search.trim().to_lowercase();
            let mut act: Option<(String, &'static str)> = None;
            for p in g.participants.iter().filter(|p| q.is_empty() || p.name.to_lowercase().contains(&q) || p.jid.contains(&q)).take(500) {
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 50.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(rect, 8, HOVER());
                }
                let mx = |x: f32| if he() { rect.left() + rect.right() - x } else { x };
                let who = self.core.person(&p.jid);
                self.avatar_at(ui, Pos2::new(mx(rect.left() + 22.0), rect.center().y), 17.0, if p.name == "You" { &p.name } else { &who.name }, &p.jid);
                let name = if p.name == "You" { tr("You").to_string() } else { who.title() };
                // under the name: their tag here, and the number of someone you haven't saved
                let under = [Some(p.label.clone()).filter(|l| !l.is_empty()), who.number().filter(|_| p.name != "You")].into_iter().flatten().collect::<Vec<_>>().join("  ·  ");
                let g2 = truncated(ui.painter(), &name, FontId::proportional(14.5), TEXT(), rect.width() - 150.0);
                let x = if he() { mx(rect.left() + 48.0) - g2.size().x } else { rect.left() + 48.0 };
                let up = if under.is_empty() { 0.0 } else { 8.0 };
                ui.painter().galley(Pos2::new(x, rect.center().y - up - g2.size().y / 2.0), g2, TEXT());
                if !under.is_empty() {
                    let l = truncated(ui.painter(), &under, FontId::proportional(12.0), MUTED(), rect.width() - 150.0);
                    let x = if he() { mx(rect.left() + 48.0) - l.size().x } else { rect.left() + 48.0 };
                    ui.painter().galley(Pos2::new(x, rect.center().y + 10.0 - l.size().y / 2.0), l, MUTED());
                }
                // the menu arrow comes in from the side and pushes the admin tag over
                let shift = if p.name != "You" && row_hot(ui, resp.id, rect) { 26.0 } else { 0.0 };
                if p.admin > 0 {
                    let t = if p.admin == 2 { tr("Group owner") } else { tr("Group admin") };
                    let tg = line_galley(ui.painter(), t, FontId::proportional(11.5), ACCENT());
                    let x = if he() { rect.left() + 8.0 + shift } else { rect.right() - 8.0 - shift - tg.size().x };
                    ui.painter().galley(Pos2::new(x, rect.center().y - tg.size().y / 2.0), tg, ACCENT());
                }
                if p.name != "You" {
                    row_menu(ui, &resp, Pos2::new(mx(rect.right() - 16.0), rect.center().y), |ui| {
                        ui.set_min_width(200.0);
                        if btn(ui, &format!("{} {}", tr("Message"), who.title())).clicked() {
                            act = Some((p.jid.clone(), "message"));
                        }
                        if btn(ui, tr("Voice call")).clicked() {
                            act = Some((p.jid.clone(), "call"));
                        }
                        if btn(ui, tr("Video call")).clicked() {
                            act = Some((p.jid.clone(), "video"));
                        }
                        if !p.jid.ends_with("@lid") && btn(ui, tr("Copy phone number")).clicked() {
                            ui.ctx().copy_text(format!("+{}", p.jid.split('@').next().unwrap_or("")));
                        }
                        if me_admin {
                            if p.admin == 0 && btn(ui, tr("Make group admin")).clicked() {
                                act = Some((p.jid.clone(), "promote"));
                            }
                            if p.admin == 1 && btn(ui, tr("Dismiss as admin")).clicked() {
                                act = Some((p.jid.clone(), "demote"));
                            }
                            if danger_btn(ui, tr("Remove")).clicked() {
                                act = Some((p.jid.clone(), "remove"));
                            }
                        }
                    });
                    if resp.clicked() {
                        act = Some((p.jid.clone(), "message"));
                    }
                }
            }
            if let Some((who, op)) = act {
                if op == "message" {
                    self.right = Right::None;
                    self.open_chat(who);
                } else if op == "call" || op == "video" {
                    self.start_call(&who, op == "video");
                } else {
                    let (core, j) = (self.core.clone(), jid.to_string());
                    let j2 = j.clone();
                    self.task(async move { core.wa.group_members(&j, op, &[who]).await }, move |app, _| app.load_group(&j2, true));
                }
            }
        });
    }

    fn media_sections(&mut self, ui: &mut egui::Ui, jid: &str) {
        // Media, links and docs
        info_block(ui, |ui| {
            wrap_row(ui, |ui| {
                for (i, t) in ["Media", "Docs", "Links"].iter().enumerate() {
                    if chip(ui, tr(t), self.info_tab == i as u8).clicked() {
                        self.info_tab = i as u8;
                    }
                }
            });
            ui.add_space(6.0);
            let items = match self.info_tab {
                0 => self.core.store.media_in_chat(jid, &["image", "video", "sticker"], 60).unwrap_or_default(),
                1 => self.core.store.media_in_chat(jid, &["document", "audio"], 60).unwrap_or_default(),
                _ => self.core.store.links_in_chat(jid, 60).unwrap_or_default(),
            };
            if items.is_empty() {
                label(ui, tr("Nothing here yet"), 13.0, MUTED());
            }
            if self.info_tab == 0 {
                let side = ((ui.available_width() - 8.0) / 3.0).floor();
                let mut open = None;
                for row in items.chunks(3) {
                    hrow(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for m in row {
                            let (r, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
                            let info = media_info(m);
                            let tex = match self.media.thumb(ui.ctx(), m, info.thumb.clone()) {
                                Some(Tex::Ready(t)) => Some(t.clone()),
                                _ => None,
                            };
                            match tex {
                                Some(t) => {
                                    egui::Image::from_texture(&t).corner_radius(6).paint_at(ui, r);
                                }
                                None => {
                                    ui.painter().rect_filled(r, 6, RAISED());
                                }
                            }
                            if m.kind == "video" {
                                paint_icon(ui.painter(), Icon::Play, Rect::from_center_size(r.center(), Vec2::splat(18.0)), Color32::WHITE);
                            }
                            if resp.clicked() {
                                open = Some(m.clone());
                            }
                        }
                    });
                }
                if let Some(m) = open {
                    if m.kind == "video" {
                        self.open_media(&m);
                    } else {
                        self.viewer = Some(m);
                    }
                }
            } else {
                for m in items.iter().take(40) {
                    let text = if self.info_tab == 1 { media_info(m).file_name } else { m.text.clone() };
                    let text = if text.is_empty() { m.text.clone() } else { text };
                    let resp = list_link(ui, &format!("{}  ·  {}", text.chars().take(60).collect::<String>(), time_label(m.ts)));
                    if resp.clicked() {
                        if self.info_tab == 1 {
                            self.open_media(m);
                        } else {
                            let (chars, mut st) = rich::parse(&m.text);
                            if let Some(url) = rich::find_links(&chars, &mut st).into_iter().next() {
                                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                            }
                        }
                    }
                }
            }
        });
        // Starred in this chat
        let starred = self.core.store.starred_in(jid, 30).unwrap_or_default();
        if !starred.is_empty() {
            info_block(ui, |ui| {
                label(ui, &format!("{}  ·  {}", tr("Starred messages"), starred.len()), 13.0, MUTED());
                for m in starred.iter().take(10) {
                    if list_link(ui, &m.text.chars().take(70).collect::<String>()).clicked() {
                        self.jump_to = Some(m.id.clone());
                    }
                }
            });
        }
    }

    /// Notifications, favorites, lock, disappearing messages and the encryption note.
    fn chat_settings(&mut self, ui: &mut egui::Ui, jid: &str, chat: Option<&Chat>, name: &str) {
        let Some(c) = chat.cloned() else { return };
        info_block(ui, |ui| {
            let mut muted = c.is_muted();
            if toggle_row(ui, tr("Mute notifications"), &mut muted) {
                self.do_chat_menu(jid, name, ChatMenu::Act(ChatAction::Mute(if muted { -1 } else { 0 })));
            }
            // Groups: "Notify for: All messages / Highlights", like WhatsApp.
            if c.is_group && !muted {
                let hl = self.core.cfg().highlight_chats.iter().any(|j| j == jid);
                ui.add_space(2.0);
                label(ui, tr("Notify for"), 13.0, MUTED());
                wrap_row(ui, |ui| {
                    for (on, t) in [(false, "All messages"), (true, "Highlights")] {
                        if chip(ui, tr(t), hl == on).clicked() && hl != on {
                            let j = jid.to_string();
                            self.core.update_config(|cfg| {
                                cfg.highlight_chats.retain(|x| x != &j);
                                if on {
                                    cfg.highlight_chats.push(j.clone());
                                }
                            });
                        }
                    }
                });
                if hl {
                    para(ui, tr("Only mentions, replies to you and messages from your contacts."), 12.0, MUTED());
                }
                ui.add_space(4.0);
            }
            let mut fav = c.favorite;
            if toggle_row(ui, tr("Add to favorites"), &mut fav) {
                self.set_favorite(jid, fav);
            }
            let mut locked = c.locked;
            if toggle_row(ui, tr("Lock chat"), &mut locked) {
                let (core, j) = (self.core.clone(), jid.to_string());
                self.task(async move { core.wa.lock_chat(&core, &j, locked).await }, |_, _| {});
            }
            ui.add_space(4.0);
            label(ui, tr("Disappearing messages"), 13.0, MUTED());
            // In a group only admins may change it, unless the group lets everyone edit its info.
            let can_change = !c.is_group || self.groups.get(jid).is_some_and(|g| g.i_am_admin || !g.locked);
            if can_change {
                wrap_row(ui, |ui| {
                    for (secs, t) in DISAPPEAR {
                        if chip(ui, tr(t), c.ephemeral == secs as i64).clicked() {
                            let (core, j) = (self.core.clone(), jid.to_string());
                            self.task(async move { core.wa.set_disappearing(&core, &j, secs).await }, |app, _| app.chats_dirty = true);
                        }
                    }
                });
            } else {
                let now = DISAPPEAR.iter().find(|(s, _)| *s as i64 == c.ephemeral).map(|(_, t)| tr(t)).unwrap_or(tr("Off"));
                label(ui, now, 14.0, TEXT());
                para(ui, tr("Only admins can change this setting."), 12.0, MUTED());
            }
            ui.add_space(6.0);
            para(ui, tr("Messages are end-to-end encrypted. No one outside of this chat can read them."), 12.0, MUTED());
        });
    }

    /// Exit / block, report and delete, at the bottom like WhatsApp.
    fn danger_sections(&mut self, ui: &mut egui::Ui, jid: &str, chat: Option<&Chat>, name: &str) {
        let Some(c) = chat.cloned() else { return };
        info_block(ui, |ui| {
            if c.is_group {
                if danger_btn(ui, tr("Exit group")).clicked() {
                    self.do_chat_menu(jid, name, ChatMenu::AskLeave);
                }
            } else if c.blocked {
                if btn(ui, tr("Unblock")).clicked() {
                    self.do_chat_menu(jid, name, ChatMenu::Act(ChatAction::Block(false)));
                    let _ = self.core.store.set_chat_flag(jid, "blocked", 0);
                }
            } else if danger_btn(ui, &format!("{} {name}", tr("Block"))).clicked() {
                self.do_chat_menu(jid, name, ChatMenu::AskBlock);
            }
            if danger_btn(ui, &format!("{} {name}", tr("Report"))).clicked() {
                self.dialog = Some(Dialog::Report { jid: jid.into(), name: name.into(), block: !c.is_group });
            }
            if danger_btn(ui, tr("Delete chat")).clicked() {
                self.do_chat_menu(jid, name, ChatMenu::AskDelete);
            }
        });
    }

    // ------------------------------------------------------------ search in chat

    pub(super) fn search_panel(&mut self, ui: &mut egui::Ui, jid: &str) {
        beside(ui, "csearch", 340.0).show(ui, |ui| {
            let ui = &mut fixed_child(ui);
            Frame::new().inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
                hrow(ui, |ui| {
                    if icon_button(ui, Icon::Close, tr("Close")).clicked() {
                        self.right = Right::None;
                    }
                    label(ui, tr("Search messages"), 16.0, TEXT());
                });
                ui.add_space(8.0);
                let r = text_field(ui, &mut self.chat_search, tr("Search"), uid("chat_search"));
                if self.focus_chat_search {
                    r.request_focus();
                    self.focus_chat_search = false;
                }
                if r.changed() {
                    let q = self.chat_search.trim().to_string();
                    self.chat_search_results = if q.chars().count() >= 2 { self.core.store.search(&q, Some(jid), 200).unwrap_or_default() } else { Vec::new() };
                }
            });
            let mut jump = None;
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                for m in &self.chat_search_results {
                    if search_row(ui, &self.core, m, self.chat_search.trim(), false).clicked() {
                        jump = Some(m.id.clone());
                    }
                }
            });
            if let Some(id) = jump {
                self.jump_to = Some(id);
            }
        });
    }

    // ------------------------------------------------------------ new chat / group

    pub(super) fn new_chat_list(&mut self, ui: &mut egui::Ui) {
        let title = match self.left {
            Left::NewGroupPick => tr("Add group members"),
            Left::NewGroupName => tr("New group"),
            _ => tr("New chat"),
        };
        Frame::new().inner_margin(Margin { left: 16, right: 16, top: 18, bottom: 8 }).show(ui, |ui| {
            hrow(ui, |ui| {
                if icon_button(ui, Icon::Back, tr("Back to chats")).clicked() {
                    self.left = match self.left {
                        Left::NewGroupName => Left::NewGroupPick,
                        Left::NewGroupPick => Left::NewChat,
                        _ => Left::Chats,
                    };
                }
                label(ui, title, 20.0, TEXT());
            });
            ui.add_space(10.0);
        });
        if matches!(self.left, Left::NewGroupName) {
            Frame::new().inner_margin(Margin::symmetric(16, 8)).show(ui, |ui| {
                text_field(ui, &mut self.new_group_name, tr("Group name"), uid("ngname"));
                ui.add_space(8.0);
                let names = self.new_group_members.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>().join(", ");
                para(ui, &names, 13.0, MUTED());
                ui.add_space(12.0);
                if !self.new_group_name.trim().is_empty() && primary_button(ui, tr("Create group")).clicked() {
                    let (core, subject) = (self.core.clone(), self.new_group_name.trim().to_string());
                    let members: Vec<String> = self.new_group_members.iter().map(|(j, _)| j.clone()).collect();
                    self.task(async move { core.wa.create_group(&core, &subject, &members).await }, |app, jid: String| {
                        app.left = Left::Chats;
                        app.new_group_members.clear();
                        app.new_group_name.clear();
                        app.open_chat(jid);
                    });
                }
            });
            return;
        }
        let picking = matches!(self.left, Left::NewGroupPick);
        Frame::new().inner_margin(Margin::symmetric(16, 0)).show(ui, |ui| {
            let r = text_field(ui, &mut self.new_chat_query, tr("Search name, number or @username"), uid("ncq"));
            if r.changed() {
                self.new_chat_dirty = true;
            }
        });
        if self.new_chat_dirty {
            self.new_chat_dirty = false;
            self.new_chat_people = self.core.store.people(&self.new_chat_query, 300).unwrap_or_default();
        }
        if picking && !self.new_group_members.is_empty() {
            Frame::new().inner_margin(Margin::symmetric(16, 6)).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let mut remove = None;
                    for (i, (_, n)) in self.new_group_members.iter().enumerate() {
                        if chip(ui, &format!("{n}  ×"), true).clicked() {
                            remove = Some(i);
                        }
                    }
                    if let Some(i) = remove {
                        self.new_group_members.remove(i);
                    }
                });
                if primary_button(ui, tr("Next")).clicked() {
                    self.left = Left::NewGroupName;
                }
            });
        }
        let digits: String = self.new_chat_query.chars().filter(|c| c.is_ascii_digit()).collect();
        let mut open: Option<String> = None;
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if !picking {
                if list_link(ui, &format!("👥   {}", tr("New group"))).clicked() {
                    self.left = Left::NewGroupPick;
                    self.new_chat_dirty = true;
                }
                if list_link(ui, &format!("👤   {}", tr("New contact"))).clicked() {
                    let typed = if digits.len() >= 7 { format!("+{digits}") } else { String::new() };
                    self.dialog = Some(Dialog::More(super::moreui::MoreDialog::AddContact { jid: typed, first: String::new(), last: String::new() }));
                }
                if list_link(ui, &format!("🏘   {}", tr("New community"))).clicked() {
                    self.dialog = Some(Dialog::More(super::moreui::MoreDialog::NewCommunity { name: String::new(), description: String::new() }));
                }
            }
            if digits.len() >= 7 && list_link(ui, &format!("📞   {} +{digits}", tr("Chat with"))).clicked() {
                let (core, d) = (self.core.clone(), digits.clone());
                let pick = picking;
                self.task(async move { core.wa.check_number(&d).await }, move |app, found: Option<String>| match found {
                    Some(j) if pick => {
                        let name = app.core.display_name(&j);
                        app.new_group_members.push((j, name));
                    }
                    Some(j) => {
                        app.left = Left::Chats;
                        app.open_chat(j);
                    }
                    None => app.toast = Some((tr("This number isn't on WhatsApp").to_string(), DANGER, Instant::now())),
                });
            }
            if crate::admin::username_query(&self.new_chat_query).is_some() && list_link(ui, &format!("🔎   {} {}", tr("Find username"), self.new_chat_query.trim())).clicked() {
                let (core, q) = (self.core.clone(), self.new_chat_query.clone());
                let pick = picking;
                self.task(async move { core.wa.find_username(&core, &q).await }, move |app, found: Option<String>| match found {
                    Some(j) if pick => {
                        let name = app.core.display_name(&j);
                        app.new_group_members.push((j, name));
                    }
                    Some(j) => {
                        app.left = Left::Chats;
                        app.open_chat(j);
                    }
                    None => app.toast = Some((tr("Nobody uses this username").to_string(), DANGER, Instant::now())),
                });
            }
            section_label(ui, tr("CONTACTS ON WHATSAPP"));
            let people = self.new_chat_people.clone();
            for p in &people {
                let on = self.new_group_members.iter().any(|(j, _)| j == &p.jid);
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 56.0), Sense::click());
                if on {
                    ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 1.0)), 8, RAISED());
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 1.0)), 8, HOVER());
                }
                let mx = |x: f32| if he() { rect.left() + rect.right() - x } else { x };
                self.avatar_at(ui, Pos2::new(mx(rect.left() + 38.0), rect.center().y), 19.0, &p.name, &p.jid);
                let g = truncated(ui.painter(), &p.name, FontId::proportional(15.0), TEXT(), rect.width() - 100.0);
                let x = if he() { mx(rect.left() + 68.0) - g.size().x } else { rect.left() + 68.0 };
                ui.painter().galley(Pos2::new(x, rect.center().y - g.size().y / 2.0), g, TEXT());
                if resp.clicked() {
                    if picking {
                        if on {
                            self.new_group_members.retain(|(j, _)| j != &p.jid);
                        } else {
                            self.new_group_members.push((p.jid.clone(), p.name.clone()));
                        }
                    } else {
                        open = Some(p.jid.clone());
                    }
                }
            }
        });
        if let Some(j) = open {
            self.left = Left::Chats;
            self.open_chat(j);
        }
    }

    // ------------------------------------------------------------ dialogs

    pub(super) fn dialogs(&mut self, ui: &mut egui::Ui) {
        let Some(mut d) = self.dialog.take() else { return };
        let mut keep = true;
        let modal = egui::Modal::new(uid("dialog")).frame(Frame::new().fill(SURFACE()).corner_radius(14).inner_margin(Margin::same(20))).show(ui.ctx(), |ui| {
            // the message box editor shows its preview beside it
            let wide = matches!(d, Dialog::More(super::moreui::MoreDialog::Box(_)));
            ui.set_width(if wide { 760.0f32.min(ui.ctx().content_rect().width() - 80.0) } else { 440.0 });
            ui.with_layout(col_layout(), |ui| match &mut d {
                Dialog::Poll { question, options, multi, to } => {
                    label(ui, tr("Create poll"), 18.0, TEXT());
                    ui.add_space(10.0);
                    text_field(ui, question, tr("Ask question"), uid("pq"));
                    ui.add_space(8.0);
                    for (i, o) in options.iter_mut().enumerate() {
                        text_field(ui, o, tr("Add option"), uid(("po", i)));
                    }
                    if options.last().is_some_and(|o| !o.trim().is_empty()) && options.len() < 12 {
                        options.push(String::new());
                    }
                    toggle_row(ui, tr("Allow multiple answers"), multi);
                    ui.add_space(10.0);
                    let opts: Vec<String> = options.iter().map(|o| o.trim().to_string()).filter(|o| !o.is_empty()).collect();
                    farrow(ui, |ui| {
                        if !question.trim().is_empty() && opts.len() >= 2 && primary_button(ui, tr("Send")).clicked() {
                            // `to`: a channel's poll (from the Channels tab); otherwise the open chat
                            if let Some(jid) = to.clone().or_else(|| self.selected.clone()) {
                                let (core, q, m) = (self.core.clone(), question.trim().to_string(), *multi);
                                let channel = jid.ends_with("@newsletter");
                                self.task(async move { Ok(core.wa.send_poll(&core, &jid, &q, &opts, m).await.map_err(|e| e.to_string())) }, move |app, r: Result<String, String>| match r {
                                    Ok(_) if channel => {
                                        app.msgs_dirty = true;
                                        app.chan.list_at = None;
                                    }
                                    Ok(_) => {}
                                    Err(e) => app.notify(&e),
                                });
                            }
                            keep = false;
                        }
                        if btn(ui, tr("Cancel")).clicked() {
                            keep = false;
                        }
                    });
                }
                Dialog::Event { name, description, date, time, end, place, call } => {
                    label(ui, tr("Create event"), 18.0, TEXT());
                    ui.add_space(10.0);
                    text_field(ui, name, tr("Event name"), uid("en"));
                    text_field(ui, description, tr("Description (optional)"), uid("ed"));
                    hrow(ui, |ui| {
                        ui.add(TextEdit::singleline(date).hint_text("YYYY-MM-DD").desired_width(130.0));
                        ui.add(TextEdit::singleline(time).hint_text("HH:MM").desired_width(80.0));
                        label(ui, "–", 14.0, MUTED());
                        ui.add(TextEdit::singleline(end).hint_text(tr("End (optional)")).desired_width(110.0));
                    });
                    text_field(ui, place, tr("Location (optional)"), uid("epl"));
                    ui.add_space(6.0);
                    wrap_row(ui, |ui| {
                        for (n, t) in [(0u8, "No call link"), (1, "Voice call link"), (2, "Video call link")] {
                            if chip(ui, tr(t), *call == n).clicked() {
                                *call = n;
                            }
                        }
                    });
                    let at = |t: &str| {
                        chrono::NaiveDateTime::parse_from_str(&format!("{} {}", date.trim(), t.trim()), "%Y-%m-%d %H:%M")
                            .ok()
                            .and_then(|d| d.and_local_timezone(Local).single())
                            .map(|d| d.timestamp())
                    };
                    let start = at(time.as_str());
                    // an end time earlier than the start means the next day
                    let end_ts = at(end.as_str()).zip(start).map(|(e, s)| if e <= s { e + 86_400 } else { e });
                    let bad_end = !end.trim().is_empty() && end_ts.is_none();
                    if bad_end {
                        label(ui, tr("End time should look like 20:30"), 12.5, DANGER);
                    }
                    ui.add_space(10.0);
                    farrow(ui, |ui| {
                        if let (Some(start), false) = (start, name.trim().is_empty() || bad_end) {
                            if primary_button(ui, tr("Send")).clicked() {
                                if let Some(jid) = self.selected.clone() {
                                    let (core, n, ds, pl) = (self.core.clone(), name.trim().to_string(), description.trim().to_string(), place.trim().to_string());
                                    let call = *call;
                                    self.spawn(async move {
                                        let link = if call > 0 { Some(crate::calls::create_link(&core, call == 2).await?) } else { None };
                                        core.wa.send_event(&core, &jid, &n, &ds, start, end_ts, &pl, link).await.map(|_| ())
                                    });
                                }
                                keep = false;
                            }
                        }
                        if btn(ui, tr("Cancel")).clicked() {
                            keep = false;
                        }
                    });
                }
                Dialog::Location { lat, lon, name } => {
                    label(ui, tr("Send location"), 18.0, TEXT());
                    ui.add_space(10.0);
                    text_field(ui, name, tr("Place name (optional)"), uid("ln"));
                    hrow(ui, |ui| {
                        ui.add(TextEdit::singleline(lat).hint_text(tr("Latitude")).desired_width(150.0));
                        ui.add(TextEdit::singleline(lon).hint_text(tr("Longitude")).desired_width(150.0));
                    });
                    let ok = lat.trim().parse::<f64>().ok().zip(lon.trim().parse::<f64>().ok());
                    ui.add_space(10.0);
                    farrow(ui, |ui| {
                        if let Some((la, lo)) = ok {
                            if primary_button(ui, tr("Send")).clicked() {
                                if let Some(jid) = self.selected.clone() {
                                    let (core, n) = (self.core.clone(), name.trim().to_string());
                                    self.spawn(async move { core.wa.send_location(&core, &jid, la, lo, &n).await.map(|_| ()) });
                                }
                                keep = false;
                            }
                        }
                        if btn(ui, tr("Cancel")).clicked() {
                            keep = false;
                        }
                    });
                }
                Dialog::Contact { query } => {
                    label(ui, tr("Send contact"), 18.0, TEXT());
                    ui.add_space(10.0);
                    text_field(ui, query, tr("Search"), uid("cq")).request_focus();
                    let people: Vec<Contact> = self.core.store.people(query, 60).unwrap_or_default();
                    ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                        for p in &people {
                            if list_link(ui, &p.name).clicked() {
                                if let Some(jid) = self.selected.clone() {
                                    let (core, n, pj) = (self.core.clone(), p.name.clone(), p.jid.clone());
                                    self.spawn(async move { core.wa.send_contact(&core, &jid, &n, &pj).await.map(|_| ()) });
                                }
                                keep = false;
                            }
                        }
                    });
                    if btn(ui, tr("Cancel")).clicked() {
                        keep = false;
                    }
                }
                Dialog::MsgInfo { msg, receipts } => {
                    label(ui, tr("Message info"), 18.0, TEXT());
                    ui.add_space(8.0);
                    para(ui, &msg.text, 14.0, MUTED());
                    ui.add_space(10.0);
                    if msg.chat_jid.ends_with("@g.us") {
                        for (st, title) in [(3, "Read by"), (2, "Delivered to")] {
                            let list: Vec<&Receipt> = receipts.iter().filter(|r| if st == 3 { r.status >= 3 } else { r.status == 2 }).collect();
                            label(ui, &format!("{} · {}", tr(title), list.len()), 14.0, TEXT());
                            for r in list {
                                let n = self.core.person(&r.who).line();
                                label(ui, &format!("{n}  ·  {}", full_time(r.ts)), 13.0, MUTED());
                            }
                            ui.add_space(8.0);
                        }
                    } else {
                        let s = match msg.status {
                            4 => tr("Played"),
                            3 => tr("Read"),
                            2 => tr("Delivered"),
                            1 => tr("Sent"),
                            _ => tr("Pending"),
                        };
                        label(ui, s, 14.0, TEXT());
                        if let Some(r) = receipts.first() {
                            label(ui, &full_time(r.ts), 13.0, MUTED());
                        }
                    }
                    label(ui, &format!("{}: {}", tr("Sent"), full_time(msg.ts)), 13.0, MUTED());
                    ui.add_space(8.0);
                    if btn(ui, tr("Close")).clicked() {
                        keep = false;
                    }
                }
                Dialog::AddMembers { jid, query, picked } => {
                    label(ui, tr("Add member"), 18.0, TEXT());
                    ui.add_space(8.0);
                    text_field(ui, query, tr("Search"), uid("amq")).request_focus();
                    let people: Vec<Contact> = self.core.store.people(query, 60).unwrap_or_default();
                    ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        for p in &people {
                            let on = picked.iter().any(|(j, _)| j == &p.jid);
                            let mut v = on;
                            if toggle_row(ui, &p.name, &mut v) {
                                if v {
                                    picked.push((p.jid.clone(), p.name.clone()));
                                } else {
                                    picked.retain(|(j, _)| j != &p.jid);
                                }
                            }
                        }
                    });
                    ui.add_space(8.0);
                    farrow(ui, |ui| {
                        if !picked.is_empty() && primary_button(ui, &format!("{} ({})", tr("Add"), picked.len())).clicked() {
                            let (core, j) = (self.core.clone(), jid.clone());
                            let members: Vec<String> = picked.iter().map(|(j, _)| j.clone()).collect();
                            let j2 = j.clone();
                            self.task(async move { core.wa.group_members(&j, "add", &members).await }, move |app, _| app.load_group(&j2, true));
                            keep = false;
                        }
                        if btn(ui, tr("Cancel")).clicked() {
                            keep = false;
                        }
                    });
                }
                Dialog::Report { jid, name, block } => {
                    para(ui, &format!("{} {name}?", tr("Report")), 17.0, TEXT());
                    ui.add_space(6.0);
                    para(ui, tr("The last messages will be forwarded to WhatsApp. This contact will not be notified."), 13.5, MUTED());
                    if !jid.ends_with("@g.us") {
                        toggle_row(ui, tr("Block contact and delete chat"), block);
                    }
                    ui.add_space(12.0);
                    farrow(ui, |ui| {
                        if danger_btn(ui, tr("Report")).clicked() {
                            let (core, j, b) = (self.core.clone(), jid.clone(), *block);
                            self.task(async move { core.wa.report(&core, &j, b).await }, |app, _| app.notify(tr("Reported")));
                            keep = false;
                        }
                        if btn(ui, tr("Cancel")).clicked() {
                            keep = false;
                        }
                    });
                }
                Dialog::More(md) => {
                    if !self.more_dialog(ui, md) {
                        keep = false;
                    }
                }
                Dialog::Schedule { date, time } => {
                    label(ui, tr("Schedule message"), 18.0, TEXT());
                    ui.add_space(6.0);
                    let preview: String = self.composer.chars().take(160).collect();
                    para(ui, &preview, 13.5, MUTED());
                    ui.add_space(10.0);
                    hrow(ui, |ui| {
                        ui.add(TextEdit::singleline(date).hint_text("YYYY-MM-DD").desired_width(130.0));
                        ui.add(TextEdit::singleline(time).hint_text("HH:MM").desired_width(80.0));
                    });
                    ui.add_space(6.0);
                    wrap_row(ui, |ui| {
                        for (label_, mins) in [("In 1 hour", 60i64), ("Tonight 20:00", -1), ("Tomorrow 09:00", -2)] {
                            if chip(ui, tr(label_), false).clicked() {
                                let now = Local::now();
                                let t = match mins {
                                    -1 => now.date_naive().and_hms_opt(20, 0, 0).and_then(|d| d.and_local_timezone(Local).single()),
                                    -2 => (now.date_naive() + chrono::Duration::days(1)).and_hms_opt(9, 0, 0).and_then(|d| d.and_local_timezone(Local).single()),
                                    m => Some(now + chrono::Duration::minutes(m)),
                                };
                                if let Some(t) = t {
                                    *date = t.format("%Y-%m-%d").to_string();
                                    *time = t.format("%H:%M").to_string();
                                }
                            }
                        }
                    });
                    let at = chrono::NaiveDateTime::parse_from_str(&format!("{} {}", date.trim(), time.trim()), "%Y-%m-%d %H:%M")
                        .ok()
                        .and_then(|d| d.and_local_timezone(Local).single())
                        .map(|d| d.timestamp())
                        .filter(|t| *t > chrono::Utc::now().timestamp());
                    ui.add_space(10.0);
                    farrow(ui, |ui| {
                        match at {
                            Some(at) if !self.composer.trim().is_empty() => {
                                if primary_button(ui, tr("Schedule")).clicked() {
                                    if let Some(jid) = self.selected.clone() {
                                        let text = std::mem::take(&mut self.composer);
                                        self.schedule(&jid, &text, at);
                                    }
                                    keep = false;
                                }
                            }
                            _ => {
                                label(ui, tr("Pick a time in the future"), 12.5, MUTED());
                            }
                        }
                        if btn(ui, tr("Cancel")).clicked() {
                            keep = false;
                        }
                    });
                }
                Dialog::EditText { title, field, value, multiline } => {
                    label(ui, tr(title), 18.0, TEXT());
                    ui.add_space(10.0);
                    if *multiline {
                        text_area(ui, value, "", 4, f32::INFINITY);
                    } else {
                        text_field(ui, value, "", uid("edit_text")).request_focus();
                    }
                    ui.add_space(12.0);
                    farrow(ui, |ui| {
                        if primary_button(ui, tr("Save")).clicked() {
                            let (core, v, f) = (self.core.clone(), value.trim().to_string(), field.clone());
                            self.task(
                                async move {
                                    match &f {
                                        EditField::GroupSubject(j) => core.wa.group_set_subject(&core, j, &v).await,
                                        EditField::GroupDescription(j) => core.wa.group_set_description(j, &v).await,
                                        EditField::MyName => core.wa.set_push_name(&v).await,
                                        EditField::MyLabel(j) => core.wa.set_my_label(&core, j, &v).await,
                                        EditField::ChannelName(j) => core.wa.update_channel(&core, j, Some(&v), None).await,
                                        EditField::ChannelDescription(j) => core.wa.update_channel(&core, j, None, Some(&v)).await,
                                        EditField::ChannelPost(j, id) => core.edit(Actor::Human, j, id, &v).await,
                                        EditField::StatusText => core.wa.post_status(&core, &v, STATUS_COLORS[0]).await,
                                    }?;
                                    Ok(f)
                                },
                                |app, f: EditField| {
                                    match &f {
                                        EditField::GroupSubject(j) | EditField::GroupDescription(j) => app.load_group(j, true),
                                        EditField::MyLabel(j) => {
                                            app.load_group(j, true);
                                            app.msgs_dirty = true;
                                        }
                                        EditField::ChannelName(_) | EditField::ChannelDescription(_) => app.chan.list_at = None,
                                        EditField::ChannelPost(..) => app.msgs_dirty = true,
                                        _ => {}
                                    }
                                    app.profile_loaded = false;
                                    app.notify(tr("Saved"));
                                },
                            );
                            keep = false;
                        }
                        if btn(ui, tr("Cancel")).clicked() {
                            keep = false;
                        }
                    });
                }
            });
        });
        if modal.should_close() {
            keep = false;
        }
        if keep && self.dialog.is_none() {
            self.dialog = Some(d);
        }
    }

    pub(super) fn show_msg_info(&mut self, m: &Message) {
        let receipts = self.core.store.receipts(&m.chat_jid, &m.id).unwrap_or_default();
        self.dialog = Some(Dialog::MsgInfo { msg: m.clone(), receipts });
    }

    // ------------------------------------------------------------ status

    pub(super) fn status_page(&mut self, ui: &mut egui::Ui) {
        if self.status_dirty {
            self.status_dirty = false;
            self.statuses = self.core.store.statuses().unwrap_or_default();
            self.status_viewed = self.core.store.viewed_statuses().unwrap_or_default();
        }
        // group by poster, newest group first
        let mut posters: Vec<(String, String, Vec<Message>)> = Vec::new();
        for m in &self.statuses {
            let key = if m.from_me { "me".to_string() } else { m.sender.clone() };
            match posters.iter_mut().find(|p| p.0 == key) {
                Some(p) => p.2.push(m.clone()),
                None => posters.push((key, if m.from_me { tr("My status").to_string() } else { m.sender_name.clone() }, vec![m.clone()])),
            }
        }
        posters.sort_by_key(|p| std::cmp::Reverse(p.2.last().map(|m| m.ts).unwrap_or(0)));
        let muted = self.status_muted_set();
        let mine: Vec<Message> = posters.iter().find(|p| p.0 == "me").map(|p| p.2.clone()).unwrap_or_default();
        let viewed = |items: &[Message]| items.iter().all(|m| self.status_viewed.contains(&m.id));
        // like WhatsApp: updates you haven't opened, then ones you have, then muted people
        let section = |key: &str, items: &[Message]| if muted.contains(key) { 2 } else if viewed(items) { 1 } else { 0 };
        let sections: Vec<u8> = posters.iter().map(|p| if p.0 == "me" { 9 } else { section(&p.0, &p.2) }).collect();
        let (mut add_text, mut add_media, mut privacy) = (false, false, false);
        side_panel("status_list").resizable(false).exact_size(360.0).frame(Frame::new().fill(SURFACE())).show(ui, |ui| {
            Frame::new().inner_margin(Margin { left: 16, right: 16, top: 18, bottom: 8 }).show(ui, |ui| {
                hrow(ui, |ui| {
                    label(ui, tr("Status"), 22.0, TEXT());
                    farrow(ui, |ui| {
                        let r = icon_button(ui, Icon::Dots, tr("Menu"));
                        menu_of(&r).show(|ui| {
                            ui.set_min_width(200.0);
                            if btn(ui, tr("Status privacy")).clicked() {
                                privacy = true;
                            }
                        });
                        let r = icon_button(ui, Icon::Plus, tr("Add status"));
                        menu_of(&r).show(|ui| {
                            ui.set_min_width(200.0);
                            if btn(ui, tr("Photos & videos")).clicked() {
                                add_media = true;
                            }
                            if btn(ui, tr("Camera")).clicked() {
                                self.open_camera(super::cameraui::For::Status);
                            }
                            if btn(ui, tr("Text")).clicked() {
                                add_text = true;
                            }
                        });
                    });
                });
            });
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                // My status, always first
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 72.0), Sense::click());
                let on = self.status_view.as_ref().is_some_and(|v| v.0 == "me");
                if on {
                    ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 1.0)), 10, RAISED());
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 1.0)), 10, HOVER());
                }
                let mx = |x: f32| if he() { rect.left() + rect.right() - x } else { x };
                let c = Pos2::new(mx(rect.left() + 42.0), rect.center().y);
                let me_jid = self.core.wa.me().unwrap_or_default();
                if !mine.is_empty() {
                    status_ring(ui.painter(), c, 24.0, &vec![false; mine.len()]);
                }
                // my photo when it's loaded, else the plain silhouette (not "MS" initials)
                self.avatar_at(ui, c, 20.0, "Unknown contact", &me_jid);
                if mine.is_empty() {
                    let b = c + Vec2::new(if he() { -15.0 } else { 15.0 }, 15.0);
                    ui.painter().circle_filled(b, 9.0, ACCENT());
                    ui.painter().circle_stroke(b, 9.0, Stroke::new(2.0, SURFACE()));
                    let st = Stroke::new(1.8, ON_ACCENT());
                    ui.painter().line_segment([b - Vec2::new(4.0, 0.0), b + Vec2::new(4.0, 0.0)], st);
                    ui.painter().line_segment([b - Vec2::new(0.0, 4.0), b + Vec2::new(0.0, 4.0)], st);
                }
                let g = truncated(ui.painter(), tr("My status"), FontId::proportional(15.0), TEXT(), rect.width() - 110.0);
                let x = if he() { mx(rect.left() + 76.0) - g.size().x } else { rect.left() + 76.0 };
                ui.painter().galley(Pos2::new(x, rect.center().y - 18.0), g, TEXT());
                let sub = match mine.last() {
                    Some(last) => status_time(last.ts),
                    None => tr("Click to add status update").to_string(),
                };
                let sub = line_galley(ui.painter(), &sub, FontId::proportional(12.5), MUTED());
                let x = if he() { mx(rect.left() + 76.0) - sub.size().x } else { rect.left() + 76.0 };
                ui.painter().galley(Pos2::new(x, rect.center().y + 3.0), sub, MUTED());
                if mine.is_empty() {
                    menu_of(&resp).show(|ui| {
                        ui.set_min_width(200.0);
                        if btn(ui, tr("Photos & videos")).clicked() {
                            add_media = true;
                        }
                        if btn(ui, tr("Camera")).clicked() {
                            self.open_camera(super::cameraui::For::Status);
                        }
                        if btn(ui, tr("Text")).clicked() {
                            add_text = true;
                        }
                    });
                } else if resp.clicked() {
                    self.status_view = Some(("me".into(), 0, Instant::now()));
                }
                if posters.iter().all(|p| p.0 == "me") {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| label(ui, tr("No status updates in the last 24 hours"), 14.0, MUTED()));
                }
                for (sec, title) in [(0u8, tr("RECENT")), (1, tr("VIEWED")), (2, tr("MUTED"))] {
                    if !sections.contains(&sec) {
                        continue;
                    }
                    section_label(ui, title);
                    for ((key, name, items), _) in posters.iter().zip(&sections).filter(|(_, s)| **s == sec) {
                        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 66.0), Sense::click());
                        let on = self.status_view.as_ref().is_some_and(|v| &v.0 == key);
                        if on {
                            ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 1.0)), 10, RAISED());
                        } else if resp.hovered() {
                            ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 1.0)), 10, HOVER());
                        }
                        let mx = |x: f32| if he() { rect.left() + rect.right() - x } else { x };
                        let c = Pos2::new(mx(rect.left() + 42.0), rect.center().y);
                        let seen: Vec<bool> = items.iter().map(|m| self.status_viewed.contains(&m.id)).collect();
                        status_ring(ui.painter(), c, 24.0, &seen);
                        self.avatar_at(ui, c, 20.0, name, key);
                        let g = truncated(ui.painter(), name, FontId::proportional(15.0), TEXT(), rect.width() - 110.0);
                        let x = if he() { mx(rect.left() + 76.0) - g.size().x } else { rect.left() + 76.0 };
                        ui.painter().galley(Pos2::new(x, rect.center().y - 18.0), g, TEXT());
                        let sub = line_galley(ui.painter(), &status_time(items.last().map(|m| m.ts).unwrap_or(0)), FontId::proportional(12.5), MUTED());
                        let x = if he() { mx(rect.left() + 76.0) - sub.size().x } else { rect.left() + 76.0 };
                        ui.painter().galley(Pos2::new(x, rect.center().y + 3.0), sub, MUTED());
                        if resp.clicked() {
                            // start at the first update not seen yet, like the phone
                            let first = items.iter().position(|m| !self.status_viewed.contains(&m.id)).unwrap_or(0);
                            self.status_view = Some((key.clone(), first, Instant::now()));
                        }
                    }
                }
            });
        });
        if add_text {
            self.dialog = Some(Dialog::EditText { title: "Text status", field: EditField::StatusText, value: String::new(), multiline: true });
        }
        if add_media {
            self.pick_status_media();
        }
        if privacy {
            self.open_status_privacy();
        }
        egui::CentralPanel::no_frame().frame(Frame::new().fill(Color32::from_rgb(0x0B, 0x0C, 0x0D))).show(ui, |ui| {
            let Some((key, idx, started)) = self.status_view.clone() else {
                ui.centered_and_justified(|ui| label(ui, tr("Click on a contact to view their status updates"), 14.0, MUTED()));
                return;
            };
            let Some((_, name, items)) = posters.iter().find(|p| p.0 == key) else {
                self.status_view = None;
                return;
            };
            let idx = idx.min(items.len() - 1);
            let m = &items[idx];
            if !m.from_me && !self.status_viewed.contains(&m.id) {
                self.status_viewed.insert(m.id.clone());
                let _ = self.core.store.mark_status_viewed(&m.id);
            }
            let area = ui.available_rect_before_wrap();
            // progress bars
            let n = items.len() as f32;
            let w = (area.width() - 80.0).min(600.0);
            let left = area.center().x - w / 2.0;
            let seg = w / n;
            let dur = 6.0;
            let t = (started.elapsed().as_secs_f32() / dur).min(1.0);
            for i in 0..items.len() {
                // in Hebrew the first update is on the right and bars fill leftwards
                let slot = if he() { items.len() - 1 - i } else { i };
                let r = Rect::from_min_size(Pos2::new(left + slot as f32 * seg + 2.0, area.top() + 14.0), Vec2::new(seg - 4.0, 3.0));
                ui.painter().rect_filled(r, 2, Color32::from_white_alpha(60));
                let frac = if i < idx { 1.0 } else if i == idx { t } else { 0.0 };
                let fill = if he() {
                    Rect::from_min_max(Pos2::new(r.right() - r.width() * frac, r.top()), r.max)
                } else {
                    Rect::from_min_size(r.min, Vec2::new(r.width() * frac, 3.0))
                };
                ui.painter().rect_filled(fill, 2, Color32::WHITE);
            }
            let head = if he() { format!("\u{200F}{name}\u{200F}  ·  {}", status_time(m.ts)) } else { format!("{name}  ·  {}", status_time(m.ts)) };
            if he() {
                bidi_text(ui.painter(), Pos2::new(left + w, area.top() + 30.0), Align2::RIGHT_TOP, &head, FontId::proportional(14.0), Color32::WHITE);
            } else {
                bidi_text(ui.painter(), Pos2::new(left, area.top() + 30.0), Align2::LEFT_TOP, &head, FontId::proportional(14.0), Color32::WHITE);
            }
            let content = Rect::from_center_size(area.center() - Vec2::new(0.0, 15.0), Vec2::new(w, area.height() - 210.0));
            let info = media_info(m);
            if info.kind == MediaKind::Image {
                if let Some(Tex::Ready(tex)) = self.media.full(ui.ctx(), &self.core, m) {
                    let size = tex.resolution_vec2();
                    let k = (content.width() / size.x).min(content.height() / size.y);
                    egui::Image::from_texture(tex).paint_at(ui, Rect::from_center_size(content.center(), size * k));
                }
            } else {
                let argb = crate::wa::decode_raw(m)
                    .and_then(|r| r.get_base_message().extended_text_message.as_option().and_then(|e| e.background_argb))
                    .unwrap_or(STATUS_COLORS[0]);
                let bg = Color32::from_rgb((argb >> 16) as u8, (argb >> 8) as u8, argb as u8);
                ui.painter().rect_filled(content, 12, bg);
                if info.kind == MediaKind::Video {
                    paint_icon(ui.painter(), Icon::Play, Rect::from_center_size(content.center(), Vec2::splat(40.0)), Color32::WHITE);
                }
            }
            let text = if info.kind != MediaKind::None { info.caption.clone() } else { m.text.clone() };
            if !text.is_empty() {
                let g = text::rtl_galley(ui.painter(), &text, FontId::proportional(if info.kind == MediaKind::None { 26.0 } else { 15.0 }), Color32::WHITE, content.width() - 60.0, false);
                let pos = if info.kind == MediaKind::None { content.center() - g.size() / 2.0 } else { Pos2::new(content.center().x - g.size().x / 2.0, content.bottom() - g.size().y - 16.0) };
                ui.painter().galley(pos, g, Color32::WHITE);
            }
            let click = ui.interact(content, uid("status_click"), Sense::click());
            let advance = |app: &mut KestrelApp, to: isize| {
                let next = idx as isize + to;
                if next < 0 {
                    app.status_view = Some((key.clone(), 0, Instant::now()));
                } else if next as usize >= items.len() {
                    app.status_view = None;
                } else {
                    app.status_view = Some((key.clone(), next as usize, Instant::now()));
                }
            };
            if click.clicked() {
                let x = click.interact_pointer_pos().map(|p| p.x).unwrap_or(content.right());
                // the "back" half is the start side: left in English, right in Hebrew
                let back = (x < content.center().x) != he();
                advance(self, if back { -1 } else { 1 });
            } else if t >= 1.0 && !self.status_reply_focus {
                advance(self, 1);
            }
            if info.kind == MediaKind::Video && click.double_clicked() {
                self.open_media(m);
            }
            if !m.from_me {
                self.status_actions(ui, m, area, w);
            }
            // my own status: how many saw it, and who (from their read receipts)
            if m.from_me {
                let me = self.core.wa.me().unwrap_or_default();
                let viewers: Vec<crate::store::Receipt> =
                    self.core.store.receipts("status@broadcast", &m.id).unwrap_or_default().into_iter().filter(|r| r.who != me && r.status >= 3).collect();
                let vid = uid(("status_viewers", &m.id));
                let mut open = ui.data(|d| d.get_temp::<bool>(vid)).unwrap_or(false);
                let pill = Rect::from_center_size(Pos2::new(area.center().x, area.bottom() - 40.0), Vec2::new(150.0, 34.0));
                let r = ui.interact(pill, vid.with("pill"), Sense::click());
                ui.painter().rect_filled(pill, 17, Color32::from_white_alpha(if r.hovered() { 50 } else { 30 }));
                bidi_text(ui.painter(), pill.center(), Align2::CENTER_CENTER, &format!("👁  {} {}", viewers.len(), tr("views")), FontId::proportional(14.0), Color32::WHITE);
                if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    open = !open;
                    ui.data_mut(|d| d.insert_temp(vid, open));
                }
                // the timer waits while the list is open
                self.status_reply_focus = open;
                if open {
                    let list = Rect::from_min_max(Pos2::new(area.center().x - w.min(360.0) / 2.0, area.bottom() - 330.0), Pos2::new(area.center().x + w.min(360.0) / 2.0, area.bottom() - 66.0));
                    ui.painter().rect_filled(list, 12, SURFACE());
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(list.shrink(12.0)).layout(col_layout()));
                    label(&mut child, &format!("{} · {}", tr("Viewed by"), viewers.len()), 14.0, TEXT());
                    child.add_space(6.0);
                    ScrollArea::vertical().id_salt(vid.with("list")).show(&mut child, |ui| {
                        if viewers.is_empty() {
                            label(ui, tr("No views yet"), 13.0, MUTED());
                        }
                        for v in &viewers {
                            let name = self.core.person(&v.who).line();
                            hrow(ui, |ui| {
                                label(ui, &name, 14.0, TEXT());
                                farrow(ui, |ui| label(ui, &time_label(v.ts), 12.0, MUTED()));
                            });
                        }
                    });
                }
            }
            // reply box
            if !m.from_me {
                let rr = Rect::from_center_size(Pos2::new(area.center().x, area.bottom() - 40.0), Vec2::new(w, 40.0));
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rr).layout(row_layout()));
                let resp = text_field(&mut child, &mut self.status_reply, tr("Reply…"), uid("status_reply"));
                self.status_reply_focus = resp.has_focus();
                if resp.lost_focus() && child.input(|i| i.key_pressed(Key::Enter)) && !self.status_reply.trim().is_empty() {
                    let (core, txt, mm) = (self.core.clone(), std::mem::take(&mut self.status_reply), m.clone());
                    let to = mm.sender.clone();
                    self.task(async move { core.wa.reply_to(&core, &mm, &to, &txt, &[]).await }, |app, _| app.notify(tr("Sent")));
                }
            }
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        });
    }

    // ------------------------------------------------------------ settings extras

    /// Part 0: profile (name, about, photo). Part 1: privacy.
    pub(super) fn profile_section(&mut self, ui: &mut egui::Ui, part: u8) {
        if !self.profile_loaded {
            self.profile_loaded = true;
            if let Some(me) = self.core.wa.me() {
                self.my_about = self.core.store.about(&me).map(|a| a.0).unwrap_or_default();
                let core = self.core.clone();
                self.task(async move { Ok(core.wa.about(&core, &me).await.unwrap_or_default()) }, |app, a: String| app.my_about = a);
            }
            let core = self.core.clone();
            self.task(async move { core.wa.privacy().await }, |app, p| app.privacy = p);
            let core = self.core.clone();
            self.task(async move { core.wa.refresh_blocklist(&core).await }, |app, _| app.blocked = app.core.store.blocked().unwrap_or_default());
        }
        if part == 0 {
        card(ui, |ui| {
            hrow_top(ui, |ui| {
                let me = self.core.wa.me().unwrap_or_default();
                let name = self.core.wa.my_name();
                let (r, resp) = ui.allocate_exact_size(Vec2::splat(84.0), Sense::click());
                self.avatar_at(ui, r.center(), 42.0, &name, &me);
                menu_of(&resp.on_hover_cursor(egui::CursorIcon::PointingHand).tip(tr("Change profile photo"))).show(|ui| {
                    self.photo_menu(ui, super::cameraui::For::Profile, None);
                });
                ui.add_space(8.0);
                ui.with_layout(col_layout(), |ui| {
                    label(ui, tr("Your name"), 12.5, MUTED());
                    hrow(ui, |ui| {
                        label(ui, if name.is_empty() { "—" } else { &name }, 15.0, TEXT());
                        if btn(ui, tr("Edit")).clicked() {
                            self.dialog = Some(Dialog::EditText { title: "Your name", field: EditField::MyName, value: name.clone(), multiline: false });
                        }
                    });
                    ui.add_space(4.0);
                    label(ui, tr("About"), 12.5, MUTED());
                    hrow(ui, |ui| {
                        let about = self.my_about.clone();
                        label(ui, if about.is_empty() { "—" } else { &about }, 15.0, TEXT());
                        if btn(ui, tr("Edit")).clicked() {
                            self.dialog = Some(Dialog::More(super::moreui::MoreDialog::About { text: about, emoji: String::new(), secs: 0 }));
                        }
                    });
                    ui.add_space(4.0);
                    label(ui, &pretty_jid(&me), 13.0, MUTED());
                });
            });
        });
        }
        if part != 1 {
            return;
        }

        card(ui, |ui| {
            if self.privacy.is_empty() {
                label(ui, tr("Loading…"), 13.5, MUTED());
            }
            let current = self.privacy.clone();
            for (cat, title, values) in PRIVACY {
                let Some(v) = current.iter().find(|(c, _)| c == cat).map(|(_, v)| v.clone()) else { continue };
                wrap_row(ui, |ui| {
                    ui.add_sized([150.0, 22.0], egui::Label::new(gal(ui, tr(title), 14.0, TEXT())));
                    for val in *values {
                        let t = match *val {
                            "all" => tr("Everyone"),
                            "contacts" => tr("My contacts"),
                            "contact_blacklist" => tr("My contacts except…"),
                            "none" => tr("Nobody"),
                            "match_last_seen" => tr("Same as last seen"),
                            "known" => tr("Known contacts"),
                            _ => val,
                        };
                        if *val == "contact_blacklist" && v != "contact_blacklist" {
                            continue;
                        }
                        if chip(ui, t, v == *val).clicked() && v != *val {
                            let (core, c, nv) = (self.core.clone(), cat.to_string(), val.to_string());
                            let (c2, nv2) = (c.clone(), nv.clone());
                            self.task(async move { core.wa.set_privacy(&c, &nv).await }, move |app, _| {
                                if let Some(e) = app.privacy.iter_mut().find(|(k, _)| *k == c2) {
                                    e.1 = nv2;
                                }
                            });
                        }
                    }
                });
            }
            ui.add_space(8.0);
            label(ui, &format!("{}  ·  {}", tr("Blocked contacts"), self.blocked.len()), 14.0, TEXT());
            let blocked = self.blocked.clone();
            for b in blocked.iter().take(50) {
                hrow(ui, |ui| {
                    label(ui, &b.name, 13.5, MUTED());
                    if btn(ui, tr("Unblock")).clicked() {
                        let (core, j) = (self.core.clone(), b.jid.clone());
                        self.task(async move { core.chat_action(Actor::Human, &j, ChatAction::Block(false)).await }, |app, _| {
                            app.profile_loaded = false;
                        });
                    }
                });
            }
        });
        ui.add_space(10.0);
        self.privacy_settings_extra(ui);
    }
}

/// The panel beside a chat, on the far side. In a window too narrow for both it takes all of it.
pub(super) fn beside(ui: &egui::Ui, id: &'static str, width: f32) -> egui::Panel {
    let room = ui.available_width();
    let side = if he() { egui::Panel::left(id) } else { egui::Panel::right(id) };
    side.resizable(false).exact_size(if room < width + 300.0 { room } else { width }).frame(Frame::new().fill(SURFACE()))
}

/// A child that fills the panel but never makes it wider or taller.
pub(super) fn fixed_child(ui: &mut egui::Ui) -> egui::Ui {
    let r = ui.max_rect();
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(Layout::top_down(Align::Min)));
    child.set_clip_rect(r.intersect(ui.clip_rect()));
    child
}

/// A row that wraps onto more lines instead of growing wider than its parent.
pub(super) fn wrap_row(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let w = ui.available_width();
    ui.allocate_ui_with_layout(Vec2::new(w, 0.0), row_layout().with_main_wrap(true), |ui| {
        ui.set_max_width(w);
        add(ui)
    });
}

/// A padded block in the info panel.
pub(super) fn info_block(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    Frame::new().inner_margin(Margin::symmetric(20, 12)).show(ui, |ui| {
        // never wider than what shows, also when something above it was too wide
        let w = ui.available_width().min((ui.clip_rect().right() - ui.max_rect().left() - 20.0).max(60.0));
        ui.set_width(w);
        ui.set_max_width(w);
        ui.with_layout(col_layout(), add);
    });
    ui.separator();
}

/// One-line text box that lays out Hebrew correctly.
pub(super) fn text_field(ui: &mut egui::Ui, value: &mut String, hint: &str, id: Id) -> egui::Response {
    let hint = gal(ui, hint, 14.5, MUTED());
    let r = edit_box(ui, value, id, Lines::One, 14.5, |t| t.hint_text(hint).desired_width(f32::INFINITY).margin(Margin::symmetric(10, 7))).response();
    super::smallui::edit_menu(&r, value, |_| {});
    r
}

/// A box for a password or a key: dots instead of letters. A right click pastes.
pub(super) fn secret_field(ui: &mut egui::Ui, value: &mut String, hint: &str, width: f32) -> egui::Response {
    let hint = gal(ui, hint, 14.5, MUTED());
    let side = if i18n::he() { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
    let r = ui.add(TextEdit::singleline(value).password(true).hint_text(hint).align(side).desired_width(width).margin(Margin::symmetric(10, 7)));
    super::smallui::edit_menu(&r, "", |_| {});
    r
}

/// A search box: Hebrew shown right to left and starting at the right, like WhatsApp's.
pub(super) fn search_field(ui: &mut egui::Ui, value: &mut String, hint: &str) -> egui::Response {
    let hint = gal(ui, hint, 14.0, MUTED());
    let id = ui.next_auto_id().with("search");
    let r = edit_box(ui, value, id, Lines::One, 14.0, |t| t.hint_text(hint).desired_width(f32::INFINITY).margin(Margin::symmetric(12, 8))).response();
    super::smallui::edit_menu(&r, value, |_| {});
    r
}

/// Several-line text box that lays out Hebrew correctly (descriptions, channel updates).
pub(super) fn text_area(ui: &mut egui::Ui, value: &mut String, hint: &str, rows: usize, width: f32) -> egui::Response {
    let id = ui.next_auto_id();
    text_area_id(ui, value, hint, rows, width, id)
}

/// The same with an id of its own: it keeps the keyboard when what's above it comes or goes.
pub(super) fn text_area_id(ui: &mut egui::Ui, value: &mut String, hint: &str, rows: usize, width: f32, id: Id) -> egui::Response {
    // The hint wraps like the text will: a long one would push the box wider than its panel.
    let hint = rtl_galley(ui.painter(), hint, FontId::proportional(14.5), MUTED(), width.min(ui.available_width()) - 24.0, true);
    let r = edit_box(ui, value, id, Lines::Many, 14.5, |t| t.hint_text(hint).desired_rows(rows).desired_width(width).margin(Margin::symmetric(12, 9))).response();
    super::smallui::edit_menu(&r, value, |_| {});
    r
}

/// What a poll / location / contact card / event message holds.
pub(super) enum Special {
    None,
    Poll { question: String, options: Vec<String>, multi: bool },
    Location { lat: f64, lon: f64, name: String },
    Contact { name: String, jid: Option<String> },
    /// `end` 0 = no end time; `place` and `maps` from the event's location; `link` a call link.
    Event { name: String, description: String, start: i64, end: i64, canceled: bool, place: String, maps: String, link: String },
    ViewOnce,
    /// A business message with buttons or a list.
    Choices(crate::boxes::Choices),
}

pub(super) fn special(m: &Message) -> Special {
    let Some(raw) = crate::wa::decode_raw(m) else { return Special::None };
    let b = raw.get_base_message();
    if b.view_once_message.as_option().is_some() || b.view_once_message_v2.as_option().is_some() {
        return Special::ViewOnce;
    }
    for p in [b.poll_creation_message.as_option(), b.poll_creation_message_v2.as_option(), b.poll_creation_message_v3.as_option()].into_iter().flatten() {
        return Special::Poll {
            question: p.name.clone().unwrap_or_default(),
            options: p.options.iter().filter_map(|o| o.option_name.clone()).collect(),
            multi: p.selectable_options_count.unwrap_or(0) != 1,
        };
    }
    if let Some(l) = b.location_message.as_option() {
        return Special::Location { lat: l.degrees_latitude.unwrap_or(0.0), lon: l.degrees_longitude.unwrap_or(0.0), name: l.name.clone().or_else(|| l.address.clone()).unwrap_or_default() };
    }
    if let Some(l) = b.live_location_message.as_option() {
        return Special::Location { lat: l.degrees_latitude.unwrap_or(0.0), lon: l.degrees_longitude.unwrap_or(0.0), name: tr("Live location").to_string() };
    }
    if let Some(c) = b.contact_message.as_option() {
        let vcard = c.vcard.clone().unwrap_or_default();
        let jid = vcard.split("waid=").nth(1).map(|r| r.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).filter(|d| !d.is_empty()).map(|d| format!("{d}@s.whatsapp.net"));
        return Special::Contact { name: c.display_name.clone().unwrap_or_default(), jid };
    }
    if let Some(e) = b.event_message.as_option() {
        let loc = e.location.as_option();
        let place = loc.map(|l| [l.name.clone().unwrap_or_default(), l.address.clone().unwrap_or_default()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
        let maps = loc
            .and_then(|l| Some((l.degrees_latitude?, l.degrees_longitude?)))
            .filter(|(a, b)| *a != 0.0 || *b != 0.0)
            .map(|(a, b)| format!("https://maps.google.com/?q={a},{b}"))
            .unwrap_or_default();
        let link = e.join_link.clone().filter(|l| l.starts_with("https://")).unwrap_or_default();
        return Special::Event {
            name: e.name.clone().unwrap_or_default(),
            description: e.description.clone().unwrap_or_default(),
            start: e.start_time.unwrap_or(0),
            end: e.end_time.unwrap_or(0),
            canceled: e.is_canceled.unwrap_or(false),
            place,
            maps,
            link,
        };
    }
    crate::boxes::choices(&raw).map_or(Special::None, Special::Choices)
}

/// The preview card a sender's phone attaches to a message with a link
/// (title, description, small picture). Kestrel never fetches the link itself.
#[derive(Clone)]
pub(super) struct LinkCard {
    pub title: String,
    pub description: String,
    pub url: String,
    pub thumb: Option<egui::TextureHandle>,
}

impl KestrelApp {
    pub(super) fn link_card(&mut self, ctx: &egui::Context, m: &Message) -> Option<LinkCard> {
        if !self.core.cfg().link_previews || !(m.text.contains("http") || m.text.contains("www.")) {
            return None;
        }
        let key = format!("{}|{}", m.chat_jid, m.id);
        if let Some(c) = self.link_cards.get(&key) {
            return c.clone();
        }
        let card = (|| {
            let raw = crate::wa::decode_raw(m)?;
            let e = raw.get_base_message().extended_text_message.as_option()?.clone();
            let title = e.title.clone().unwrap_or_default();
            let description = e.description.clone().unwrap_or_default();
            if title.trim().is_empty() && description.trim().is_empty() {
                return None;
            }
            let url = e.matched_text.clone().filter(|u| !u.is_empty()).or_else(|| m.text.split_whitespace().find(|w| w.starts_with("http") || w.starts_with("www.")).map(str::to_string))?;
            let url = if url.starts_with("http") { url } else { format!("https://{url}") };
            let thumb = e.jpeg_thumbnail.as_ref().filter(|b| !b.is_empty()).and_then(|b| image::load_from_memory(b).ok()).map(|img| {
                let rgba = img.to_rgba8();
                let ci = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
                ctx.load_texture(format!("link-{key}"), ci, egui::TextureOptions::LINEAR)
            });
            Some(LinkCard { title, description, url, thumb })
        })();
        if self.link_cards.len() > 400 {
            self.link_cards.clear();
        }
        self.link_cards.insert(key, card.clone());
        card
    }
}

/// Draws a link preview card; click opens the link.
pub(super) fn link_card_ui(ui: &mut egui::Ui, card: &LinkCard, w: f32) -> egui::Response {
    let resp = Frame::new()
        .fill(Color32::from_black_alpha(if LIGHT.load(std::sync::atomic::Ordering::Relaxed) { 14 } else { 46 }))
        .corner_radius(8)
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(w - 16.0);
            ui.horizontal(|ui| {
                let text_w = if card.thumb.is_some() { w - 16.0 - 72.0 } else { w - 16.0 };
                let draw_thumb = |ui: &mut egui::Ui| {
                    if let Some(t) = &card.thumb {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
                        // centre-crop to a square
                        let size = t.resolution_vec2();
                        let a = size.x / size.y.max(1.0);
                        let uv = if a > 1.0 {
                            let u = (1.0 - 1.0 / a) / 2.0;
                            Rect::from_min_max(Pos2::new(u, 0.0), Pos2::new(1.0 - u, 1.0))
                        } else {
                            let v = (1.0 - a) / 2.0;
                            Rect::from_min_max(Pos2::new(0.0, v), Pos2::new(1.0, 1.0 - v))
                        };
                        egui::Image::from_texture(t).uv(uv).corner_radius(6).paint_at(ui, r);
                    }
                };
                let body = |ui: &mut egui::Ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let p = ui.painter().clone();
                        if !card.title.is_empty() {
                            ui.add(egui::Label::new(truncated(&p, &card.title, FontId::new(14.0, egui::FontFamily::Name("bold".into())), TEXT(), text_w)));
                        }
                        if !card.description.is_empty() {
                            let d: String = card.description.chars().take(140).collect::<String>().replace('\n', " ");
                            ui.add(egui::Label::new(rtl_galley(&p, &d, FontId::proportional(12.5), MUTED(), text_w, false)));
                        }
                        let host = card.url.split("://").nth(1).unwrap_or(&card.url).split('/').next().unwrap_or("").trim_start_matches("www.").to_string();
                        ui.add(egui::Label::new(truncated(&p, &host, FontId::proportional(12.0), MUTED(), text_w)));
                    });
                };
                // The row already runs right-to-left in Hebrew, so the picture lands on the start side either way.
                draw_thumb(ui);
                body(ui);
            });
        })
        .response;
    let resp = resp.interact(Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// The ring around a status avatar: one arc per update, green until opened.
fn status_ring(p: &Painter, c: Pos2, r: f32, seen: &[bool]) {
    let n = seen.len().max(1);
    let viewed = Color32::from_rgb(0x86, 0x96, 0xA0);
    if n == 1 {
        p.circle_stroke(c, r, Stroke::new(2.2, if seen.first().copied().unwrap_or(false) { viewed } else { ACCENT() }));
        return;
    }
    let gap = 0.16_f32.min(std::f32::consts::TAU / n as f32 * 0.3);
    let span = std::f32::consts::TAU / n as f32;
    for (i, s) in seen.iter().enumerate() {
        let a0 = -std::f32::consts::FRAC_PI_2 + i as f32 * span + gap / 2.0;
        let a1 = a0 + span - gap;
        let steps = 24;
        let pts: Vec<Pos2> = (0..=steps).map(|k| {
            let a = a0 + (a1 - a0) * k as f32 / steps as f32;
            c + Vec2::new(a.cos(), a.sin()) * r
        }).collect();
        p.add(egui::Shape::line(pts, Stroke::new(2.2, if *s { viewed } else { ACCENT() })));
    }
}

/// "Today 21:43" / "Yesterday 21:43": statuses only last a day, so the hour matters.
fn status_time(ts: i64) -> String {
    match Local.timestamp_opt(ts, 0).single() {
        Some(d) if ts > 0 => format!("{} {}", day_label(ts), d.format("%H:%M")),
        _ => String::new(),
    }
}

/// "📅  Name  ·  Friday 19:00". In Hebrew it starts with a right-to-left mark
/// (and one after the name) so an English event name doesn't flip the line.
pub(super) fn event_line(name: &str, start: i64) -> String {
    if he() {
        format!("\u{200F}📅  {name}\u{200F}  ·  {}", event_when(start))
    } else {
        format!("📅  {name}  ·  {}", event_when(start))
    }
}

/// When an event starts: "Today 19:00", "Tomorrow 19:00", "Fri 19:00" or "Fri, 03/01/2027 19:00".
pub(super) fn event_when(ts: i64) -> String {
    let Some(d) = Local.timestamp_opt(ts, 0).single() else { return String::new() };
    let hm = d.format("%H:%M");
    match (d.date_naive() - Local::now().date_naive()).num_days() {
        0 => format!("{} {hm}", tr("Today")),
        1 => format!("{} {hm}", tr("Tomorrow")),
        2..=6 => format!("{} {hm}", weekday(d.weekday())),
        _ => format!("{}, {} {hm}", weekday(d.weekday()), d.format("%d/%m/%Y")),
    }
}

impl KestrelApp {
    /// A group's upcoming (or still running) events that aren't canceled,
    /// soonest first: (message id, name, start, end).
    pub(super) fn upcoming_events(&mut self, jid: &str) -> Vec<(String, String, i64, i64)> {
        if !jid.ends_with("@g.us") {
            return Vec::new();
        }
        if let Some((at, v)) = self.more.events.get(jid) {
            if at.elapsed() < Duration::from_secs(10) {
                return v.clone();
            }
        }
        let now = chrono::Utc::now().timestamp();
        let mut v: Vec<(String, String, i64, i64)> = self
            .core
            .store
            .media_in_chat(jid, &["event"], 50)
            .unwrap_or_default()
            .iter()
            .filter_map(|m| match special(m) {
                // Still on until it ends (or 2 hours after it started when it has no end).
                Special::Event { name, start, end, canceled: false, .. } if start > 0 && (if end > start { end } else { start + 7200 }) > now => Some((m.id.clone(), name, start, end)),
                _ => None,
            })
            .collect();
        v.sort_by_key(|e| e.2);
        if self.more.events.len() > 200 {
            self.more.events.clear();
        }
        self.more.events.insert(jid.to_string(), (Instant::now(), v.clone()));
        v
    }

    /// Group info: "Events" with what's coming up; click jumps to the event.
    pub(super) fn events_block(&mut self, ui: &mut egui::Ui, jid: &str) {
        let events = self.upcoming_events(jid);
        if events.is_empty() {
            return;
        }
        let mut jump = None;
        info_block(ui, |ui| {
            label(ui, &format!("{}  ·  {}", tr("Upcoming events"), events.len()), 13.0, MUTED());
            for (id, name, start, _) in events.iter().take(10) {
                if list_link(ui, &event_line(name, *start)).clicked() {
                    jump = Some(id.clone());
                }
            }
        });
        if let Some(id) = jump {
            self.right = Right::None;
            self.jump_to = Some(id);
        }
    }
}
