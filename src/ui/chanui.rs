//! Channels, laid out like WhatsApp: followed channels on the side (picture,
//! last update, time, unread count), a channel's updates as chat bubbles with
//! their photos and videos, reaction counts under each one, forward and react
//! on hover, and a channel info panel. Also the rail badges (missed calls, new
//! status updates, unread channel updates).

use std::collections::HashMap;

use futures::StreamExt;

use super::*;
use crate::chan::{PostMeta, compact};

#[derive(Default)]
pub(super) struct ChanState {
    /// Reaction counts and views by "channel|message id".
    pub meta: HashMap<String, PostMeta>,
    pub synced_at: HashMap<String, Instant>,
    pub list_at: Option<Instant>,
    pub query: String,
    /// The chat that was open before switching to Channels, and the channel
    /// that was open before switching back.
    pub prev_chat: Option<String>,
    pub last_channel: Option<String>,
    /// Admin posting box.
    pub post: String,
    badges_at: Option<Instant>,
    badges: (i64, i64, i64),
    /// The Calls / Status tab is open and was marked seen (saved once on the
    /// way in and once on the way out, never every frame).
    calls_open: bool,
    status_open: bool,
}

const LIST_EVERY: Duration = Duration::from_secs(10 * 60);
const OPEN_EVERY: Duration = Duration::from_secs(60);

pub(super) fn is_channel(jid: &str) -> bool {
    jid.ends_with("@newsletter")
}

impl KestrelApp {
    // ------------------------------------------------------------ rail badges

