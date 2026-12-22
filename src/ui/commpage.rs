//! The Communities tab, laid out like WhatsApp's: each community on the side
//! with its Announcements group and the groups you're in; the community's home
//! (all its groups, add groups) or an open group chat on the right.

use super::*;

#[derive(Default)]
pub(super) struct CommState {
    /// The community whose home is shown.
    sel: Option<String>,
    /// A group chat opened from this tab is shown here, not on the Chats tab.
    pub chat_inside: bool,
    /// Members of the shown community, once asked for: (community, [(jid, name)]).
    members: Option<(String, Vec<(String, String)>)>,
    /// Groups we've asked to join and are waiting on.
    joining: std::collections::HashSet<String>,
}

/// Groups shown under each community before "View all".
const SHOWN: usize = 3;

impl KestrelApp {
    /// Show a community's home (for the shot hook).
    pub(super) fn comm_select(&mut self, jid: &str) {
        self.comm.sel = (!jid.is_empty()).then(|| jid.to_string());
        self.comm.chat_inside = false;
    }

    pub(super) fn communities_page(&mut self, ui: &mut egui::Ui) {
        if !self.communities_loaded {
            self.communities_loaded = true;
            let core = self.core.clone();
            self.task(async move { Ok(core.wa.communities().await.unwrap_or_default()) }, |app, list: Vec<crate::features::Community>| app.communities = list);
        }
        side_panel("communities_list")
            .resizable(true)
            .default_size(360.0)
            .size_range(280.0..=520.0)
            .frame(Frame::new().fill(SURFACE()))
            .show(ui, |ui| self.community_list(ui));
        if self.comm.chat_inside && self.selected.is_some() {
            self.conversation(ui);
            return;
        }
        egui::CentralPanel::no_frame().frame(Frame::new().fill(BG())).show(ui, |ui| {
            let c = self.comm.sel.as_ref().and_then(|j| self.communities.iter().find(|c| &c.jid == j)).cloned();
            match c {
                Some(c) => self.community_home(ui, &c),
                None => {
                    ui.vertical_centered(|ui| {
                        ui.add_space((ui.available_height() / 2.0 - 110.0).max(20.0));
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
                        paint_icon(ui.painter(), Icon::Community, r, MUTED());
                        ui.add_space(14.0);
                        label(ui, tr("Stay connected with a community"), 22.0, TEXT());
                        ui.add_space(6.0);
                        para(ui, tr("Communities bring members together in topic-based groups, and make it easy to get admin announcements."), 14.0, MUTED());
                        ui.add_space(16.0);
                        if primary_button(ui, tr("Start your community")).clicked() {
                            self.dialog = Some(Dialog::More(super::moreui::MoreDialog::NewCommunity { name: String::new(), description: String::new() }));
                        }
                    });
                }
            }
        });
    }

    /// After "Exit community" (`exit`) or "Deactivate community" was confirmed.
    pub(super) fn community_gone(&mut self, jid: String, exit: bool) {
        let core = self.core.clone();
        let j2 = jid.clone();
        self.task(
            async move { Ok(if exit { core.wa.exit_community(&jid).await.map(|_| ()) } else { core.wa.deactivate_community(&jid).await }.map_err(|e| e.to_string())) },
            move |app, r: Result<(), String>| match r {
                Ok(()) => {
                    app.notify(tr(if exit { "You exited the community" } else { "Community deactivated" }));
                    app.communities.retain(|c| c.jid != j2);
                    app.groups.remove(&j2);
                    app.comm_select("");
                    app.chats_dirty = true;
                }
                Err(e) => app.toast = Some((e, DANGER, Instant::now())),
            },
        );
    }

    /// Open a community's group chat on the right, staying on this tab.
    fn open_in_community(&mut self, jid: &str) {
        self.open_chat(jid.to_string());
        self.view = View::Communities;
        self.comm.chat_inside = true;
    }

