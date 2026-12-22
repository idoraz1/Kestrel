//! How people are shown: the name you saved, or else the name they gave themselves with a "~" and
//! their number beside it, as WhatsApp does. And the grey group lines, whose names can be clicked.

use super::*;
use crate::core::Person;
use crate::notice::{self, Part};

impl Person {
    /// "Dana" if you saved them, "~Dana" (their own name) if you didn't, else their number.
    pub fn title(&self) -> String {
        if self.name.is_empty() {
            return if self.phone.is_empty() { tr("Unknown contact").to_string() } else { text::phone_display(&self.phone) };
        }
        // WhatsApp's own "+55∙∙∙∙79" for someone who hides their number isn't a name
        if self.saved || self.name.starts_with('+') { self.name.clone() } else { format!("~{}", self.name) }
    }

    /// Their number, for people you haven't saved, when the title doesn't say it already.
    pub fn number(&self) -> Option<String> {
        (!self.saved && !self.name.is_empty() && !self.phone.is_empty()).then(|| text::phone_display(&self.phone))
    }

    /// Both together, in the order the app is read in: a Hebrew name in English still comes first.
    pub fn line(&self) -> String {
        match self.number() {
            Some(n) => format!("{}\u{2068}{}\u{2069}  {n}\u{2069}", if he() { '\u{2067}' } else { '\u{2066}' }, self.title()),
            None => self.title(),
        }
    }
}

/// The title and number for a chat: people as above, everything else by its name.
pub(super) fn chat_who(core: &Core, jid: &str, name: &str) -> (String, Option<String>) {
    if !(jid.ends_with("@s.whatsapp.net") || jid.ends_with("@lid")) {
        return (name.to_string(), None);
    }
    let p = core.person(jid);
    if p.saved && !name.is_empty() { (name.to_string(), None) } else { (p.title(), p.number()) }
}

/// A title with a muted number after it, cut to fit `w`. The name gives way first.
pub(super) fn who_galleys(p: &Painter, who: &(String, Option<String>), size: f32, color: Color32, w: f32) -> (Arc<Galley>, Option<Arc<Galley>>) {
    let number = who.1.as_ref().map(|n| line_galley(p, n, FontId::proportional((size * 0.8).max(11.5)), MUTED()));
    let left = number.as_ref().map_or(w, |n| (w - n.size().x - 8.0).max(w * 0.35));
    let title = truncated(p, &who.0, FontId::proportional(size), color, left);
    let number = number.filter(|n| title.size().x + 8.0 + n.size().x <= w + 0.5);
    (title, number)
}

/// `who_galleys` as labels, one after the other.
pub(super) fn who_label(ui: &mut egui::Ui, who: &(String, Option<String>), size: f32, color: Color32, w: f32, sense: Sense) -> egui::Response {
    let (title, number) = who_galleys(ui.painter(), who, size, color, w);
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 0.0;
        ui.spacing_mut().item_spacing.x = 8.0;
        hrow(ui, |ui| {
            let mut r = ui.add(egui::Label::new(title).sense(sense));
            if let Some(n) = number {
                r = r.union(ui.add(egui::Label::new(n).sense(sense)));
            }
            r
        })
    })
    .inner
}

/// A stored group line as it's read now: its text, and whose name each piece is.
fn said(core: &Core, text: &str) -> Vec<(String, Option<String>)> {
    let mut mine = core.wa.my_ids();
    if cfg!(debug_assertions) {
        mine.extend(std::env::var("KESTREL_FAKE_ME").map(|n| format!("{n}@s.whatsapp.net")));
    }
    notice::said(text, he(), &|j| mine.iter().any(|m| *m == j || *m == core.canon(j)))
        .into_iter()
        .map(|p| match p {
            Part::Text(t) => (t, None),
            Part::Person(j) => {
                let j = core.canon(&j);
                (core.person(&j).line(), Some(j))
            }
        })
        .collect()
}

/// The same as one string, for the chat list and search results.
pub(super) fn notice_text(core: &Core, text: &str) -> String {
    let line: String = said(core, text).into_iter().map(|(t, who)| if who.is_some() { format!("\u{2068}{t}\u{2069}") } else { t }).collect();
    if he() { format!("\u{200f}{line}") } else { line }
}

