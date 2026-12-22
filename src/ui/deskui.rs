//! Your side of a chat: a private note, its column on the board, reminders, what flows learned,
//! and the flow running in it. Also the board page, and reminders that come up.

use super::extra::{fixed_child, info_block, text_field, wrap_row};
use super::*;
use crate::desk::Reminder;

/// State of these screens and of the flow editor.
#[derive(Default)]
pub(super) struct Tools {
    /// The note being typed: its chat, the text, and when it last changed.
    note: Option<(String, String, Option<Instant>)>,
    rem_text: String,
    rem_when: Option<(String, String)>,
    rem_unless: bool,
    pub quick_edit: Option<crate::desk::QuickReply>,
    /// The column being renamed: its name now, and the new one.
    col_edit: Option<(String, String)>,
    new_col: Option<String>,
    /// Looking for a chat to add to this column.
    add_to: Option<String>,
    add_query: String,
    pub flow: Option<super::flowui::Editor>,
}

fn at_local(day: chrono::NaiveDate, h: u32) -> i64 {
    day.and_hms_opt(h, 0, 0).and_then(|d| d.and_local_timezone(Local).earliest()).map_or(0, |d| d.timestamp())
}

/// Quick choices for "when", as (text, unix time).
fn whens() -> Vec<(&'static str, i64)> {
    let now = Local::now();
    let day = now.date_naive();
    let mut v = vec![("In 1 hour", now.timestamp() + 3600), ("In 3 hours", now.timestamp() + 3 * 3600)];
    if now.hour() < 19 {
        v.push(("Tonight 20:00", at_local(day, 20)));
    }
    v.push(("Tomorrow 09:00", at_local(day + chrono::Duration::days(1), 9)));
    v.push(("In a week", at_local(day + chrono::Duration::days(7), 9)));
    v
}

/// "2 h", "3 days": how long something has been there.
fn ago(since: i64) -> String {
    let s = (chrono::Utc::now().timestamp() - since).max(0);
    match s {
        0..=3599 => format!("{} {}", (s / 60).max(1), tr("min")),
        3600..=86399 => format!("{} {}", s / 3600, tr("h")),
        _ => format!("{} {}", s / 86400, tr("d")),
    }
}

impl KestrelApp {
    /// The note button in the chat header; a dot when there's something on the card.
    pub(super) fn desk_button(&mut self, ui: &mut egui::Ui, jid: &str) {
        let (has, due) = {
            let d = self.core.desk.get();
            (d.cards.contains_key(jid), d.reminders.iter().any(|r| r.chat == jid && r.due))
        };
        let on = self.right == Right::Desk;
        let r = icon_toggle(ui, Icon::Note, on, tr("Notes, reminders and flows"));
        if has || due {
            ui.painter().circle_filled(r.rect.center() + Vec2::new(9.0, -9.0), 4.0, if due { DANGER } else { ACCENT() });
        }
        if r.clicked() {
            self.right = if on { Right::None } else { Right::Desk };
        }
    }

