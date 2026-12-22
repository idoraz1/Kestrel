//! The Calls tab, laid out like WhatsApp's: favorites and recent calls on the
//! side (grouped, with direction arrows and a call-back button), call details
//! on the right, a picker for new calls and a box to call any number.

use super::*;

#[derive(Default)]
pub(super) struct CallsState {
    /// The person whose calls are shown on the right.
    sel: Option<String>,
    query: String,
    /// Choosing someone to call.
    picking: bool,
    number: String,
    checking: bool,
    /// The clicked row (its first call id), so only that row is highlighted.
    sel_row: Option<String>,
    /// Favorite people, re-read from the store every few seconds.
    favs: Vec<Chat>,
    favs_at: Option<std::time::Instant>,
}

/// Calls in a row with the same person, direction and day show as one line with a count.
struct Group {
    jid: String,
    name: String,
    missed: bool,
    from_me: bool,
    video: bool,
    ts: i64,
    ids: Vec<String>,
}

fn duration(secs: i64) -> String {
    match secs {
        0 => String::new(),
        1..=59 => format!("{secs} {}", tr("sec")),
        60..=3599 => format!("{}:{:02}", secs / 60, secs % 60),
        _ => format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60),
    }
}

impl KestrelApp {
    /// Show one person's calls (for the shot hook).
    pub(super) fn calls_ui_select(&mut self, jid: &str) {
        self.calls_ui.sel = (!jid.is_empty()).then(|| jid.to_string());
        self.calls_ui.sel_row = None;
    }

    pub(super) fn calls_page(&mut self, ui: &mut egui::Ui) {
        side_panel("calls_list")
            .resizable(true)
            .default_size(360.0)
            .size_range(280.0..=520.0)
            .frame(Frame::new().fill(SURFACE()))
            .show(ui, |ui| {
                if self.calls_ui.picking {
                    self.new_call_picker(ui);
                } else {
                    self.calls_list(ui);
                }
            });
        egui::CentralPanel::no_frame().frame(Frame::new().fill(BG())).show(ui, |ui| match self.calls_ui.sel.clone() {
            Some(j) => self.call_info(ui, &j),
            None => self.calls_empty(ui),
        });
    }