    fn community_list(&mut self, ui: &mut egui::Ui) {
        Frame::new().inner_margin(Margin { left: 16, right: 16, top: 18, bottom: 8 }).show(ui, |ui| {
            hrow(ui, |ui| label(ui, tr("Communities"), 22.0, TEXT()));
        });
        let list = self.communities.clone();
        let mut open: Option<String> = None;
        let mut home: Option<String> = None;
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            // "New community", like WhatsApp's first row
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 64.0), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 1.0)), 10, HOVER());
            }
            let mx = |x: f32| if he() { rect.left() + rect.right() - x } else { x };
            let sq = Rect::from_center_size(Pos2::new(mx(rect.left() + 42.0), rect.center().y), Vec2::splat(46.0));
            ui.painter().rect_filled(sq, 12, RAISED());
            paint_icon(ui.painter(), Icon::Plus, sq.shrink(13.0), ACCENT());
            let g = line_galley(ui.painter(), tr("New community"), FontId::proportional(15.5), TEXT());
            let x = if he() { mx(rect.left() + 78.0) - g.size().x } else { rect.left() + 78.0 };
            ui.painter().galley(Pos2::new(x, rect.center().y - g.size().y / 2.0), g, TEXT());
            if resp.clicked() {
                self.dialog = Some(Dialog::More(super::moreui::MoreDialog::NewCommunity { name: String::new(), description: String::new() }));
            }
            if list.is_empty() {
                ui.add_space(16.0);
                ui.vertical_centered(|ui| label(ui, if self.communities_loaded { tr("You aren't in any communities") } else { tr("Loading…") }, 14.0, MUTED()));
            }
            for c in &list {
                ui.add_space(4.0);
                ui.painter().hline(ui.max_rect().x_range().shrink(16.0), ui.cursor().top(), Stroke::new(1.0, LINE()));
                ui.add_space(6.0);
                // the community itself
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 62.0), Sense::click());
                let on = self.comm.sel.as_deref() == Some(c.jid.as_str()) && !self.comm.chat_inside;
                if on {
                    ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 1.0)), 10, RAISED());
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 1.0)), 10, HOVER());
                }
                let mx = |x: f32| if he() { rect.left() + rect.right() - x } else { x };
                let sq = Rect::from_center_size(Pos2::new(mx(rect.left() + 42.0), rect.center().y), Vec2::splat(46.0));
                self.square_avatar(ui, sq, &c.name, &c.jid);
                let g = truncated(ui.painter(), &c.name, FontId::proportional(16.0), TEXT(), rect.width() - 110.0);
                let x = if he() { mx(rect.left() + 78.0) - g.size().x } else { rect.left() + 78.0 };
                ui.painter().galley(Pos2::new(x, rect.center().y - g.size().y / 2.0), g, TEXT());
                if resp.clicked() {
                    home = Some(c.jid.clone());
                }
                // Announcements, then the groups you're in
                if !c.announcements.is_empty() && self.community_row(ui, &c.announcements, tr("Announcements"), true) {
                    open = Some(c.announcements.clone());
                }
                let mine: Vec<&(String, String)> = c.groups.iter().enumerate().filter(|(i, _)| c.is_joined(*i)).map(|(_, g)| g).collect();
                for (gj, gn) in mine.iter().take(SHOWN) {
                    if self.community_row(ui, gj, gn, false) {
                        open = Some(gj.clone());
                    }
                }
                if c.groups.len() > SHOWN.min(mine.len()) {
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 1.0)), 10, HOVER());
                    }
                    let mx = |x: f32| if he() { rect.left() + rect.right() - x } else { x };
                    let g = line_galley(ui.painter(), &format!("{}  ›", tr("View all")), FontId::proportional(14.0), ACCENT());
                    let x = if he() { mx(rect.left() + 78.0) - g.size().x } else { rect.left() + 78.0 };
                    ui.painter().galley(Pos2::new(x, rect.center().y - g.size().y / 2.0), g, ACCENT());
                    if resp.clicked() {
                        home = Some(c.jid.clone());
                    }
                }
            }
            ui.add_space(16.0);
        });
        if let Some(j) = home {
            self.comm.sel = Some(j);
            self.comm.chat_inside = false;
        }
        if let Some(j) = open {
            self.open_in_community(&j);
        }
    }

    /// One group under a community: small avatar, name, last message and time.
    fn community_row(&mut self, ui: &mut egui::Ui, jid: &str, name: &str, announcements: bool) -> bool {
        let chat = self.chats.iter().find(|c| c.jid == jid).cloned();
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 56.0), Sense::click());
        let on = self.comm.chat_inside && self.selected.as_deref() == Some(jid);
        if on {
            ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 1.0)), 10, RAISED());
        } else if resp.hovered() {
            ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 1.0)), 10, HOVER());
        }
        let mx = |x: f32| if he() { rect.left() + rect.right() - x } else { x };
        let center = Pos2::new(mx(rect.left() + 42.0), rect.center().y);
        if announcements {
            let sq = Rect::from_center_size(center, Vec2::splat(36.0));
            ui.painter().rect_filled(sq, 9, ACCENT().gamma_multiply(0.2));
            paint_icon(ui.painter(), Icon::Channel, sq.shrink(9.0), ACCENT());
        } else {
            self.avatar_at(ui, center, 18.0, name, jid);
        }
        let w = rect.width() - 150.0;
        let t = truncated(ui.painter(), name, FontId::proportional(15.0), TEXT(), w);
        let x = if he() { mx(rect.left() + 78.0) - t.size().x } else { rect.left() + 78.0 };
        ui.painter().galley(Pos2::new(x, rect.center().y - 18.0), t, TEXT());
        if let Some(c) = &chat {
            let prev = truncated(ui.painter(), &self.preview_text(&c.last_preview), FontId::proportional(13.0), MUTED(), w);
            let x = if he() { mx(rect.left() + 78.0) - prev.size().x } else { rect.left() + 78.0 };
            ui.painter().galley(Pos2::new(x, rect.center().y + 2.0), prev, MUTED());
            if c.last_ts > 0 {
                let tg = line_galley(ui.painter(), &time_label(c.last_ts), FontId::proportional(11.5), if c.unread > 0 { ACCENT() } else { MUTED() });
                let tx = if he() { rect.left() + 16.0 } else { rect.right() - 16.0 - tg.size().x };
                ui.painter().galley(Pos2::new(tx, rect.center().y - 17.0), tg, MUTED());
            }
            if c.unread > 0 {
                let b = c.unread.min(999).to_string();
                let bw = (10.0 + 6.5 * b.len() as f32).max(20.0);
                let bx = if he() { rect.left() + 16.0 + bw / 2.0 } else { rect.right() - 16.0 - bw / 2.0 };
                let br = Rect::from_center_size(Pos2::new(bx, rect.center().y + 10.0), Vec2::new(bw, 20.0));
                ui.painter().rect_filled(br, 10, ACCENT());
                ui.painter().text(br.center(), Align2::CENTER_CENTER, b, FontId::proportional(11.0), ON_ACCENT());
            }
        }
        resp.clicked()
    }

    /// Communities have square pictures, groups round ones.
    fn square_avatar(&mut self, ui: &egui::Ui, r: Rect, name: &str, jid: &str) {
        let tex = self.media.avatar(ui.ctx(), &self.core, jid);
        let p = ui.painter();
        match tex {
            Some(t) => {
                p.add(egui::Shape::Rect(
                    egui::epaint::RectShape::filled(r, CornerRadius::same(12), Color32::WHITE).with_texture(t.id(), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))),
                ));
            }
            None => {
                p.rect_filled(r, 12, color_for(jid));
                let initial: String = name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_default();
                let g = line_galley(p, &initial, FontId::proportional(r.height() * 0.42), Color32::from_rgb(0x12, 0x14, 0x16));
                p.galley(r.center() - g.size() / 2.0, g, Color32::from_rgb(0x12, 0x14, 0x16));
            }
        }
    }

    /// The community's home: picture, name, counts, its groups, add groups.
    fn community_home(&mut self, ui: &mut egui::Ui, c: &crate::features::Community) {
        let mut open = None;
        let mut join: Option<String> = None;
        let mut load_members = false;
        // The parent group's info says whether you're an admin or the owner.
        self.load_group(&c.jid, false);
        let meta = self.groups.get(&c.jid).cloned();
        let admin = meta.as_ref().is_some_and(|g| g.i_am_admin);
        let owner = meta.as_ref().is_some_and(|g| g.participants.iter().any(|p| p.name == "You" && p.admin == 2));
        let mut setting: Option<(&'static str, bool)> = None;
        let mut invite = false;
        let mut sa = ScrollArea::vertical().auto_shrink([false, false]);
        if let Some(y) = dev_scroll_env("KESTREL_COMM_SCROLL") {
            sa = sa.vertical_scroll_offset(y);
        }
        sa.show(ui, |ui| {
            Frame::new().inner_margin(Margin::symmetric(40, 28)).show(ui, |ui| page(ui, 600.0, |ui| {
                ui.vertical_centered(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(110.0), Sense::hover());
                    self.square_avatar(ui, r, &c.name, &c.jid);
                    ui.add_space(12.0);
                    label(ui, &c.name, 22.0, TEXT());
                    let mut sub = format!("{} · {} {}", tr("Community"), c.groups.len() + usize::from(!c.announcements.is_empty()), tr("groups"));
                    if c.members > 0 {
                        sub.push_str(&format!(" · {} {}", c.members, tr("members")));
                    }
                    label(ui, &sub, 13.5, MUTED());
                    // Admins add groups and invite people, like WhatsApp's community home.
                    if admin {
                        ui.add_space(14.0);
                        hrow(ui, |ui| {
                            ui.add_space(((ui.available_width() - 200.0) / 2.0).max(0.0));
                            if super::chanui::info_action(ui, Icon::Plus, tr("Add groups")).clicked() {
                                self.dialog = Some(Dialog::More(super::moreui::MoreDialog::AddGroups { community: c.jid.clone(), name: c.name.clone(), query: String::new(), picked: Vec::new() }));
                            }
                            if super::chanui::info_action(ui, Icon::Link, tr("Invite")).clicked() {
                                invite = true;
                            }
                        });
                    }
                });
                ui.add_space(20.0);
                ui.with_layout(col_layout(), |ui| {
                    let (mine, others): (Vec<_>, Vec<_>) = c.groups.iter().cloned().zip(c.sizes.iter().copied().chain(std::iter::repeat(0))).enumerate().partition(|(i, _)| c.is_joined(*i));
                    let (mine, others): (Vec<_>, Vec<_>) = (mine.into_iter().map(|(_, g)| g).collect(), others.into_iter().map(|(_, g)| g).collect());
                    section_title(ui, tr("Groups you're in"));
                    card(ui, |ui| {
                        ui.with_layout(col_layout(), |ui| {
                            if !c.announcements.is_empty() && list_link(ui, &format!("📣  {}", tr("Announcements"))).clicked() {
                                open = Some(c.announcements.clone());
                            }
                            for ((j, n), size) in &mine {
                                let t = group_line(n, *size);
                                if list_link(ui, &t).clicked() {
                                    open = Some(j.clone());
                                }
                            }
                        });
                    });
                    if !others.is_empty() {
                        ui.add_space(16.0);
                        section_title(ui, tr("Other groups in this community"));
                        card(ui, |ui| {
                            ui.with_layout(col_layout(), |ui| {
                                for ((j, n), size) in &others {
                                    hrow(ui, |ui| {
                                        let t = group_line(n, *size);
                                        label(ui, &t, 14.0, TEXT());
                                        farrow(ui, |ui| {
                                            if self.comm.joining.contains(j) {
                                                label(ui, tr("Joining…"), 12.5, MUTED());
                                            } else if btn(ui, tr("Join")).clicked() {
                                                join = Some(j.clone());
                                            }
                                        });
                                    });
                                }
                                ui.add_space(4.0);
                                label(ui, tr("Some groups ask an admin to approve new members."), 12.5, MUTED());
                            });
                        });
                    }
                    // members of the whole community
                    ui.add_space(16.0);
                    let shown = self.comm.members.as_ref().filter(|(cj, _)| cj == &c.jid).map(|(_, m)| m.clone());
                    match shown {
                        None => {
                            if btn(ui, &format!("👥  {}", tr("See members"))).clicked() {
                                load_members = true;
                            }
                        }
                        Some(people) => {
                            section_title(ui, &format!("{} · {}", tr("Members"), people.len()));
                            card(ui, |ui| {
                                ui.with_layout(col_layout(), |ui| {
                                    for (j, name) in people.iter().take(300) {
                                        if list_link(ui, name).clicked() {
                                            open = Some(j.clone());
                                        }
                                    }
                                });
                            });
                        }
                    }
                    // Community settings (admins): the parent group's permissions.
                    if let Some(g) = meta.as_ref().filter(|_| admin) {
                        ui.add_space(16.0);
                        section_title(ui, tr("Community settings"));
                        card(ui, |ui| {
                            ui.with_layout(col_layout(), |ui| {
                                for (key, text, on) in [("locked", "Only admins can edit community info", g.locked), ("add", "Only admins can add members", !g.members_can_add)] {
                                    let mut v = on;
                                    if toggle_row(ui, tr(text), &mut v) {
                                        setting = Some((key, v));
                                    }
                                }
                            });
                        });
                    }
                    ui.add_space(16.0);
                    card(ui, |ui| {
                        ui.with_layout(col_layout(), |ui| {
                            if danger_btn(ui, tr("Exit community")).clicked() {
                                self.confirm = Some(Confirm::ExitCommunity(c.jid.clone(), c.name.clone()));
                            }
                            if owner && danger_btn(ui, tr("Deactivate community")).clicked() {
                                self.confirm = Some(Confirm::DeactivateCommunity(c.jid.clone(), c.name.clone()));
                            }
                        });
                    });
                });
            }));
        });
        if let Some((key, v)) = setting {
            let (core, j, j2) = (self.core.clone(), c.jid.clone(), c.jid.clone());
            self.task(async move { core.wa.group_setting(&j, key, v).await }, move |app, _| app.load_group(&j2, true));
        }
        if invite {
            let (core, j) = (self.core.clone(), c.jid.clone());
            self.task(async move { core.wa.group_invite_link(&j, false).await }, |app, link: String| {
                app.copy_later = Some(link);
                app.notify(tr("Invite link copied"));
            });
        }
        if let Some(j) = open {
            self.open_in_community(&j);
        }
        if let Some(g) = join {
            self.comm.joining.insert(g.clone());
            let (core, cj, g2) = (self.core.clone(), c.jid.clone(), g.clone());
            // always comes back, so "Joining…" never sticks
            self.task(async move { Ok(core.wa.join_community_group(&core, &cj, &g2).await.map_err(|e| e.to_string())) }, move |app, r: Result<bool, String>| {
                app.comm.joining.remove(&g);
                match r {
                    Ok(true) => {
                        app.notify(tr("Joined"));
                        app.chats_dirty = true;
                        for c in &mut app.communities {
                            if let Some(i) = c.groups.iter().position(|(j, _)| *j == g) {
                                c.joined.resize(c.groups.len(), false);
                                c.joined[i] = true;
                            }
                        }
                    }
                    Ok(false) => app.notify(tr("Request sent to the group's admins")),
                    Err(e) => app.toast = Some((e, DANGER, Instant::now())),
                }
            });
        }
        if load_members {
            let (core, cj, cj2) = (self.core.clone(), c.jid.clone(), c.jid.clone());
            self.task(async move { core.wa.community_members(&core, &cj).await }, move |app, people: Vec<(String, String)>| {
                app.comm.members = Some((cj2, people));
            });
        }
    }
}

/// "# Name · 12 members". In Hebrew it starts with a right-to-left mark, so the
/// line lays out right to left even when the group's name is in English.
fn group_line(name: &str, size: u32) -> String {
    if he() {
        // the second mark keeps the count with its Hebrew word, not with an English name
        if size > 0 { format!("\u{200F}#  {name}\u{200F}  ·  {size} {}", tr("members")) } else { format!("\u{200F}#  {name}") }
    } else if size > 0 {
        format!("#  {name}  ·  {size} {}", tr("members"))
    } else {
        format!("#  {name}")
    }
}
