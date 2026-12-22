//! Message boxes and quick replies: the editor with its live preview, the pages where they're
//! kept, the suggestions above the message box, and the business messages you can answer.

use super::extra::{text_area, text_field, wrap_row};
use super::smallui::{select, selection};
use super::*;
use crate::boxes::{Choices, Tap};
use crate::desk::{BoxMsg, BoxStyle, FIELDS, QuickReply};

const STYLES: [(BoxStyle, &str, &str); 3] = [
    (BoxStyle::Poll, "Tap to choose", "Sent as a WhatsApp poll, so they answer with one tap. Works for everyone."),
    (BoxStyle::Numbers, "Numbered list", "Sent as one message. They answer with the number."),
    (BoxStyle::Buttons, "Business buttons", "WhatsApp's own buttons. They are meant for business accounts, so a personal number that sends them could be restricted."),
];

/// Ready-made boxes to start from: (name, title, text, small print, options).
const STARTERS: [(&str, &str, &str, &str, &[&str]); 6] = [
    ("Welcome menu", "Hi {name}, how can we help?", "Choose one and we'll take it from there.", "We answer Sun–Thu, 9:00–18:00", &["Prices", "Opening hours", "Book a time", "Talk to a person"]),
    ("Pick a time", "When works for you?", "Choose the time that suits you best.", "", &["Morning", "Noon", "Evening"]),
    ("Confirm", "Please confirm", "Your appointment is tomorrow at 10:00.", "", &["Confirmed", "Another time", "Cancel"]),
    ("Feedback", "How was it?", "Your answer helps us improve.", "Thank you!", &["⭐⭐⭐⭐⭐ Great", "⭐⭐⭐ Okay", "⭐ Not good"]),
    ("Price quote", "Your quote", "Service: …\nPrice: …\nReady by: …", "Valid for 14 days", &["I accept", "I have a question"]),
    ("Payment details", "Payment details", "Amount: …\nBank transfer to: …\nPlease send a photo of the receipt here.", "Thank you!", &[]),
];

/// Quick replies most people need: (shortcut, text).
const QUICK_STARTERS: [(&str, &str); 6] = [
    ("hello", "{greeting} {name}! How can I help?"),
    ("hours", "We're open Sunday to Thursday, 9:00–18:00."),
    ("address", "Our address: …"),
    ("price", "Hi {name}! Here are our prices: …"),
    ("later", "Thanks for your message! I'll get back to you today."),
    ("thanks", "Thank you, {name}! Have a great day."),
];

/// Buttons that put a field like {name} where the cursor is.
pub(super) fn field_chips(ui: &mut egui::Ui, value: &mut String, id: Id, extra: &[String]) {
    wrap_row(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::new(5.0, 4.0);
        let all = FIELDS.iter().map(|(f, tip)| (f.to_string(), tr(tip).to_string())).chain(extra.iter().map(|e| (format!("{{{e}}}"), tr("Saved answer").to_string())));
        for (f, tip) in all {
            let g = gal(ui, &f, 12.0, MUTED());
            if ui.add(egui::Button::new(g).fill(RAISED()).corner_radius(10).min_size(Vec2::new(0.0, 22.0))).tip(tip).clicked() {
                let n = value.chars().count();
                let (a, b) = selection(ui.ctx(), id).map_or((n, n), |(a, b)| (a.min(n), b.min(n)));
                *value = value.chars().take(a).chain(f.chars()).chain(value.chars().skip(b)).collect();
                let at = a + f.chars().count();
                select(ui.ctx(), id, at, at);
                ui.memory_mut(|m| m.request_focus(id));
            }
        }
    });
}

/// A list of options with a box for the next one.
pub(super) fn option_list(ui: &mut egui::Ui, options: &mut Vec<String>, max: usize, key: &str) {
    if options.len() < max && options.last().is_none_or(|o| !o.trim().is_empty()) {
        options.push(String::new());
    }
    let (mut remove, last) = (None, options.len() - 1);
    let w = ui.available_width() - 44.0;
    for (i, o) in options.iter_mut().enumerate() {
        let hint = if i == last { tr("Add option") } else { "" };
        hrow(ui, |ui| {
            ui.allocate_ui_with_layout(Vec2::new(w, 34.0), col_layout(), |ui| text_field(ui, o, hint, uid((key, i))));
            if i != last || !o.trim().is_empty() {
                if icon_button(ui, Icon::Close, tr("Remove")).clicked() {
                    remove = Some(i);
                }
            }
        });
    }
    if let Some(i) = remove {
        options.remove(i);
    }
}