    fn badge_counts(&mut self) -> (i64, i64, i64) {
        if self.chan.badges_at.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
            self.chan.badges_at = Some(Instant::now());
            let cfg = self.core.cfg();
            let st = &self.core.store;
            self.chan.badges = (
                st.missed_calls_since(cfg.calls_seen).unwrap_or(0),
                st.new_statuses_since(cfg.status_seen).unwrap_or(0),
                st.unread_channels().unwrap_or(0),
            );
        }
        self.chan.badges
    }

    pub(super) fn missed_calls_badge(&mut self) -> Option<String> {
        let open = self.view == View::Calls;
        if open != self.chan.calls_open {
            self.chan.calls_open = open;
            self.core.update_config(|c| c.calls_seen = chrono::Utc::now().timestamp());
            self.chan.badges_at = None;
        }
        if open {
            return None;
        }
        let n = self.badge_counts().0;
        (n > 0).then(|| n.to_string())
    }

    pub(super) fn status_badge(&mut self) -> Option<String> {
        let open = self.view == View::Status;
        if open != self.chan.status_open {
            self.chan.status_open = open;
            self.core.update_config(|c| c.status_seen = chrono::Utc::now().timestamp());
            self.chan.badges_at = None;
        }
        if open {
            return None;
        }
        (self.badge_counts().1 > 0).then(String::new)
    }

    pub(super) fn channels_badge(&mut self) -> Option<String> {
        (self.view != View::Channels && self.badge_counts().2 > 0).then(String::new)
    }

    // ------------------------------------------------------------ syncing

    /// Keeps the followed list and the open channel fresh.
    pub(super) fn chan_tick(&mut self) {
        if !matches!(self.conn, ConnState::Connected { .. }) {
            return;
        }
        if self.chan.list_at.is_none_or(|t| t.elapsed() > LIST_EVERY) {
            self.chan.list_at = Some(Instant::now());
            let core = self.core.clone();
            self.task(
                async move {
                    // Quietly: a failed refresh just tries again next time.
                    let Ok(list) = core.wa.channels_full(&core).await else {
                        return Ok::<_, anyhow::Error>(None);
                    };
                    // Last update of every channel, for the list (a few at a time).
                    let jids: Vec<String> = list.iter().map(|c| c.jid.clone()).collect();
                    let metas: Vec<(String, HashMap<String, PostMeta>)> = futures::stream::iter(jids)
                        .map(|j| {
                            let core = core.clone();
                            async move { core.wa.sync_channel(&core, &j, 10).await.ok().map(|m| (j, m)) }
                        })
                        .buffer_unordered(3)
                        .filter_map(|x| async move { x })
                        .collect()
                        .await;
                    Ok(Some((list, metas)))
                },
                |app, got: Option<(Vec<crate::features::Channel>, Vec<(String, HashMap<String, PostMeta>)>)>| {
                    let Some((list, metas)) = got else { return };
                    app.channels = list;
                    app.channels_loaded = true;
                    for (j, m) in metas {
                        app.chan.synced_at.insert(j.clone(), Instant::now());
                        for (id, pm) in m {
                            app.chan.meta.insert(format!("{j}|{id}"), pm);
                        }
                    }
                    app.chan.badges_at = None;
                },
            );
        }
        if let Some(j) = self.selected.clone().filter(|j| is_channel(j)) {
            if self.chan.synced_at.get(&j).is_none_or(|t| t.elapsed() > OPEN_EVERY) {
                self.sync_open_channel(&j);
            }
        }
    }

    fn sync_open_channel(&mut self, jid: &str) {
        if self.chan.synced_at.get(jid).is_some_and(|t| t.elapsed() < Duration::from_secs(5)) {
            return;
        }
        self.chan.synced_at.insert(jid.to_string(), Instant::now());
        let (core, j) = (self.core.clone(), jid.to_string());
        let j2 = j.clone();
        self.task(async move { Ok(core.wa.sync_channel(&core, &j, 50).await.unwrap_or_default()) }, move |app, m: HashMap<String, PostMeta>| {
            for (id, pm) in m {
                app.chan.meta.insert(format!("{j2}|{id}"), pm);
            }
            if app.selected.as_deref() == Some(j2.as_str()) {
                let _ = app.core.store.set_unread(&j2, 0);
                app.msgs_dirty = true;
            }
        });
    }

    /// Open a channel's updates on the right, staying on the Channels tab.
    pub(super) fn open_channel(&mut self, jid: &str) {
        if let Some(cur) = self.selected.clone().filter(|j| !is_channel(j)) {
            self.chan.prev_chat = Some(cur);
        }
        self.right = Right::None;
        self.open_chat(jid.to_string());
        self.view = View::Channels;
        self.chan.last_channel = Some(jid.to_string());
        let _ = self.core.store.set_unread(jid, 0);
        self.chan.badges_at = None;
        self.chats_dirty = true;
        self.sync_open_channel(jid);
    }

    /// Leaving the Channels tab: put back the chat that was open before.
    pub(super) fn leave_channels(&mut self) {
        if self.selected.as_deref().is_some_and(is_channel) {
            self.close_chat();
            if let Some(p) = self.chan.prev_chat.take() {
                self.open_chat(p);
            }
        }
    }

    /// Entering the Channels tab: reopen the last channel.
    pub(super) fn enter_channels(&mut self) {
        if self.view == View::Channels {
            return;
        }
        if let Some(cur) = self.selected.clone().filter(|j| !is_channel(j)) {
            self.chan.prev_chat = Some(cur);
            self.close_chat();
        }
        self.view = View::Channels;
        if let Some(j) = self.chan.last_channel.clone() {
            self.open_channel(&j);
        }
    }

    fn channel(&self, jid: &str) -> Option<crate::features::Channel> {
        self.channels.iter().find(|c| c.jid == jid).cloned()
    }

    // ------------------------------------------------------------ the page

    pub(super) fn channels_page(&mut self, ui: &mut egui::Ui) {
        if !self.channels_loaded && self.chan.list_at.is_none() {
            // Not connected yet: show what's stored.
            let core = self.core.clone();
            self.channels_loaded = true;
            self.task(
                async move {
                    let mut list = core.wa.channels().await.unwrap_or_default();
                    if list.is_empty() {
                        // offline or not answered yet: the channels stored here
                        list = core
                            .store
                            .channel_chats()
                            .unwrap_or_default()
                            .into_iter()
                            .map(|(jid, name, muted)| crate::features::Channel { jid, name: if name.is_empty() { tr("Channel").to_string() } else { name }, muted, ..Default::default() })
                            .collect();
                    }
                    Ok(list)
                },
                |app, list: Vec<crate::features::Channel>| {
                    if app.channels.is_empty() {
                        app.channels = list;
                    }
                },
            );
        }
        side_panel("channels_list")
            .resizable(true)
            .default_size(360.0)
            .size_range(280.0..=520.0)
            .frame(Frame::new().fill(SURFACE()))
            .show(ui, |ui| self.channel_list(ui));
        if self.selected.as_deref().is_some_and(is_channel) {
            self.conversation(ui);
        } else {
            egui::CentralPanel::no_frame().frame(Frame::new().fill(BG())).show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space((ui.available_height() / 2.0 - 90.0).max(20.0));
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
                    paint_icon(ui.painter(), Icon::Channel, r, MUTED());
                    ui.add_space(14.0);
                    label(ui, tr("Discover channels"), 22.0, TEXT());
                    ui.add_space(6.0);
                    para(ui, tr("Entertainment, sports, news, lifestyle, people and more. Follow the channels that interest you."), 14.0, MUTED());
                });
            });
        }
    }

    fn channel_list(&mut self, ui: &mut egui::Ui) {
        let mut pick: Option<&'static str> = None;
        Frame::new().inner_margin(Margin { left: 16, right: 16, top: 18, bottom: 8 }).show(ui, |ui| {
            hrow(ui, |ui| {
                label(ui, tr("Channels"), 22.0, TEXT());
                farrow(ui, |ui| {
                    let r = icon_button(ui, Icon::Plus, tr("New"));
                    menu_of(&r).show(|ui| {
                        ui.set_min_width(200.0);
                        for item in ["Create channel", "Find channels"] {
                            if btn(ui, tr(item)).clicked() {
                                pick = Some(item);
                            }
                        }
                    });
                });
            });
            ui.add_space(12.0);
            super::extra::search_field(ui, &mut self.chan.query, tr("Search"));
        });
        match pick {
            Some("Create channel") => self.dialog = Some(Dialog::More(super::moreui::MoreDialog::NewChannel { name: String::new(), description: String::new() })),
            Some("Find channels") => self.dialog = Some(Dialog::More(super::moreui::MoreDialog::FindChannel { link: String::new(), found: None, busy: false })),
            _ => {}
        }
        let q = self.chan.query.trim().to_lowercase();
        let list: Vec<crate::features::Channel> = self.channels.iter().filter(|c| q.is_empty() || c.name.to_lowercase().contains(&q)).cloned().collect();
        let mut open = None;
        let mut unfollow = None;
        let mut mute: Option<(String, bool)> = None;
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if self.channels.is_empty() {
                ui.add_space(24.0);
                ui.vertical_centered(|ui| {
                    label(ui, if self.channels_loaded { tr("You don't follow any channels") } else { tr("Loading…") }, 14.0, MUTED());
                });
            }
            for c in &list {
                let stored = self.core.store.get_chat(&c.jid).ok().flatten();
                let mut row = stored.unwrap_or_default();
                row.jid = c.jid.clone();
                row.name = if c.verified { format!("{} ✔", c.name) } else { c.name.clone() };
                row.is_group = false;
                row.last_status = 0;
                row.muted_until = if c.muted { -1 } else { 0 };
                if row.last_preview.is_empty() {
                    row.last_preview = format!("{} {}", compact(c.followers), tr("followers"));
                } else if row.last_preview.contains(['*', '_', '~', '`']) {
                    row.last_preview = self.preview_text(&row.last_preview);
                }
                let photo = self.media.avatar(ui.ctx(), &self.core, &c.jid);
                let resp = chat_row(ui, &row, &(row.name.clone(), None), self.selected.as_deref() == Some(&c.jid), None, None, 70.0, photo.as_ref(), None, (false, None), true);
                if resp.clicked() {
                    open = Some(c.jid.clone());
                }
                row_menu(ui, &resp, chat_row_arrow(resp.rect), |ui| {
                    ui.set_min_width(200.0);
                    if btn(ui, if c.muted { tr("Unmute notifications") } else { tr("Mute notifications") }).clicked() {
                        mute = Some((c.jid.clone(), !c.muted));
                    }
                    if let Some(link) = c.link() {
                        if btn(ui, tr("Copy link")).clicked() {
                            ui.ctx().copy_text(link);
                        }
                    }
                    ui.separator();
                    if danger_btn(ui, tr("Unfollow")).clicked() {
                        unfollow = Some(c.jid.clone());
                    }
                });
            }
            ui.add_space(14.0);
            Frame::new().inner_margin(Margin::symmetric(16, 4)).show(ui, |ui| {
                ui.with_layout(col_layout(), |ui| {
                    section_label(ui, tr("Find channels to follow"));
                    ui.add_space(4.0);
                    para(ui, tr("Paste a channel's link (whatsapp.com/channel/…) to see it and follow it."), 13.0, MUTED());
                    ui.add_space(8.0);
                    if btn(ui, &format!("🔍  {}", tr("Find channels"))).clicked() {
                        self.dialog = Some(Dialog::More(super::moreui::MoreDialog::FindChannel { link: String::new(), found: None, busy: false }));
                    }
                    if btn(ui, &format!("+  {}", tr("Create channel"))).clicked() {
                        self.dialog = Some(Dialog::More(super::moreui::MoreDialog::NewChannel { name: String::new(), description: String::new() }));
                    }
                });
            });
            ui.add_space(20.0);
        });
        if let Some(j) = open {
            self.open_channel(&j);
        }
        if let Some((j, on)) = mute {
            self.set_channel_muted(&j, on);
        }
        if let Some(j) = unfollow {
            self.confirm_unfollow(&j);
        }
    }

    pub(super) fn set_channel_muted(&mut self, jid: &str, on: bool) {
        if let Some(c) = self.channels.iter_mut().find(|c| c.jid == jid) {
            c.muted = on;
        }
        let _ = self.core.store.set_muted(jid, if on { -1 } else { 0 });
        self.chan.badges_at = None;
        let (core, j) = (self.core.clone(), jid.to_string());
        self.task(async move { core.wa.mute_channel(&j, on).await }, move |app, _| {
            app.notify(if on { tr("Notifications muted") } else { tr("Notifications unmuted") });
        });
    }

    fn confirm_unfollow(&mut self, jid: &str) {
        let (core, j) = (self.core.clone(), jid.to_string());
        let j2 = j.clone();
        self.task(async move { core.wa.leave_channel(&j).await }, move |app, _| app.channel_gone(&j2, tr("Unfollowed")));
    }

    /// A channel left the list: unfollowed or deleted.
    pub(super) fn channel_gone(&mut self, jid: &str, note: &str) {
        self.channels.retain(|c| c.jid != jid);
        if self.selected.as_deref() == Some(jid) {
            self.close_chat();
        }
        if self.chan.last_channel.as_deref() == Some(jid) {
            self.chan.last_channel = None;
        }
        self.notify(note);
    }

    // ------------------------------------------------------------ inside the conversation

    /// "1.2M followers" under the channel's name.
    pub(super) fn channel_subtitle(&self, jid: &str) -> String {
        match self.channel(jid) {
            Some(c) if c.followers > 0 => format!("{} {}", compact(c.followers), tr("followers")),
            Some(_) => tr("Channel").to_string(),
            None => tr("Channel").to_string(),
        }
    }

    /// The channel's ⋮ menu.
    pub(super) fn channel_menu(&mut self, ui: &mut egui::Ui, jid: &str) {
        ui.set_min_width(220.0);
        let c = self.channel(jid);
        if btn(ui, tr("Channel info")).clicked() {
            self.right = Right::Info;
        }
        if let Some(c) = &c {
            if btn(ui, if c.muted { tr("Unmute notifications") } else { tr("Mute notifications") }).clicked() {
                self.set_channel_muted(jid, !c.muted);
            }
            if let Some(link) = c.link() {
                if btn(ui, tr("Copy link")).clicked() {
                    ui.ctx().copy_text(link);
                    self.notify(tr("Link copied"));
                }
            }
        }
        if btn(ui, tr("Close channel")).clicked() {
            self.close_chat();
        }
        if c.is_some() {
            ui.separator();
            if danger_btn(ui, tr("Unfollow")).clicked() {
                self.confirm_unfollow(jid);
            }
        }
    }

    /// Instead of the message box: Follow (not followed yet), a posting box for
    /// admins, or nothing (followers only read and react).
    pub(super) fn channel_footer(&mut self, ui: &mut egui::Ui, jid: &str) {
        match self.channel(jid) {
            None => {
                ui.vertical_centered(|ui| {
                    if primary_button(ui, tr("Follow")).clicked() {
                        let (core, j) = (self.core.clone(), jid.to_string());
                        self.task(async move { core.wa.follow_channel(&j).await }, |app, _| {
                            app.chan.list_at = None;
                            app.notify(tr("Following"));
                        });
                    }
                });
            }
            Some(c) if c.is_admin() => {
                hrow(ui, |ui| {
                    let w = (ui.available_width() - 96.0).max(100.0);
                    // admins can post a poll too (photos need an upload the library doesn't offer)
                    if icon_button(ui, Icon::Poll, tr("Poll")).clicked() {
                        self.dialog = Some(super::extra::Dialog::Poll { question: String::new(), options: vec![String::new(), String::new()], multi: false, to: Some(jid.to_string()) });
                    }
                    let edit = super::extra::text_area(ui, &mut self.chan.post, tr("Write an update"), 1, w);
                    let enter = edit.has_focus() && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift);
                    if (icon_button(ui, Icon::Send, tr("Send")).clicked() || enter) && !self.chan.post.trim().is_empty() {
                        let text = std::mem::take(&mut self.chan.post).trim().to_string();
                        let (core, j) = (self.core.clone(), jid.to_string());
                        self.task(async move { core.wa.send_text(&core, &j, &text).await }, |app, _| app.msgs_dirty = true);
                    }
                });
            }
            Some(c) => {
                ui.vertical_centered(|ui| {
                    let t = if c.muted { tr("You're following this channel · notifications are muted") } else { tr("You're following this channel") };
                    label(ui, t, 13.0, MUTED());
                });
            }
        }
    }

    /// Reaction counts under an update: the top three emoji and the total,
    /// like WhatsApp. Click for every emoji's count and to react.
    pub(super) fn channel_reactions(&mut self, ui: &mut egui::Ui, m: &Message, mine_right: bool) -> Option<MsgAction> {
        let pm = self.chan.meta.get(&format!("{}|{}", m.chat_jid, m.id))?.clone();
        let mut act = None;
        ui.with_layout(Layout::top_down(if mine_right { Align::Max } else { Align::Min }), |ui| {
            hrow(ui, |ui| {
                if !pm.reactions.is_empty() {
                    let top: String = pm.reactions.iter().take(3).map(|(e, _)| e.as_str()).collect::<Vec<_>>().join("");
                    let resp = Frame::new()
                        .fill(SURFACE())
                        .stroke(Stroke::new(1.0, LINE()))
                        .corner_radius(12)
                        .inner_margin(Margin::symmetric(8, 2))
                        .show(ui, |ui| {
                            ui.label(RichText::new(format!("{top}  {}", compact(pm.total()))).size(13.0).color(TEXT()));
                        })
                        .response
                        .interact(Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    menu_of(&resp).show(|ui| {
                        ui.set_min_width(180.0);
                        label(ui, &format!("{}  ·  {}", tr("Reactions"), compact(pm.total())), 13.5, MUTED());
                        ui.separator();
                        for (e, n) in &pm.reactions {
                            if let Some(q) = QUICK_REACTIONS.iter().find(|q| **q == e.as_str()) {
                                if btn(ui, &format!("{e}   {}", compact(*n))).clicked() {
                                    act = Some(MsgAction::React(*q));
                                }
                            } else {
                                label(ui, &format!("{e}   {}", compact(*n)), 14.0, TEXT());
                            }
                        }
                    });
                }
                if let Some(v) = pm.views.filter(|v| *v > 0) {
                    ui.add_space(6.0);
                    label(ui, &format!("👁 {}", compact(v)), 12.0, MUTED()).tip(tr("Views"));
                }
            });
        });
        act
    }

    /// React to a channel update (reactions there go by the server's id).
    pub(super) fn react_channel_post(&mut self, m: &Message, emoji: &'static str) {
        let Some(pm) = self.chan.meta.get(&format!("{}|{}", m.chat_jid, m.id)).cloned() else {
            self.notify(tr("Couldn't react to this update yet. Try again in a moment."));
            return;
        };
        // Show it right away; the next refresh brings the real counts.
        if let Some(x) = self.chan.meta.get_mut(&format!("{}|{}", m.chat_jid, m.id)) {
            match x.reactions.iter_mut().find(|(e, _)| e == emoji) {
                Some(r) => r.1 += 1,
                None => x.reactions.push((emoji.to_string(), 1)),
            }
            x.reactions.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        }
        let (core, j) = (self.core.clone(), m.chat_jid.clone());
        self.task(async move { core.wa.react_channel(&j, pm.server_id, emoji).await }, |_, _| {});
    }

    /// Channel info on the right: picture, name, followers, description, link, mute, unfollow.
    pub(super) fn channel_info_panel(&mut self, ui: &mut egui::Ui, jid: &str, name: &str) {
        let c = self.channel(jid).unwrap_or_default();
        super::extra::beside(ui, "info", 380.0).show(ui, |ui| {
            let ui = &mut super::extra::fixed_child(ui);
            Frame::new().inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
                hrow(ui, |ui| {
                    if icon_button(ui, Icon::Close, tr("Close")).clicked() {
                        self.right = Right::None;
                    }
                    label(ui, tr("Channel info"), 16.0, TEXT());
                });
            });
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(10.0);
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(140.0), Sense::click());
                    self.avatar_at(ui, r.center(), 70.0, name, jid);
                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    if c.is_admin() {
                        menu_of(&resp.tip(tr("Change channel photo"))).show(|ui| self.photo_menu(ui, cameraui::For::Of(jid.to_string()), Some(jid)));
                    } else if resp.clicked() {
                        self.view_avatar(jid);
                    }
                    ui.add_space(10.0);
                    title(ui, &if c.verified { format!("{name} ✔") } else { name.to_string() }, 20.0, 3);
                    label(ui, &format!("{} · {} {}", tr("Channel"), compact(c.followers), tr("followers")), 13.5, MUTED());
                    ui.add_space(12.0);
                    hrow(ui, |ui| {
                        ui.add_space(((ui.available_width() - 3.0 * 96.0) / 2.0).max(0.0));
                        if info_action(ui, Icon::Mute, if c.muted { tr("Unmute") } else { tr("Mute") }).clicked() {
                            self.set_channel_muted(jid, !c.muted);
                        }
                        if info_action(ui, Icon::Forward, tr("Share")).clicked() {
                            if let Some(link) = c.link() {
                                ui.ctx().copy_text(link);
                                self.notify(tr("Link copied"));
                            }
                        }
                        if info_action(ui, Icon::Search, tr("Search")).clicked() {
                            self.right = Right::Search;
                        }
                    });
                    ui.add_space(12.0);
                });
                ui.separator();
                Frame::new().inner_margin(Margin::symmetric(20, 10)).show(ui, |ui| {
                    ui.with_layout(col_layout(), |ui| {
                        if !c.description.is_empty() {
                            para(ui, &c.description, 14.0, TEXT());
                            ui.add_space(8.0);
                        }
                        if c.created > 0 {
                            label(ui, &format!("{} {}", tr("Created"), full_time(c.created)), 12.5, MUTED());
                            ui.add_space(8.0);
                        }
                        if let Some(link) = c.link() {
                            if list_link(ui, &link).tip(tr("Click to copy")).clicked() {
                                ui.ctx().copy_text(link);
                                self.notify(tr("Link copied"));
                            }
                            ui.add_space(8.0);
                        }
                        ui.add_space(6.0);
                        if c.is_admin() {
                            self.channel_admin_block(ui, &c);
                        }
                        para(ui, tr("This channel has added privacy for your profile and phone number."), 12.5, MUTED());
                        ui.add_space(16.0);
                        if !c.jid.is_empty() && danger_btn(ui, tr("Unfollow channel")).clicked() {
                            self.confirm_unfollow(jid);
                            self.right = Right::None;
                        }
                    });
                });
            });
        });
    }
}

/// A round icon with a caption under it (Mute, Share, Search in info panels).
pub(super) fn info_action(ui: &mut egui::Ui, icon: Icon, text: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(96.0, 70.0), Sense::click());
    let p = ui.painter();
    let fill = if resp.hovered() { HOVER() } else { Color32::TRANSPARENT };
    p.rect_filled(r.shrink(2.0), 10, fill);
    p.rect_stroke(r.shrink(2.0), 10, Stroke::new(1.0, LINE()), egui::StrokeKind::Inside);
    paint_icon(p, icon, Rect::from_center_size(Pos2::new(r.center().x, r.top() + 24.0), Vec2::splat(20.0)), ACCENT());
    bidi_text(p, Pos2::new(r.center().x, r.bottom() - 18.0), Align2::CENTER_CENTER, text, FontId::proportional(13.0), TEXT());
    resp
}