impl KestrelApp {
    /// A grey line in the chat ("Dana added Noa"). Every name in it opens that person's menu.
    pub(super) fn notice_line(&mut self, ui: &mut egui::Ui, m: &Message, max_w: f32) -> Option<MsgAction> {
        let mut parts = said(&self.core, &m.text);
        if he() {
            // a Hebrew sentence, also when it starts with an English name
            parts.insert(0, ("\u{200f}".into(), None));
        }
        let rich = rich::marked(ui.painter(), &parts, 12.5, MUTED(), TEXT(), max_w);
        let size = rich.galley.size();
        let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), size.y + 10.0), Sense::hover());
        let pill = Rect::from_center_size(r.center(), size + Vec2::new(24.0, 10.0));
        ui.painter().rect_filled(pill, 8, SURFACE());
        let at = pill.center() - size / 2.0 - rich.galley.rect.min.to_vec2();
        ui.painter().galley(at, rich.galley.clone(), MUTED());
        let mut act = None;
        for (k, jid) in rich.links.iter().enumerate() {
            for (row, spot) in rich.rects(k).into_iter().enumerate() {
                let spot = spot.translate(at.to_vec2());
                let resp = ui.interact(spot, uid(("notice", &m.chat_jid, &m.id, k, row)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                if resp.hovered() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp)) {
                    ui.painter().hline(spot.x_range(), spot.bottom() - 1.0, Stroke::new(1.0, TEXT()));
                }
                menu_of(&resp).show(|ui| {
                    if let Some(a) = self.person_menu(ui, jid, &m.chat_jid) {
                        act = Some(a);
                    }
                });
            }
        }
        act
    }

    /// What you can do with someone whose name or picture you clicked in `chat`.
    pub(super) fn person_menu(&mut self, ui: &mut egui::Ui, jid: &str, chat: &str) -> Option<MsgAction> {
        let who = self.core.person(jid);
        let mut act = None;
        ui.set_min_width(210.0);
        hrow(ui, |ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
            self.avatar_at(ui, r.center(), 17.0, &who.name, jid);
            ui.with_layout(col_layout(), |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.add(egui::Label::new(truncated(ui.painter(), &who.title(), FontId::proportional(14.5), TEXT(), 160.0)));
                if !who.name.is_empty() && !who.phone.is_empty() {
                    label(ui, &text::phone_display(&who.phone), 12.0, MUTED());
                }
            });
        });
        ui.separator();
        // you can only mention someone who's (still) in the group
        let here = chat.ends_with("@g.us") && self.groups.get(chat).is_none_or(|g| g.participants.iter().any(|p| p.jid == jid));
        for (t, a, show) in [
            ("Message", MsgAction::OpenChat(jid.to_string()), true),
            ("Mention", MsgAction::Mention(jid.to_string()), here),
            ("Voice call", MsgAction::Call(jid.to_string(), false), true),
            ("Video call", MsgAction::Call(jid.to_string(), true), true),
        ] {
            if show && btn(ui, tr(t)).clicked() {
                act = Some(a);
            }
        }
        if !who.phone.is_empty() {
            if btn(ui, tr("Copy phone number")).clicked() {
                ui.ctx().copy_text(format!("+{}", who.phone));
            }
            if !who.saved && btn(ui, tr("Add contact")).clicked() {
                act = Some(MsgAction::AddContact(jid.to_string()));
            }
        }
        act
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(name: &str, saved: bool, phone: &str) -> Person {
        Person { name: name.into(), saved, phone: phone.into() }
    }

    #[test]
    fn unsaved_people_show_their_name_and_number() {
        let bare = |s: String| s.replace(['\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}'], "");
        assert_eq!(person("Dana", true, "972501234567").line(), "Dana");
        assert_eq!(bare(person("Dana", false, "972501234567").line()), "~Dana  +972 50-123-4567");
        assert_eq!(bare(person("", false, "972501234567").line()), "+972 50-123-4567");
        assert_eq!(person("", false, "972501234567").number(), None);
        assert_eq!(person("Dana", false, "").line(), "~Dana");
        assert_eq!(person("+55∙∙∙∙79", false, "").line(), "+55∙∙∙∙79");
        assert_eq!(person("Dana", false, "972501234567").plain(), "~Dana (+972501234567)");
        assert_eq!(person("", false, "972501234567").short(), "+972501234567");
    }
}