/// The fields of a message box. `answers`: names of saved answers a flow can put in.
pub(super) fn box_fields(ui: &mut egui::Ui, b: &mut BoxMsg, key: &str, buttons_ok: bool, answers: &[String]) {
    text_field(ui, &mut b.title, tr("Title (optional)"), uid((key, "title")));
    ui.add_space(6.0);
    let r = text_area(ui, &mut b.body, tr("Text"), 3, f32::INFINITY);
    ui.add_space(4.0);
    field_chips(ui, &mut b.body, r.id, answers);
    ui.add_space(8.0);
    label(ui, tr("Options they can choose"), 13.0, MUTED());
    option_list(ui, &mut b.options, BoxMsg::limit(b.style), &format!("{key}opt"));
    ui.add_space(6.0);
    text_field(ui, &mut b.footer, tr("Small print (optional)"), uid((key, "foot")));
    if b.picks().is_empty() {
        return;
    }
    ui.add_space(10.0);
    label(ui, tr("How the options are sent"), 13.0, MUTED());
    wrap_row(ui, |ui| {
        for (s, name, _) in STYLES {
            if s == BoxStyle::Buttons && !buttons_ok && b.style != s {
                continue;
            }
            if chip(ui, tr(name), b.style == s).clicked() {
                b.style = s;
            }
        }
    });
    if let Some((_, _, about)) = STYLES.iter().find(|s| s.0 == b.style) {
        para(ui, tr(about), 12.0, if b.style == BoxStyle::Buttons { DANGER } else { MUTED() });
    }
    if b.style == BoxStyle::Buttons && !buttons_ok {
        para(ui, tr("Buttons are turned off in Settings → Chats."), 12.0, DANGER);
    }
}

/// WhatsApp formatting (*bold*, links) at a width.
pub(super) fn rich_para(ui: &mut egui::Ui, text: &str, size: f32, w: f32) {
    let r = rich::rich_galley(ui.painter(), text, size, TEXT(), LINK(), w);
    ui.add(egui::Label::new(r.galley.clone()));
}

fn bubble(ui: &mut egui::Ui, w: f32, add: impl FnOnce(&mut egui::Ui)) {
    Frame::new().fill(MINE()).corner_radius(10).inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
        ui.set_width(w);
        ui.with_layout(col_layout(), add);
    });
}

/// A line between the text of a box and its buttons, then one button.
fn button_line(ui: &mut egui::Ui, icon: Icon, text: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
    let p = ui.painter();
    p.hline(r.x_range(), r.top(), Stroke::new(1.0, LINE()));
    if resp.hovered() {
        p.rect_filled(r.shrink2(Vec2::new(0.0, 2.0)), 6, HOVER().gamma_multiply(0.6));
    }
    let g = truncated(p, text, FontId::proportional(14.0), LINK(), r.width() - 34.0);
    let total = g.size().x + 22.0;
    let left = r.center().x - total / 2.0;
    let (ix, gx) = if he() { (left + total - 7.0, left) } else { (left + 7.0, left + 22.0) };
    paint_icon(p, icon, Rect::from_center_size(Pos2::new(ix, r.center().y), Vec2::splat(14.0)), LINK());
    p.galley(Pos2::new(gx, r.center().y - g.size().y / 2.0), g, LINK());
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// How a box will look in the chat.
pub(super) fn box_preview(ui: &mut egui::Ui, b: &BoxMsg, w: f32) {
    let picks = b.picks();
    if b.title.trim().is_empty() && b.body.trim().is_empty() {
        para(ui, tr("Write a title or a text, and it shows here the way they'll see it."), 13.0, MUTED());
        return;
    }
    if picks.is_empty() || b.style == BoxStyle::Numbers {
        return bubble(ui, w, |ui| rich_para(ui, &b.text(true), 14.5, w));
    }
    if b.style == BoxStyle::Buttons {
        return bubble(ui, w, |ui| {
            rich_para(ui, &b.text(false), 14.5, w);
            ui.add_space(6.0);
            for o in &picks {
                button_line(ui, Icon::Reply, o);
            }
        });
    }
    let (before, question) = b.poll_parts();
    if let Some(t) = before {
        bubble(ui, w, |ui| rich_para(ui, &t, 14.5, w));
        ui.add_space(4.0);
    }
    bubble(ui, w, |ui| {
        para(ui, &question, 15.0, TEXT());
        label(ui, tr("Select one"), 12.0, MINE_MUTED());
        ui.add_space(2.0);
        for o in &picks {
            hrow(ui, |ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                ui.painter().circle_stroke(r.center(), 7.5, Stroke::new(1.5, MINE_MUTED()));
                let g = truncated(ui.painter(), o, FontId::proportional(14.0), TEXT(), (w - 30.0).max(40.0));
                ui.add(egui::Label::new(g));
            });
        }
    });
}