    fn calls_list(&mut self, ui: &mut egui::Ui) {
        let mut clear = false;
        Frame::new().inner_margin(Margin { left: 16, right: 16, top: 18, bottom: 8 }).show(ui, |ui| {
            hrow(ui, |ui| {
                label(ui, tr("Calls"), 22.0, TEXT());
                farrow(ui, |ui| {
                    let r = icon_button(ui, Icon::Dots, tr("Menu"));
                    menu_of(&r).show(|ui| {
                        ui.set_min_width(200.0);
                        if danger_btn(ui, tr("Clear call log")).clicked() {
                            clear = true;
                        }
                    });
                    if icon_button(ui, Icon::Plus, tr("New call")).clicked() {
                        self.calls_ui.picking = true;
                        self.calls_ui.query.clear();
                    }
                    if icon_button(ui, Icon::Link, tr("New call link")).clicked() {
                        self.new_call_link();
                    }
                });
            });
            ui.add_space(12.0);
            super::extra::search_field(ui, &mut self.calls_ui.query, tr("Search name or number"));
        });
        if clear {
            self.confirm = Some(super::Confirm::ClearCalls);
        }
        let q = self.calls_ui.query.trim().to_lowercase();
        let calls = self.core.store.calls(500).unwrap_or_default();
        // group calls in a row with the same person, direction and day
        let mut groups: Vec<Group> = Vec::new();
        for c in calls {
            let name = if c.name.is_empty() { self.core.display_name(&c.jid) } else { c.name.clone() };
            if !q.is_empty() && !name.to_lowercase().contains(&q) && !c.jid.contains(&q) {
                continue;
            }
            let day = |ts: i64| Local.timestamp_opt(ts, 0).single().map(|d| d.date_naive());
            let same = groups.last().is_some_and(|g| g.jid == c.jid && g.missed == c.missed && g.from_me == c.from_me && g.video == c.video && day(g.ts) == day(c.ts));
            match groups.last_mut() {
                Some(g) if same => g.ids.push(c.id.clone()),
                _ => groups.push(Group { jid: c.jid.clone(), name, missed: c.missed, from_me: c.from_me, video: c.video, ts: c.ts, ids: vec![c.id.clone()] }),
            }
        }
        if self.calls_ui.favs_at.is_none_or(|t| t.elapsed().as_secs() >= 5) {
            self.calls_ui.favs_at = Some(std::time::Instant::now());
            // favorites from every chat, not the chat list as it's filtered now; people only
            self.calls_ui.favs = self.core.store.favorite_chats(5000).unwrap_or_default().into_iter().filter(|c| c.jid.ends_with("@s.whatsapp.net") || c.jid.ends_with("@lid")).collect();
        }
        let favorites = self.calls_ui.favs.clone();
        // who, with video?
        let mut call: Option<(String, bool)> = None;
        let mut message: Option<String> = None;
        let mut remove: Option<Vec<String>> = None;
        let mut unfavorite: Option<String> = None;
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if q.is_empty() {
                Frame::new().inner_margin(Margin::symmetric(16, 4)).show(ui, |ui| ui.with_layout(col_layout(), |ui| section_label(ui, tr("Favorites"))));
                if favorites.is_empty() {
                    Frame::new().inner_margin(Margin::symmetric(16, 2)).show(ui, |ui| {
                        ui.with_layout(col_layout(), |ui| label(ui, tr("Add favorites from a chat's menu to call them quickly."), 12.5, MUTED()));
                    });
                }
                for f in &favorites {
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 56.0), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 1.0)), 10, HOVER());
                    }
                    let mx = |x: f32| if he() { rect.left() + rect.right() - x } else { x };
                    self.avatar_at(ui, Pos2::new(mx(rect.left() + 40.0), rect.center().y), 19.0, &f.name, &f.jid);
                    let g = truncated(ui.painter(), &super::people::chat_who(&self.core, &f.jid, &f.name).0, FontId::proportional(15.0), TEXT(), rect.width() - 165.0);
                    let x = if he() { mx(rect.left() + 70.0) - g.size().x } else { rect.left() + 70.0 };
                    ui.painter().galley(Pos2::new(x, rect.center().y - g.size().y / 2.0), g, TEXT());
                    if call_back_button(ui, rect, &f.jid, false) {
                        call = Some((f.jid.clone(), false));
                    } else if resp.clicked() {
                        self.calls_ui.sel = Some(f.jid.clone());
                        self.calls_ui.sel_row = None;
                    }
                    row_menu(ui, &resp, Pos2::new(mx(rect.right() - 72.0), rect.center().y), |ui| {
                        ui.set_min_width(200.0);
                        if btn(ui, tr("Message")).clicked() {
                            message = Some(f.jid.clone());
                        }
                        if btn(ui, tr("Voice call")).clicked() {
                            call = Some((f.jid.clone(), false));
                        }
                        if btn(ui, tr("Video call")).clicked() {
                            call = Some((f.jid.clone(), true));
                        }
                        ui.separator();
                        if btn(ui, tr("Remove from favorites")).clicked() {
                            unfavorite = Some(f.jid.clone());
                        }
                    });
                }
                ui.add_space(8.0);
                Frame::new().inner_margin(Margin::symmetric(16, 4)).show(ui, |ui| ui.with_layout(col_layout(), |ui| section_label(ui, tr("Recent"))));
            }
            if groups.is_empty() {
                ui.add_space(20.0);
                ui.vertical_centered(|ui| label(ui, tr("No calls yet"), 14.0, MUTED()));
            }
            let mut marked = false;
            for g in &groups {
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 64.0), Sense::click());
                // the clicked row, or (opened some other way) that person's latest row
                let on = self.calls_ui.sel.as_deref() == Some(g.jid.as_str())
                    && match &self.calls_ui.sel_row {
                        Some(r) => g.ids.first() == Some(r),
                        None => !marked,
                    };
                marked |= on;
                if on {
                    ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 1.0)), 10, RAISED());
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 1.0)), 10, HOVER());
                }
                let mx = |x: f32| if he() { rect.left() + rect.right() - x } else { x };
                self.avatar_at(ui, Pos2::new(mx(rect.left() + 42.0), rect.center().y), 22.0, &g.name, &g.jid);
                let color = if g.missed { DANGER } else { TEXT() };
                let (mut title, number) = super::people::chat_who(&self.core, &g.jid, &g.name);
                if g.ids.len() > 1 {
                    title = format!("{title} ({})", g.ids.len());
                }
                let (t, number) = who_galleys(ui.painter(), &(title, number), 15.0, color, rect.width() - 140.0);
                let at = |x: f32, w: f32| if he() { mx(rect.left() + 76.0 + x) - w } else { rect.left() + 76.0 + x };
                if let Some(n) = number {
                    ui.painter().galley(Pos2::new(at(t.size().x + 8.0, n.size().x), rect.center().y - 19.0 + (t.size().y - n.size().y) / 2.0 + 1.0), n, MUTED());
                }
                ui.painter().galley(Pos2::new(at(0.0, t.size().x), rect.center().y - 19.0), t, color);
                let (arrow, what, acolor) = match (g.missed, g.from_me) {
                    (true, _) => (Icon::ArrowIn, tr("Missed"), DANGER),
                    (false, true) => (Icon::ArrowOut, tr("Outgoing"), ACCENT()),
                    (false, false) => (Icon::ArrowIn, tr("Incoming"), ACCENT()),
                };
                let sub = line_galley(ui.painter(), &format!("{what} · {}", time_label(g.ts)), FontId::proportional(12.5), MUTED());
                let y = rect.center().y + 3.0;
                let side = mx(rect.left() + 76.0);
                let ar = Rect::from_center_size(Pos2::new(mx(rect.left() + 83.0), y + sub.size().y / 2.0), Vec2::splat(15.0));
                paint_icon(ui.painter(), arrow, ar, acolor);
                let sx = if he() { side - 18.0 - sub.size().x } else { side + 18.0 };
                ui.painter().galley(Pos2::new(sx, y), sub, MUTED());
                if call_back_button(ui, rect, &g.jid, g.video) {
                    call = Some((g.jid.clone(), g.video));
                } else if resp.clicked() {
                    self.calls_ui.sel = Some(g.jid.clone());
                    self.calls_ui.sel_row = g.ids.first().cloned();
                }
                row_menu(ui, &resp, Pos2::new(mx(rect.right() - 72.0), rect.center().y), |ui| {
                    ui.set_min_width(200.0);
                    if btn(ui, tr("Message")).clicked() {
                        message = Some(g.jid.clone());
                    }
                    if btn(ui, tr("Voice call")).clicked() {
                        call = Some((g.jid.clone(), false));
                    }
                    if btn(ui, tr("Video call")).clicked() {
                        call = Some((g.jid.clone(), true));
                    }
                    ui.separator();
                    if danger_btn(ui, tr("Remove from call log")).clicked() {
                        remove = Some(g.ids.clone());
                    }
                });
            }
            ui.add_space(16.0);
        });
        if let Some((j, v)) = call {
            self.start_call(&j, v);
        }
        if let Some(j) = message {
            self.open_chat(j);
        }
        if let Some(j) = unfavorite {
            self.set_favorite(&j, false);
            self.calls_ui.favs_at = None;
        }
        if let Some(ids) = remove {
            let _ = self.core.store.delete_calls(&ids);
        }
    }

    /// "New call": search contacts and call one.
    fn new_call_picker(&mut self, ui: &mut egui::Ui) {
        Frame::new().inner_margin(Margin { left: 16, right: 16, top: 18, bottom: 8 }).show(ui, |ui| {
            hrow(ui, |ui| {
                if icon_button(ui, Icon::Back, tr("Back")).clicked() {
                    self.calls_ui.picking = false;
                }
                label(ui, tr("New call"), 20.0, TEXT());
            });
            ui.add_space(12.0);
            let r = super::extra::search_field(ui, &mut self.calls_ui.query, tr("Search name or number"));
            if ui.memory(|m| m.focused().is_none()) {
                r.request_focus();
            }
        });
        let q = self.calls_ui.query.trim().to_string();
        let mut people: Vec<(String, String)> = Vec::new();
        if q.is_empty() {
            for c in self.chats.iter().filter(|c| c.jid.ends_with("@s.whatsapp.net")).take(40) {
                people.push((c.jid.clone(), c.name.clone()));
            }
        } else {
            for c in self.core.store.find_contacts(&q, 60).unwrap_or_default() {
                if c.jid.ends_with("@s.whatsapp.net") {
                    people.push((c.jid.clone(), c.name.clone()));
                }
            }
        }
        let mut call = None;
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            Frame::new().inner_margin(Margin::symmetric(16, 0)).show(ui, |ui| ui.with_layout(col_layout(), |ui| {
                if list_link(ui, tr("New call link")).clicked() {
                    self.new_call_link();
                }
                if list_link(ui, tr("New group call")).clicked() {
                    self.dialog = Some(Dialog::More(super::moreui::MoreDialog::GroupCall { group: None, video: false, picked: None, query: String::new() }));
                }
            }));
            Frame::new().inner_margin(Margin::symmetric(16, 4)).show(ui, |ui| ui.with_layout(col_layout(), |ui| section_label(ui, tr("Contacts on WhatsApp"))));
            for (jid, name) in &people {
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 56.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(rect.shrink2(Vec2::new(8.0, 1.0)), 10, HOVER());
                }
                let mx = |x: f32| if he() { rect.left() + rect.right() - x } else { x };
                self.avatar_at(ui, Pos2::new(mx(rect.left() + 40.0), rect.center().y), 19.0, name, jid);
                let g = truncated(ui.painter(), name, FontId::proportional(15.0), TEXT(), rect.width() - 130.0);
                let x = if he() { mx(rect.left() + 70.0) - g.size().x } else { rect.left() + 70.0 };
                ui.painter().galley(Pos2::new(x, rect.center().y - g.size().y / 2.0), g, TEXT());
                if call_back_button(ui, rect, jid, true) {
                    call = Some((jid.clone(), true));
                } else if resp.clicked() {
                    call = Some((jid.clone(), false));
                }
            }
            if people.is_empty() {
                ui.add_space(16.0);
                ui.vertical_centered(|ui| label(ui, tr("No contacts found"), 14.0, MUTED()));
            }
        });
        if let Some((j, v)) = call {
            self.calls_ui.picking = false;
            self.start_call(&j, v);
        }
    }

    fn new_call_link(&mut self) {
        self.dialog = Some(Dialog::More(super::moreui::MoreDialog::CallLink { video: true, url: None, busy: false }));
    }

    /// Nothing picked: start a call.
    fn calls_empty(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() / 2.0 - 150.0).max(20.0));
            let (r, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
            paint_icon(ui.painter(), Icon::Phone, r, MUTED());
            ui.add_space(14.0);
            label(ui, tr("Make calls from your computer"), 22.0, TEXT());
            ui.add_space(6.0);
            para(ui, tr("Voice and video calls use your PC's microphone, speakers and camera. They're end-to-end encrypted, like on your phone."), 14.0, MUTED());
            ui.add_space(18.0);
            if primary_button(ui, tr("New call")).clicked() {
                self.calls_ui.picking = true;
                self.calls_ui.query.clear();
            }
            ui.add_space(18.0);
            label(ui, tr("Call a number"), 14.0, TEXT());
            ui.add_space(6.0);
            let r = ui.add(TextEdit::singleline(&mut self.calls_ui.number).hint_text("+972 50 123 4567").desired_width(240.0).margin(Margin::symmetric(12, 8)));
            let go = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.add_space(6.0);
            let digits: String = self.calls_ui.number.chars().filter(|c| c.is_ascii_digit()).collect();
            if (go || btn(ui, tr("Call")).clicked()) && digits.len() >= 7 && !self.calls_ui.checking {
                self.calls_ui.checking = true;
                let core = self.core.clone();
                // always comes back, so the button never stays stuck on "Checking…"
                self.task(async move { Ok(core.wa.check_number(&digits).await.map_err(|e| e.to_string())) }, |app, found: Result<Option<String>, String>| {
                    app.calls_ui.checking = false;
                    match found {
                        Ok(Some(j)) => app.start_call(&j, false),
                        Ok(None) => app.toast = Some((tr("This number isn't on WhatsApp").to_string(), DANGER, Instant::now())),
                        Err(e) => app.toast = Some((e, DANGER, Instant::now())),
                    }
                });
            }
            if self.calls_ui.checking {
                label(ui, tr("Checking…"), 12.5, MUTED());
            }
        });
    }

    /// The right side: one person's calls with times and lengths.
    fn call_info(&mut self, ui: &mut egui::Ui, jid: &str) {
        let name = self.core.display_name(jid);
        let calls: Vec<crate::store::Call> = self.core.store.calls(500).unwrap_or_default().into_iter().filter(|c| c.jid == jid).collect();
        egui::Panel::top("call_info_head").frame(Frame::new().fill(SURFACE()).inner_margin(Margin::symmetric(20, 12))).show(ui, |ui| {
            hrow(ui, |ui| {
                if icon_button(ui, Icon::Close, tr("Close")).clicked() {
                    self.calls_ui.sel = None;
                }
                label(ui, tr("Call info"), 16.0, TEXT());
            });
        });
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            Frame::new().inner_margin(Margin::symmetric(40, 24)).show(ui, |ui| page(ui, 560.0, |ui| {
                ui.vertical_centered(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(110.0), Sense::hover());
                    self.avatar_at(ui, r.center(), 55.0, &name, jid);
                    ui.add_space(10.0);
                    label(ui, &super::people::chat_who(&self.core, jid, &name).0, 20.0, TEXT());
                    if !jid.ends_with("@g.us") {
                        label(ui, &pretty_jid(jid), 14.0, MUTED());
                    }
                    ui.add_space(14.0);
                    hrow(ui, |ui| {
                        ui.add_space(((ui.available_width() - 3.0 * 96.0 - 2.0 * ui.spacing().item_spacing.x) / 2.0).max(0.0));
                        if super::chanui::info_action(ui, Icon::Chat, tr("Message")).clicked() {
                            self.open_chat(jid.to_string());
                        }
                        if super::chanui::info_action(ui, Icon::Phone, tr("Voice call")).clicked() {
                            self.start_call(jid, false);
                        }
                        if super::chanui::info_action(ui, Icon::Video, tr("Video call")).clicked() {
                            self.start_call(jid, true);
                        }
                    });
                });
                ui.add_space(20.0);
                card(ui, |ui| {
                    ui.with_layout(col_layout(), |ui| {
                        if calls.is_empty() {
                            label(ui, tr("No calls yet"), 14.0, MUTED());
                        }
                        let mut last_day = None;
                        for c in &calls {
                            let day = Local.timestamp_opt(c.ts, 0).single().map(|d| d.date_naive());
                            if day != last_day {
                                last_day = day;
                                ui.add_space(4.0);
                                label(ui, &day_label(c.ts), 13.0, MUTED());
                                ui.add_space(2.0);
                            }
                            let (arrow, what, color) = match (c.missed, c.from_me) {
                                (true, _) => (Icon::ArrowIn, if c.video { tr("Missed video call") } else { tr("Missed voice call") }, DANGER),
                                (false, true) => (Icon::ArrowOut, if c.video { tr("Outgoing video call") } else { tr("Outgoing voice call") }, ACCENT()),
                                (false, false) => (Icon::ArrowIn, if c.video { tr("Incoming video call") } else { tr("Incoming voice call") }, ACCENT()),
                            };
                            hrow(ui, |ui| {
                                let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                                paint_icon(ui.painter(), arrow, r, color);
                                label(ui, what, 14.0, TEXT());
                                farrow(ui, |ui| {
                                    let tail = match (c.missed, c.secs) {
                                        (true, _) => String::new(),
                                        (false, 0) if c.from_me => tr("Not answered").to_string(),
                                        (false, s) => duration(s),
                                    };
                                    label(ui, &format!("{}   {}", clock(c.ts), tail), 13.0, MUTED());
                                });
                            });
                        }
                    });
                });
            }));
        });
    }
}

/// A phone or camera button at the row's far end. True when clicked.
fn call_back_button(ui: &mut egui::Ui, rect: Rect, jid: &str, video: bool) -> bool {
    let mx = |x: f32| if he() { rect.left() + rect.right() - x } else { x };
    let cb = Rect::from_center_size(Pos2::new(mx(rect.right() - 30.0), rect.center().y), Vec2::splat(36.0));
    let r = ui.interact(cb, uid(("callbtn", jid, rect.top() as i32)), Sense::click());
    if r.hovered() {
        ui.painter().circle_filled(cb.center(), 18.0, RAISED());
    }
    paint_icon(ui.painter(), if video { Icon::Video } else { Icon::Phone }, cb.shrink(9.0), ACCENT());
    r.tip(if video { tr("Video call") } else { tr("Voice call") }).clicked()
}