    /// Reminders of this chat that came up, above the messages.
    pub(super) fn due_bar(&mut self, ui: &mut egui::Ui, jid: &str) {
        let due: Vec<Reminder> = self.core.desk.get().reminders.iter().filter(|r| r.chat == jid && r.due).cloned().collect();
        for r in due.iter().take(3) {
            egui::Panel::top(uid(("due_bar", r.id))).show_separator_line(false).frame(Frame::new().fill(SURFACE()).inner_margin(Margin::symmetric(20, 6))).show(ui, |ui| {
                hrow(ui, |ui| {
                    let (i, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    paint_icon(ui.painter(), Icon::Alarm, i, ACCENT());
                    let g = truncated(ui.painter(), &r.text, FontId::proportional(13.5), TEXT(), (ui.available_width() - 230.0).max(60.0));
                    ui.add(egui::Label::new(g));
                    farrow(ui, |ui| self.reminder_buttons(ui, r));
                });
            });
        }
    }

    fn reminder_buttons(&mut self, ui: &mut egui::Ui, r: &Reminder) {
        if btn(ui, tr("Done")).clicked() {
            self.core.desk.change(|d| d.reminders.retain(|x| x.id != r.id));
        }
        let later = btn(ui, tr("Later"));
        menu_of(&later).show(|ui| {
            ui.set_min_width(150.0);
            for (t, at) in whens() {
                if btn(ui, tr(t)).clicked() {
                    self.core.desk.change(|d| {
                        d.reminders.iter_mut().filter(|x| x.id == r.id).for_each(|x| {
                            x.at = at;
                            x.due = false;
                            x.made = chrono::Utc::now().timestamp();
                        })
                    });
                }
            }
        });
    }

    /// Dev shots only: something on every one of these screens (in the demo copy's own files).
    pub(super) fn demo_desk(&mut self) {
        if !cfg!(debug_assertions) || std::env::var_os("KESTREL_OFFLINE").is_none() {
            return;
        }
        self.core.desk.change(|d| *d = Default::default());
        self.core.flows.change(|d| d.flows.clear());
        let now = chrono::Utc::now().timestamp();
        let chats: Vec<Chat> = self.chats.iter().filter(|c| !c.is_group && !c.jid.ends_with("@newsletter")).take(5).cloned().collect();
        self.core.desk.change(|d| {
            for (s, t) in [("hours", "We're open Sunday to Thursday, 9:00–18:00."), ("address", "Our address: 12 Herzl St."), ("price", "Hi {name}! Here are our prices: …")] {
                d.add_quick(crate::desk::QuickReply { shortcut: s.into(), text: t.into(), ..Default::default() });
            }
            d.add_box(super::boxui::demo_box(0));
            for (i, c) in chats.iter().enumerate() {
                let s = d.stages[i % 3].clone();
                d.set_stage(&c.jid, &s);
                d.edit_card(&c.jid, |x| {
                    x.since = now - 5000 * (i as i64 * 9 + 1);
                    if i % 2 == 0 {
                        x.note = "Prefers mornings. Asked for a quote.".into();
                        x.facts.insert("email".into(), "maya@example.com".into());
                    }
                });
                if i < 2 {
                    d.reminders.push(Reminder { id: i as u64 + 1, chat: c.jid.clone(), chat_name: c.name.clone(), text: "Send the quote".into(), at: now + 7200 * i as i64 - 60, made: now, unless_reply: i == 1, due: i == 0 });
                }
            }
        });
        self.core.flows.change(|d| {
            for i in 0..2 {
                let mut f = super::flowui::demo_flow(i);
                f.enabled = i == 0;
                d.put(f);
            }
        });
        if let Some(c) = chats.first() {
            let f = self.core.flows.get().flows[0].clone();
            let mut r = crate::flows::Run::new(&f, &c.jid, now);
            r.state = crate::flows::State::Asked;
            self.core.runs.change(|x| {
                x.count.insert(f.id, (14, 11));
                x.runs.insert(c.jid.clone(), r);
            });
        }
    }

    /// A reminder came up, or a flow wants you to look.
    pub(super) fn on_reminder(&mut self, chat: String, name: String, text: String) {
        self.toast = Some((format!("{name}: {text}"), ACCENT(), Instant::now()));
        if self.core.cfg().notifications && !(self.focused && self.selected.as_deref() == Some(chat.as_str())) {
            show_toast(name, text, self.core.cfg().notification_sound);
        }
        self.chats_dirty = true;
    }

    /// The panel beside a chat.
    pub(super) fn desk_panel(&mut self, ui: &mut egui::Ui, jid: &str, name: &str) {
        super::extra::beside(ui, "deskpanel", 340.0).show(ui, |ui| {
            let ui = &mut fixed_child(ui);
            Frame::new().inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
                hrow(ui, |ui| {
                    if icon_button(ui, Icon::Close, tr("Close")).clicked() {
                        self.right = Right::None;
                    }
                    label(ui, tr("Notes & reminders"), 16.0, TEXT());
                });
            });
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                self.flow_block(ui, jid);
                info_block(ui, |ui| self.note_block(ui, jid));
                info_block(ui, |ui| {
                    label(ui, tr("On the board"), 13.0, MUTED());
                    ui.add_space(4.0);
                    let (stage, stages) = {
                        let d = self.core.desk.get();
                        (d.card(jid).stage, d.stages.clone())
                    };
                    wrap_row(ui, |ui| {
                        for s in &stages {
                            if chip(ui, tr(s), *s == stage).clicked() {
                                // a second click takes it off
                                let to = if *s == stage { "" } else { s.as_str() };
                                self.core.desk.change(|d| d.set_stage(jid, to));
                            }
                        }
                    });
                });
                info_block(ui, |ui| self.reminder_block(ui, jid, name));
                let facts = self.core.desk.get().card(jid).facts;
                if !facts.is_empty() {
                    info_block(ui, |ui| {
                        label(ui, tr("What they answered"), 13.0, MUTED());
                        ui.add_space(4.0);
                        for (k, v) in &facts {
                            hrow(ui, |ui| {
                                ui.with_layout(col_layout(), |ui| {
                                    ui.set_max_width(240.0);
                                    label(ui, k, 11.5, MUTED());
                                    if para(ui, v, 14.0, TEXT()).interact(Sense::click()).tip(tr("Click to copy")).clicked() {
                                        self.copy_later = Some(v.clone());
                                    }
                                });
                                farrow(ui, |ui| {
                                    if icon_button(ui, Icon::Close, tr("Remove")).clicked() {
                                        self.core.desk.change(|d| d.edit_card(jid, |c| drop(c.facts.remove(k))));
                                    }
                                });
                            });
                        }
                    });
                }
                Frame::new().inner_margin(Margin::symmetric(20, 12)).show(ui, |ui| para(ui, tr("Only you and the agents you connect see this. It stays on this PC."), 11.5, MUTED()));
            });
        });
    }

    fn note_block(&mut self, ui: &mut egui::Ui, jid: &str) {
        label(ui, tr("Private note"), 13.0, MUTED());
        ui.add_space(4.0);
        let stored = self.core.desk.get().card(jid).note;
        if self.tools.note.as_ref().is_none_or(|n| n.0 != jid) {
            self.keep_note();
            self.tools.note = Some((jid.to_string(), stored.clone(), None));
        }
        let Some((_, text, changed)) = &mut self.tools.note else { return };
        // the space you just typed isn't stored: that's no reason to take it away
        if changed.is_none() && text.trim_end() != stored.trim_end() {
            *text = stored; // a flow added a line
        }
        let r = super::extra::text_area_id(ui, text, tr("Anything worth remembering about this chat"), 4, f32::INFINITY, uid("desk_note"));
        if r.changed() {
            *changed = Some(Instant::now());
            ui.ctx().request_repaint_after(Duration::from_millis(900));
        }
        if r.lost_focus() || changed.is_some_and(|t| t.elapsed() > Duration::from_millis(800)) {
            self.keep_note();
        }
    }

    /// Write the note down if it changed.
    pub(super) fn keep_note(&mut self) {
        if let Some((jid, text, changed)) = &mut self.tools.note {
            if changed.take().is_some() {
                let t = text.trim_end().to_string();
                self.core.desk.change(|d| d.edit_card(jid, |c| c.note = t));
                self.chats_dirty = true;
            }
        }
    }

    fn reminder_block(&mut self, ui: &mut egui::Ui, jid: &str, name: &str) {
        label(ui, tr("Reminders"), 13.0, MUTED());
        ui.add_space(4.0);
        let mut mine: Vec<Reminder> = self.core.desk.get().reminders.iter().filter(|r| r.chat == jid).cloned().collect();
        mine.sort_by_key(|r| r.at);
        for r in &mine {
            hrow(ui, |ui| {
                let (i, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                paint_icon(ui.painter(), Icon::Alarm, i, if r.due { DANGER } else { ACCENT() });
                ui.with_layout(col_layout(), |ui| {
                    ui.set_max_width(210.0);
                    para(ui, &r.text, 13.5, TEXT());
                    let extra = if r.unless_reply { format!(" · {}", tr("if they don't answer")) } else { String::new() };
                    label(ui, &format!("{}{extra}", full_time(r.at)), 11.5, MUTED());
                });
                farrow(ui, |ui| {
                    if icon_button(ui, Icon::Close, tr("Remove")).clicked() {
                        self.core.desk.change(|d| d.reminders.retain(|x| x.id != r.id));
                    }
                });
            });
            ui.add_space(4.0);
        }
        text_field(ui, &mut self.tools.rem_text, tr("Remind me to…"), uid("rem_text"));
        ui.add_space(4.0);
        toggle_row(ui, tr("Only if they don't answer by then"), &mut self.tools.rem_unless);
        let mut at = None;
        wrap_row(ui, |ui| {
            for (t, when) in whens() {
                if chip(ui, tr(t), false).clicked() {
                    at = Some(when);
                }
            }
            if chip(ui, tr("Other time…"), self.tools.rem_when.is_some()).clicked() {
                let t = Local::now() + chrono::Duration::hours(2);
                self.tools.rem_when = if self.tools.rem_when.is_some() { None } else { Some((t.format("%Y-%m-%d").to_string(), t.format("%H:00").to_string())) };
            }
        });
        if let Some((d, t)) = &mut self.tools.rem_when {
            ui.add_space(4.0);
            let mut set = false;
            hrow(ui, |ui| {
                ui.add(TextEdit::singleline(d).hint_text("YYYY-MM-DD").desired_width(110.0));
                ui.add(TextEdit::singleline(t).hint_text("HH:MM").desired_width(60.0));
                set = btn(ui, tr("Set")).clicked();
            });
            let when = chrono::NaiveDateTime::parse_from_str(&format!("{} {}", d.trim(), t.trim()), "%Y-%m-%d %H:%M").ok().and_then(|x| x.and_local_timezone(Local).earliest()).map(|x| x.timestamp()).filter(|x| *x > chrono::Utc::now().timestamp());
            if set {
                match when {
                    Some(w) => at = Some(w),
                    None => self.toast = Some((tr("Pick a time in the future").to_string(), DANGER, Instant::now())),
                }
            }
        }
        if let Some(at) = at {
            let text = std::mem::take(&mut self.tools.rem_text).trim().to_string();
            let r = Reminder {
                id: crate::automation::next_id(),
                chat: jid.to_string(),
                chat_name: name.to_string(),
                text: if text.is_empty() { tr("Get back to them").to_string() } else { text },
                at,
                made: chrono::Utc::now().timestamp(),
                unless_reply: std::mem::take(&mut self.tools.rem_unless),
                due: false,
            };
            self.core.desk.change(|d| d.reminders.push(r));
            self.tools.rem_when = None;
            self.notify(&format!("{} {}", tr("I'll remind you"), full_time(at)));
        }
    }

    /// The flow in this chat: where it is, stop it, or start one.
    fn flow_block(&mut self, ui: &mut egui::Ui, jid: &str) {
        let run = self.core.runs.get().runs.get(jid).cloned();
        let flows: Vec<(u64, String)> = self.core.flows.get().flows.iter().filter(|f| f.problems().is_empty()).map(|f| (f.id, f.name.clone())).collect();
        let stopped = crate::flowrun::opted_out(&self.core, jid);
        if run.is_none() && flows.is_empty() && !stopped {
            return;
        }
        info_block(ui, |ui| {
            label(ui, tr("Flow"), 13.0, MUTED());
            ui.add_space(4.0);
            if stopped {
                para(ui, tr("They asked automatic messages to stop, so no flow starts here."), 13.0, TEXT());
                if btn(ui, tr("Allow again")).clicked() {
                    self.core.runs.change(|r| r.paused.remove(jid));
                }
                ui.add_space(4.0);
            }
            if let Some(run) = run {
                let name = self.core.flows.get().get(run.flow).map(|f| f.name.clone()).unwrap_or_default();
                hrow(ui, |ui| {
                    let (i, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                    paint_icon(ui.painter(), Icon::Flow, i, ACCENT());
                    ui.with_layout(col_layout(), |ui| {
                        ui.set_max_width(200.0);
                        label(ui, &name, 14.0, TEXT());
                        let what = match run.state {
                            crate::flows::State::Asked => tr("Waiting for their answer").to_string(),
                            crate::flows::State::Until(t) => format!("{} {}", tr("Goes on"), full_time(t)),
                            crate::flows::State::Go => tr("Running…").to_string(),
                        };
                        label(ui, &what, 12.0, MUTED());
                    });
                    farrow(ui, |ui| {
                        if btn(ui, tr("Stop")).clicked() {
                            crate::flowrun::stop(&self.core, jid);
                        }
                    });
                });
            } else if !flows.is_empty() {
                let b = btn(ui, tr("Start a flow…"));
                menu_of(&b).show(|ui| {
                    ui.set_min_width(200.0);
                    for (id, name) in &flows {
                        if menu_icon(ui, Icon::Run, name).clicked() {
                            if let Err(e) = crate::flowrun::start(&self.core, *id, jid, true, Default::default()) {
                                self.toast = Some((e.to_string(), DANGER, Instant::now()));
                            }
                        }
                    }
                });
            }
        });
    }

    // ------------------------------------------------------------ the board

    /// AI page → Board: chats in columns you drag them between, and every reminder.
    pub(super) fn board_page(&mut self, ui: &mut egui::Ui) {
        let desk = self.core.desk.get().clone();
        let mut rem = desk.reminders.clone();
        if !rem.is_empty() {
            rem.sort_by_key(|r| (!r.due, r.at));
            section_title(ui, tr("Reminders"));
            for r in &rem {
                hrow(ui, |ui| {
                    let (i, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    paint_icon(ui.painter(), Icon::Alarm, i, if r.due { DANGER } else { ACCENT() });
                    let w = (ui.available_width() - 210.0).max(120.0);
                    let g = truncated(ui.painter(), &format!("{} · {}  ·  {}", r.chat_name, r.text, full_time(r.at)), FontId::proportional(13.5), TEXT(), w);
                    if ui.add(egui::Label::new(g).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        self.open_chat(r.chat.clone());
                    }
                    farrow(ui, |ui| self.reminder_buttons(ui, r));
                });
            }
            ui.add_space(18.0);
        }
        section_title(ui, tr("Board"));
        para(ui, tr("Follow what's open: put chats in columns and drag them along. Only you see it."), 13.0, MUTED());
        ui.add_space(10.0);
        let h = (ui.ctx().content_rect().bottom() - ui.cursor().top() - 40.0).max(320.0);
        let mut moved: Option<(String, String)> = None;
        ScrollArea::horizontal().id_salt("board").auto_shrink([false, true]).show(ui, |ui| {
            ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), h), row_layout().with_cross_align(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                // as wide as fits, with room for the + at the end
                let n = desk.stages.len().max(1) as f32;
                let w = ((ui.available_width() - 40.0) / n - 12.0 - 22.0).clamp(190.0, 300.0);
                for s in &desk.stages {
                    self.board_column(ui, &desk, s, w, h, &mut moved);
                }
                if self.tools.new_col.is_none() {
                    if icon_button(ui, Icon::Plus, tr("New column")).clicked() {
                        self.tools.new_col = Some(String::new());
                    }
                    return;
                }
                ui.allocate_ui_with_layout(Vec2::new(200.0, 80.0), col_layout(), |ui| {
                    let Some(name) = &mut self.tools.new_col else { return };
                    let r = text_field(ui, name, tr("New column"), uid("new_col"));
                    let n = name.trim().to_string();
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    let ok = !n.is_empty() && !desk.stages.contains(&n);
                    hrow(ui, |ui| {
                        if ok && (primary_button(ui, tr("Add")).clicked() || enter) {
                            self.core.desk.change(|d| d.stages.push(n));
                            self.tools.new_col = None;
                        } else if btn(ui, tr("Cancel")).clicked() {
                            self.tools.new_col = None;
                        }
                    });
                });
            });
        });
        if let Some((chat, stage)) = moved {
            self.core.desk.change(|d| d.set_stage(&chat, &stage));
        }
    }

    fn board_column(&mut self, ui: &mut egui::Ui, desk: &crate::desk::Desk, stage: &str, w: f32, h: f32, moved: &mut Option<(String, String)>) {
        let mut cards: Vec<(&String, &crate::desk::Card)> = desk.cards.iter().filter(|(_, c)| c.stage == stage).collect();
        cards.sort_by_key(|(_, c)| -c.since);
        let frame = Frame::new().fill(SURFACE()).stroke(Stroke::new(1.0, LINE())).corner_radius(12).inner_margin(Margin::same(10));
        let (_, dropped) = ui.dnd_drop_zone::<String, ()>(frame, |ui| {
            ui.set_width(w);
            ui.set_min_height(h - 24.0);
            ui.with_layout(col_layout(), |ui| {
                self.column_head(ui, stage, cards.len());
                ui.add_space(6.0);
                ScrollArea::vertical().id_salt(("col", stage)).max_height(h - 110.0).show(ui, |ui| {
                    for (jid, c) in &cards {
                        self.board_card(ui, desk, jid, c, moved);
                        ui.add_space(6.0);
                    }
                });
                let add = list_link(ui, &format!("+ {}", tr("Add a chat")));
                if add.clicked() {
                    self.tools.add_query.clear();
                    self.tools.add_to = Some(stage.to_string());
                }
                menu_of(&add).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                    ui.set_width(230.0);
                    super::extra::search_field(ui, &mut self.tools.add_query, tr("Search"));
                    let q = self.tools.add_query.to_lowercase();
                    let hits: Vec<Chat> = self.core.store.list_chats_ext(&q, false, false, None, 40).unwrap_or_default();
                    ScrollArea::vertical().max_height(260.0).min_scrolled_height(200.0).show(ui, |ui| {
                        for c in hits.iter().filter(|c| !c.locked && desk.card(&c.jid).stage != stage) {
                            if menu_icon(ui, if c.is_group { Icon::Community } else { Icon::Person }, &c.name).clicked() {
                                *moved = Some((c.jid.clone(), stage.to_string()));
                                ui.close();
                            }
                        }
                    });
                });
            });
        });
        if let Some(j) = dropped {
            *moved = Some((j.to_string(), stage.to_string()));
        }
    }

    fn column_head(&mut self, ui: &mut egui::Ui, stage: &str, n: usize) {
        if let Some((_, to)) = self.tools.col_edit.as_mut().filter(|e| e.0 == stage) {
            let r = text_field(ui, to, "", uid("col_name"));
            if !r.has_focus() && !r.lost_focus() {
                r.request_focus();
            }
            if r.lost_focus() {
                let to = to.clone();
                if !ui.input(|i| i.key_pressed(Key::Escape)) {
                    self.core.desk.change(|d| d.rename_stage(stage, &to));
                }
                self.tools.col_edit = None;
            }
            return;
        }
        let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
        let g = truncated(ui.painter(), tr(stage), FontId::proportional(14.0), TEXT(), r.width() - 70.0);
        let count = gal(ui, &n.to_string(), 12.5, MUTED());
        let (gx, cx) = if he() { (r.right() - g.size().x - 4.0, r.right() - g.size().x - 14.0 - count.size().x) } else { (r.left() + 4.0, r.left() + g.size().x + 14.0) };
        ui.painter().galley(Pos2::new(cx, r.center().y - count.size().y / 2.0), count, MUTED());
        ui.painter().galley(Pos2::new(gx, r.center().y - g.size().y / 2.0), g, TEXT());
        let at = Pos2::new(if he() { r.left() + 13.0 } else { r.right() - 13.0 }, r.center().y);
        row_menu(ui, &resp, at, |ui| {
            ui.set_min_width(150.0);
            if menu_icon(ui, Icon::Pen, tr("Rename")).clicked() {
                self.tools.col_edit = Some((stage.to_string(), stage.to_string()));
                ui.close();
            }
            if menu_icon(ui, Icon::Trash, tr("Delete column")).tip(tr("Its chats leave the board. Notes stay.")).clicked() {
                self.core.desk.change(|d| d.remove_stage(stage));
                ui.close();
            }
        });
    }

    fn board_card(&mut self, ui: &mut egui::Ui, desk: &crate::desk::Desk, jid: &str, c: &crate::desk::Card, moved: &mut Option<(String, String)>) {
        let name = super::people::chat_who(&self.core, jid, &self.core.display_name(jid)).0;
        let note = c.note.lines().find(|l| !l.trim().is_empty()).unwrap_or("").to_string();
        let due = desk.reminders.iter().any(|r| r.chat == jid && r.due);
        let id = uid(("board_card", jid));
        let h = if note.is_empty() { 50.0 } else { 70.0 };
        let drag = ui.dnd_drag_source(id, jid.to_string(), |ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
            let over = row_hot(ui, id, r);
            ui.painter().rect(r, 10, if over { HOVER() } else { BG() }, Stroke::new(1.0, LINE()), egui::StrokeKind::Inside);
            let mx = |x: f32| if he() { r.left() + r.right() - x } else { x };
            self.avatar_at(ui, Pos2::new(mx(r.left() + 25.0), r.top() + 25.0), 15.0, &name, jid);
            let p = ui.painter();
            let put = |g: Arc<Galley>, left: f32, y: f32, c: Color32| {
                let x = if he() { mx(r.left() + left) - g.size().x } else { r.left() + left };
                p.galley(Pos2::new(x, y), g, c);
            };
            put(truncated(p, &name, FontId::proportional(14.0), TEXT(), r.width() - 82.0), 50.0, r.top() + 8.0, TEXT());
            put(line_galley(p, &ago(c.since), FontId::proportional(11.5), if due { DANGER } else { MUTED() }), 50.0, r.top() + 27.0, MUTED());
            if !note.is_empty() {
                put(truncated(p, &note, FontId::proportional(12.0), MUTED(), r.width() - 20.0), 10.0, r.top() + 48.0, MUTED());
            }
            r
        });
        let r = drag.inner;
        let resp = ui.interact(r, id, Sense::click());
        let at = Pos2::new(if he() { r.left() + 17.0 } else { r.right() - 17.0 }, r.top() + 18.0);
        row_menu(ui, &resp, at, |ui| {
            ui.set_min_width(180.0);
            for s in desk.stages.iter().filter(|s| **s != c.stage) {
                if menu_icon(ui, Icon::Board, &format!("{} {}", tr("Move to"), tr(s))).clicked() {
                    *moved = Some((jid.to_string(), s.clone()));
                    ui.close();
                }
            }
            if menu_icon(ui, Icon::Note, tr("Notes & reminders")).clicked() {
                self.open_chat(jid.to_string());
                self.right = Right::Desk;
                ui.close();
            }
            if menu_icon(ui, Icon::Close, tr("Take off the board")).clicked() {
                *moved = Some((jid.to_string(), String::new()));
                ui.close();
            }
        });
        if resp.clicked() {
            self.open_chat(jid.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_times_are_in_the_future_and_in_order() {
        let now = chrono::Utc::now().timestamp();
        let v = whens();
        assert!(v.iter().all(|w| w.1 > now), "{v:?}");
        assert!(v.first().unwrap().1 < v.last().unwrap().1);
    }
}