/// For dev shots.
pub(super) fn demo_box(i: usize) -> BoxMsg {
    starter_box(i.min(STARTERS.len() - 1))
}

fn starter_box(i: usize) -> BoxMsg {
    let (name, title, body, footer, options) = STARTERS[i];
    BoxMsg { name: tr(name).into(), title: tr(title).into(), body: tr(body).into(), footer: tr(footer).into(), options: options.iter().map(|o| tr(o).to_string()).collect(), ..Default::default() }
}

impl KestrelApp {
    /// The message box editor: what it says on one side, how it looks on the other.
    /// Opened from a chat it sends; opened from the AI page it only saves.
    pub(super) fn box_dialog(&mut self, ui: &mut egui::Ui, b: &mut BoxMsg) -> bool {
        let mut keep = true;
        let to = self.selected.clone().filter(|_| self.view == View::Chats);
        label(ui, tr("Message box"), 18.0, TEXT());
        para(ui, tr("A tidy message with a title and options to tap, instead of a wall of text."), 13.0, MUTED());
        ui.add_space(8.0);
        let saved = self.core.desk.get().boxes.clone();
        wrap_row(ui, |ui| {
            for s in &saved {
                if chip(ui, &s.name, b.id == s.id).clicked() {
                    *b = s.clone();
                }
            }
            for (i, s) in STARTERS.iter().enumerate() {
                if saved.iter().all(|x| x.name != tr(s.0)) && chip(ui, tr(s.0), false).clicked() {
                    *b = starter_box(i);
                }
            }
        });
        ui.add_space(10.0);
        let full = ui.available_width();
        let wide = full > 600.0;
        let buttons_ok = self.core.cfg().biz_buttons;
        // what the fields turn into in this chat
        let mut shown = b.clone();
        if let Some(j) = &to {
            for t in [&mut shown.title, &mut shown.body, &mut shown.footer] {
                *t = crate::desk::fill(t, &self.core, j);
            }
        }
        let preview = |ui: &mut egui::Ui, w: f32| {
            Frame::new().fill(BG()).corner_radius(12).inner_margin(Margin::same(14)).show(ui, |ui| {
                ui.set_width(w - 28.0);
                ui.set_min_height(120.0);
                ui.with_layout(col_layout(), |ui| {
                    label(ui, tr("Preview"), 12.0, MUTED());
                    ui.add_space(4.0);
                    box_preview(ui, &shown, w - 52.0);
                });
            });
        };
        let max_h = (ui.ctx().content_rect().height() - 300.0).max(220.0);
        ScrollArea::vertical().max_height(max_h).min_scrolled_height(max_h).show(ui, |ui| {
            if wide {
                hrow_top(ui, |ui| {
                    ui.allocate_ui_with_layout(Vec2::new(full - 322.0, 0.0), col_layout(), |ui| box_fields(ui, b, "bx", buttons_ok, &[]));
                    ui.add_space(8.0);
                    ui.allocate_ui_with_layout(Vec2::new(290.0, 0.0), col_layout(), |ui| preview(ui, 290.0));
                });
            } else {
                box_fields(ui, b, "bx", buttons_ok, &[]);
                ui.add_space(10.0);
                preview(ui, full - 14.0);
            }
        });
        ui.add_space(10.0);
        if to.is_none() || b.id != 0 {
            text_field(ui, &mut b.name, tr("Name, so you find it again"), uid("bxname"));
            ui.add_space(8.0);
        }
        let problem = b.problem();
        farrow(ui, |ui| {
            if let Some(jid) = to.filter(|_| problem.is_none()) {
                if primary_button(ui, tr("Send")).clicked() {
                    let (core, b2) = (self.core.clone(), shown.clone());
                    self.task(async move { core.send_box(Actor::Human, &jid, &b2).await }, |app, _| app.msgs_dirty = true);
                    if self.composer.trim() == b.body.trim() {
                        self.composer.clear();
                    }
                    self.scroll_bottom = true;
                    keep = false;
                }
            }
            if problem.is_none() && btn(ui, tr(if b.id == 0 { "Save for later" } else { "Save changes" })).clicked() {
                let mut s = b.clone();
                s.options = s.picks();
                if s.name.trim().is_empty() {
                    s.name = [&s.title, &s.body].into_iter().find(|t| !t.trim().is_empty()).map(|t| t.trim().lines().next().unwrap_or("").chars().take(30).collect()).unwrap_or_default();
                }
                b.name = s.name.clone();
                b.id = self.core.desk.change(|d| d.add_box(s));
                self.notify(tr("Saved. You'll find it under AI → Quick replies."));
                keep = self.view == View::Chats;
            }
            if btn(ui, tr("Cancel")).clicked() {
                keep = false;
            }
            if let Some(p) = problem {
                label(ui, tr(p), 12.5, MUTED());
            }
        });
        keep
    }

    /// Suggested answers above the message box: your quick replies that fit what they wrote, or
    /// the ones you asked Claude for. A click puts one in the message box; nothing sends itself.
    pub(super) fn reply_boxes(&mut self, ui: &mut egui::Ui, jid: &str) {
        if !self.composer.is_empty() || self.editing.is_some() || self.send_media.is_some() || self.av.recorder.is_some() {
            return;
        }
        let asked = self.small.replies.as_ref().filter(|r| r.0 == jid).map(|r| r.1.clone());
        let last = self.messages.iter().rev().find(|m| m.kind != "system" && !m.deleted);
        let quick: Vec<QuickReply> = match last {
            Some(m) if asked.is_none() && !m.from_me && self.core.cfg().suggest_replies && self.small.no_boxes.as_ref() != Some(&m.id) => {
                let mut v = crate::desk::suggest(&self.core.desk.get().quick, &m.text);
                v.truncate(3);
                v
            }
            _ => Vec::new(),
        };
        let last_id = last.map(|m| m.id.clone());
        if asked.is_none() && quick.is_empty() {
            return;
        }
        let from_claude = asked.is_some();
        let cards: Vec<(String, String)> = match asked {
            Some(v) => v.into_iter().map(|t| (String::new(), t)).collect(),
            None => quick.iter().map(|q| (format!("/{}", q.shortcut), crate::desk::fill(&q.text, &self.core, jid))).collect(),
        };
        let (mut put, mut send, mut close) = (None, None, false);
        hrow(ui, |ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
            paint_icon(ui.painter(), if from_claude { Icon::Sparkle } else { Icon::Bolt }, r, ACCENT());
            label(ui, tr(if from_claude { "Suggested by Claude" } else { "Quick replies that fit" }), 12.5, MUTED());
            farrow(ui, |ui| {
                close = icon_button(ui, Icon::Close, tr("Close")).clicked();
            });
        });
        let n = cards.len().clamp(1, 4);
        let gap = 8.0;
        let w = ((ui.available_width() - gap * (n as f32 - 1.0)) / n as f32).floor();
        hrow_top(ui, |ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (i, (head, text)) in cards.iter().take(n).enumerate() {
                let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 74.0), Sense::click());
                let over = ui.rect_contains_pointer(r);
                let p = ui.painter();
                p.rect(r, 10, if over { HOVER() } else { BG() }, Stroke::new(1.0, if over { ACCENT() } else { LINE() }), egui::StrokeKind::Inside);
                let inner = r.shrink2(Vec2::new(12.0, 9.0));
                let mut y = inner.top();
                if !head.is_empty() {
                    let g = truncated(p, head, FontId::proportional(12.0), ACCENT(), inner.width());
                    let x = if he() { inner.right() - g.size().x } else { inner.left() };
                    p.galley(Pos2::new(x, y), g, ACCENT());
                    y += 17.0;
                }
                let body = rtl_galley(p, text, FontId::proportional(13.5), TEXT(), inner.width(), false);
                p.with_clip_rect(Rect::from_min_max(Pos2::new(inner.left(), y), inner.max)).galley(Pos2::new(inner.left(), y), body, TEXT());
                if over {
                    let c = Pos2::new(if he() { r.left() + 18.0 } else { r.right() - 18.0 }, r.bottom() - 18.0);
                    let b = ui.interact(Rect::from_center_size(c, Vec2::splat(28.0)), resp.id.with("send"), Sense::click());
                    ui.painter().circle_filled(c, 13.0, ACCENT());
                    paint_icon(ui.painter(), Icon::Send, Rect::from_center_size(c, Vec2::splat(13.0)), ON_ACCENT());
                    if b.tip(tr("Send now")).clicked() {
                        send = Some(i);
                    }
                }
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    put = Some(i);
                }
            }
        });
        ui.add_space(8.0);
        if let Some(i) = send.or(put) {
            // a quick reply with a file goes through the preview, never straight out
            if let Some(q) = quick.get(i) {
                self.use_quick(q);
                self.count_quick(q.id);
            } else {
                self.composer = cards[i].1.clone();
            }
            if send.is_some() && self.send_media.is_none() {
                self.send_composer();
            } else {
                ui.memory_mut(|m| m.request_focus(uid(COMPOSER)));
            }
            close = true;
        }
        if close {
            self.small.replies = None;
            self.small.no_boxes = last_id;
        }
    }

    pub(super) fn count_quick(&self, id: u64) {
        self.core.desk.change(|d| d.quick.iter_mut().filter(|q| q.id == id).for_each(|q| q.used += 1));
    }

    /// AI page → Quick replies: the saved answers and message boxes.
    pub(super) fn quick_page(&mut self, ui: &mut egui::Ui) {
        if let Some(q) = self.tools.quick_edit.take() {
            self.tools.quick_edit = self.quick_editor(ui, q);
            return;
        }
        let (quick, boxes) = {
            let d = self.core.desk.get();
            (d.quick.clone(), d.boxes.clone())
        };
        section_title(ui, tr("Quick replies"));
        para(ui, tr("Answers you type often. Write / in a chat and pick one, or let Kestrel offer the ones that fit what they wrote."), 13.0, MUTED());
        ui.add_space(8.0);
        let mut delete = None;
        for q in &quick {
            let act = self.saved_row(ui, if q.file.is_empty() { Icon::Bolt } else { Icon::Clip }, &format!("/{}", q.shortcut), &q.text, q.id);
            match act {
                Some(false) => self.tools.quick_edit = Some(q.clone()),
                Some(true) => delete = Some(q.id),
                None => {}
            }
        }
        if let Some(id) = delete {
            self.core.desk.change(|d| d.quick.retain(|q| q.id != id));
        }
        wrap_row(ui, |ui| {
            if primary_button(ui, tr("New quick reply")).clicked() {
                self.tools.quick_edit = Some(QuickReply::default());
            }
            for (s, t) in QUICK_STARTERS {
                if quick.iter().all(|q| q.shortcut != tr(s)) && chip(ui, &format!("+ /{}", tr(s)), false).clicked() {
                    self.tools.quick_edit = Some(QuickReply { shortcut: tr(s).into(), text: tr(t).into(), ..Default::default() });
                }
            }
        });
        ui.add_space(8.0);
        let mut on = self.core.cfg().suggest_replies;
        if toggle_row(ui, tr("Offer quick replies that fit a message (checked on this PC only)"), &mut on) {
            self.core.update_config(|c| c.suggest_replies = on);
        }
        ui.add_space(26.0);

        section_title(ui, tr("Message boxes"));
        para(ui, tr("Tidy messages with a title and options to tap. Send one from the + button in a chat, or use it in a flow."), 13.0, MUTED());
        ui.add_space(8.0);
        let (mut open, mut delete) = (None, None);
        for b in &boxes {
            let sub = [b.title.as_str(), b.body.as_str()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · ");
            match self.saved_row(ui, Icon::Boxes, &b.name, &sub, b.id) {
                Some(false) => open = Some(b.clone()),
                Some(true) => delete = Some(b.id),
                None => {}
            }
        }
        if let Some(id) = delete {
            self.core.desk.change(|d| d.boxes.retain(|b| b.id != id));
        }
        wrap_row(ui, |ui| {
            if primary_button(ui, tr("New message box")).clicked() {
                open = Some(BoxMsg::default());
            }
            for (i, s) in STARTERS.iter().enumerate() {
                if boxes.iter().all(|b| b.name != tr(s.0)) && chip(ui, &format!("+ {}", tr(s.0)), false).clicked() {
                    open = Some(starter_box(i));
                }
            }
        });
        if let Some(b) = open {
            self.dialog = Some(Dialog::More(moreui::MoreDialog::Box(b)));
        }
    }

    /// One saved thing: icon, name, text, and its edit and delete buttons. Some(true) = delete.
    pub(super) fn saved_row(&mut self, ui: &mut egui::Ui, icon: Icon, name: &str, text: &str, id: u64) -> Option<bool> {
        let mut out = None;
        let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 56.0), Sense::click());
        let over = row_hot(ui, resp.id, r);
        let p = ui.painter();
        p.rect(r, 12, if over { HOVER() } else { SURFACE() }, Stroke::new(1.0, LINE()), egui::StrokeKind::Inside);
        let mx = |x: f32| if he() { r.left() + r.right() - x } else { x };
        paint_icon(p, icon, Rect::from_center_size(Pos2::new(mx(r.left() + 26.0), r.center().y), Vec2::splat(18.0)), ACCENT());
        let put = |g: Arc<Galley>, y: f32, c: Color32| {
            let x = if he() { r.right() - 50.0 - g.size().x } else { r.left() + 50.0 };
            p.galley(Pos2::new(x, y), g, c);
        };
        let w = r.width() - 100.0;
        put(truncated(p, name, FontId::proportional(14.5), TEXT(), w), r.top() + 9.0, TEXT());
        let one = text.split_whitespace().collect::<Vec<_>>().join(" ");
        put(truncated(p, &one, FontId::proportional(12.5), MUTED(), w), r.top() + 30.0, MUTED());
        row_menu(ui, &resp, Pos2::new(mx(r.right() - 26.0), r.center().y), |ui| {
            ui.set_min_width(150.0);
            if menu_icon(ui, Icon::Pen, tr("Edit")).clicked() {
                out = Some(false);
                ui.close();
            }
            if menu_icon(ui, Icon::Trash, tr("Delete")).clicked() {
                out = Some(true);
                ui.close();
            }
        });
        let _ = id;
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            out = Some(false);
        }
        ui.add_space(6.0);
        out
    }

    fn quick_editor(&mut self, ui: &mut egui::Ui, mut q: QuickReply) -> Option<QuickReply> {
        let mut done = false;
        card(ui, |ui| {
            ui.with_layout(col_layout(), |ui| {
                label(ui, tr("Quick reply"), 18.0, TEXT());
                ui.add_space(8.0);
                label(ui, tr("Shortcut. In a chat you type / and this word."), 13.0, MUTED());
                text_field(ui, &mut q.shortcut, tr("e.g. hours"), uid("qr_short"));
                ui.add_space(10.0);
                label(ui, tr("Message"), 13.0, MUTED());
                let r = text_area(ui, &mut q.text, tr("What it says"), 5, f32::INFINITY);
                ui.add_space(4.0);
                field_chips(ui, &mut q.text, r.id, &[]);
                ui.add_space(10.0);
                hrow(ui, |ui| {
                    if q.file.is_empty() {
                        if btn(ui, tr("Attach a photo or file…")).clicked() {
                            if let Some(f) = rfd::FileDialog::new().pick_file() {
                                q.file = f.to_string_lossy().into_owned();
                            }
                        }
                    } else {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                        paint_icon(ui.painter(), Icon::Clip, r, MUTED());
                        let name = std::path::Path::new(&q.file).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                        label(ui, &name, 13.5, TEXT());
                        if btn(ui, tr("Remove")).clicked() {
                            q.file.clear();
                        }
                    }
                });
                ui.add_space(14.0);
                let short = crate::desk::shortcut(&q.shortcut);
                let taken = self.core.desk.get().quick.iter().any(|x| x.id != q.id && x.shortcut == short);
                let ok = !short.is_empty() && !taken && !(q.text.trim().is_empty() && q.file.is_empty());
                farrow(ui, |ui| {
                    if ok && primary_button(ui, tr("Save")).clicked() {
                        self.core.desk.change(|d| d.add_quick(q.clone()));
                        done = true;
                    }
                    if btn(ui, tr("Cancel")).clicked() {
                        done = true;
                    }
                    if taken {
                        label(ui, tr("Another quick reply has this shortcut."), 12.5, DANGER);
                    }
                });
            });
        });
        (!done).then_some(q)
    }

    /// A business message in its bubble: title, text, small print, and the buttons or list,
    /// which answer the way WhatsApp's do.
    pub(super) fn choices_ui(&mut self, ui: &mut egui::Ui, c: &Choices, w: f32, meta: Color32) -> Option<MsgAction> {
        let mut act = None;
        if !c.title.trim().is_empty() {
            rich_para(ui, &format!("*{}*", c.title.trim()), 15.5, w);
            ui.add_space(2.0);
        }
        if !c.body.trim().is_empty() {
            let r = rich::rich_galley(ui.painter(), &c.body, 14.5, TEXT(), LINK(), w);
            let resp = ui.add(egui::Label::new(r.galley.clone()).sense(Sense::click()));
            if resp.clicked() {
                if let Some(u) = resp.interact_pointer_pos().and_then(|p| r.link_at(p - resp.rect.min)) {
                    act = Some(MsgAction::OpenUrl(u.to_string()));
                }
            }
        }
        if !c.footer.trim().is_empty() {
            ui.add_space(2.0);
            para(ui, c.footer.trim(), 12.0, meta);
        }
        ui.add_space(6.0);
        for (i, (text, tap)) in c.taps.iter().enumerate() {
            match tap {
                Tap::Reply { id, how, index } => {
                    if button_line(ui, Icon::Reply, text).clicked() {
                        act = Some(MsgAction::Tap { how: *how, index: *index, title: text.clone(), small: String::new(), id: id.clone() });
                    }
                }
                Tap::Url(u) => {
                    if button_line(ui, Icon::External, text).tip(u).clicked() {
                        act = Some(MsgAction::OpenUrl(u.clone()));
                    }
                }
                Tap::Call(n) => {
                    if button_line(ui, Icon::Phone, text).tip(n).clicked() {
                        self.copy_later = Some(n.clone());
                        self.notify(tr("Phone number copied"));
                    }
                }
                Tap::Copy(code) => {
                    if button_line(ui, Icon::Copy, text).clicked() {
                        self.copy_later = Some(code.clone());
                        self.notify(tr("Copied"));
                    }
                }
                Tap::List { how, sections } => {
                    let b = button_line(ui, Icon::List, text);
                    let b = b.clone().with_new_rect(b.rect);
                    ui.push_id(i, |_| {});
                    menu_of(&b).show(|ui| {
                        ui.set_width(300.0);
                        let h = (ui.ctx().content_rect().height() * 0.5).max(160.0);
                        ScrollArea::vertical().max_height(h).min_scrolled_height(h.min(420.0)).show(ui, |ui| {
                            ui.with_layout(col_layout(), |ui| {
                                for (head, rows) in sections {
                                    if !head.is_empty() {
                                        label(ui, head, 12.5, ACCENT());
                                    }
                                    for (t, d, id) in rows {
                                        let r = Frame::new().inner_margin(Margin::symmetric(6, 5)).show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.with_layout(col_layout(), |ui| {
                                                para(ui, t, 14.0, TEXT());
                                                if !d.is_empty() {
                                                    para(ui, d, 12.0, MUTED());
                                                }
                                            });
                                        });
                                        let r = ui.interact(r.response.rect, uid(("list_row", id, t)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                                        if r.hovered() {
                                            ui.painter().rect_stroke(r.rect, 6, Stroke::new(1.0, ACCENT()), egui::StrokeKind::Inside);
                                        }
                                        if r.clicked() {
                                            act = Some(MsgAction::Tap { how: *how, index: 0, title: t.clone(), small: d.clone(), id: id.clone() });
                                            ui.close();
                                        }
                                    }
                                }
                            });
                        });
                    });
                }
            }
        }
        act
    }
}
