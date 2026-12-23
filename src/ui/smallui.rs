//! The small things around typing and reading: suggestions while you type (`:` emoji, `@`
//! people, `/` quick replies), the formatting bar on selected text, the emoji picker, the menu
//! on a person's name, the date that floats while you scroll, clearing a search, dropping files.

use super::*;
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct SmallState {
    /// Height of the message box last frame, so its buttons line up with its last line.
    pub comp_h: f32,
    sel: usize,
    /// The word whose suggestions you closed with Esc.
    off: Option<String>,
    /// Suggestions are showing for this word.
    pub open_for: Option<String>,
    /// Selected text in the message box, and where its formatting bar is.
    fmt: Option<(usize, usize)>,
    fmt_rect: Option<Rect>,
    /// Long messages unfolded with "Read more", by "chat|id".
    pub expanded: HashSet<String>,
    /// Where the messages were scrolled to, and when that last changed.
    pub scrolled: Option<(f32, Instant)>,
    emoji_q: String,
    /// The picker's categories (made once: about 1,400 emoji).
    groups: Option<Vec<(&'static str, &'static str, Vec<&'static emojis::Emoji>)>>,
    go_group: Option<usize>,
    /// The new version you put off from the chat list.
    update_later: Option<String>,
    /// Unread count the window title and taskbar show now.
    pub shown_unread: Option<i64>,
    /// Row picked with the arrow keys in the search results.
    pub list_sel: usize,
    /// Replies suggested for the open chat: which chat, and the texts.
    pub replies: Option<(String, Vec<String>)>,
    /// The message whose quick replies you closed.
    pub no_boxes: Option<String>,
}

#[derive(Clone)]
enum Hint {
    Emoji(&'static emojis::Emoji),
    Person(String, String),
    Quick(crate::desk::QuickReply),
}

/// The selection in a text box, as character positions (start, end).
pub(super) fn selection(ctx: &egui::Context, id: Id) -> Option<(usize, usize)> {
    let r = TextEdit::load_state(ctx, id)?.cursor.char_range()?;
    let (a, b) = (r.primary.index.0, r.secondary.index.0);
    Some((a.min(b), a.max(b)))
}

pub(super) fn select(ctx: &egui::Context, id: Id, a: usize, b: usize) {
    let mut st = TextEdit::load_state(ctx, id).unwrap_or_default();
    st.cursor.set_char_range(Some(egui::text::CCursorRange::two(rich::ccursor(a), rich::ccursor(b))));
    st.store(ctx, id);
}

/// The right-click menu of a text box: cut, copy, paste and select all, after what `first` adds.
/// Call it right after the box is drawn.
pub(super) fn edit_menu(field: &egui::Response, text: &str, first: impl FnOnce(&mut egui::Ui)) {
    let (ctx, id) = (field.ctx.clone(), field.id);
    // the box drops its selection when the right button goes down: put it back
    let key = id.with("selected");
    if ctx.input(|i| i.pointer.button_down(egui::PointerButton::Secondary)) {
        if let Some((a, b)) = ctx.data(|d| d.get_temp::<(usize, usize)>(key)).filter(|(a, b)| a < b && field.hovered()) {
            select(&ctx, id, a, b);
        }
    } else if field.has_focus() {
        let now = selection(&ctx, id).unwrap_or_default(); // not inside data_mut: it takes the same lock
        ctx.data_mut(|d| d.insert_temp(key, now));
    }
    rmenu(field, |ui| {
        ui.set_min_width(200.0);
        first(ui);
        let marked = selection(&ctx, id).is_some_and(|(a, b)| a < b) && !text.is_empty();
        let run = |ui: &mut egui::Ui, name: &str, on: bool, what: egui::ViewportCommand| {
            if on && btn(ui, tr(name)).clicked() {
                field.request_focus();
                ctx.send_viewport_cmd(what);
                ui.close();
            }
        };
        run(ui, "Cut", marked, egui::ViewportCommand::RequestCut);
        run(ui, "Copy", marked, egui::ViewportCommand::RequestCopy);
        run(ui, "Paste", true, egui::ViewportCommand::RequestPaste);
        if !text.is_empty() && btn(ui, tr("Select all")).clicked() {
            field.request_focus();
            select(&ctx, id, 0, text.chars().count());
            ui.close();
        }
    });
}

fn splice(text: &str, a: usize, b: usize, with: &str) -> String {
    let before: String = text.chars().take(a).collect();
    let after: String = text.chars().skip(b).collect();
    format!("{before}{with}{after}")
}

/// Put WhatsApp's marks around a selection, or take them off when they're there. Marks count
/// only right next to the words, so spaces at the edges stay outside. Gives the new selection.
fn toggle_mark(text: &str, a: usize, b: usize, mark: &str) -> (String, usize, usize) {
    let c: Vec<char> = text.chars().collect();
    let (mut a, mut b) = (a.min(c.len()), b.min(c.len()));
    while a < b && c[a].is_whitespace() {
        a += 1;
    }
    while b > a && c[b - 1].is_whitespace() {
        b -= 1;
    }
    let m: Vec<char> = mark.chars().collect();
    let n = m.len();
    let mid: String = c[a..b].iter().collect();
    if a >= n && b + n <= c.len() && c[a - n..a] == m[..] && c[b..b + n] == m[..] {
        return (splice(text, a - n, b + n, &mid), a - n, b - n);
    }
    if b - a >= 2 * n && c[a..a + n] == m[..] && c[b - n..b] == m[..] {
        let mid: String = c[a + n..b - n].iter().collect();
        return (splice(text, a, b, &mid), a, b - 2 * n);
    }
    (splice(text, a, b, &format!("{mark}{mid}{mark}")), a + n, b + n)
}

/// Start every selected line with `- `, `1. ` or `> `, or take that off again.
fn toggle_lines(text: &str, a: usize, b: usize, kind: &str) -> (String, usize, usize) {
    let c: Vec<char> = text.chars().collect();
    let (a, b) = (a.min(c.len()), b.min(c.len()));
    let start = c[..a].iter().rposition(|x| *x == '\n').map_or(0, |i| i + 1);
    let end = c[b..].iter().position(|x| *x == '\n').map_or(c.len(), |i| b + i);
    let block: String = c[start..end].iter().collect();
    let head = |i: usize| if kind == "1. " { format!("{}. ", i + 1) } else { kind.to_string() };
    let all = block.split('\n').enumerate().all(|(i, l)| l.starts_with(&head(i)));
    let new: Vec<String> = block.split('\n').enumerate().map(|(i, l)| if all { l[head(i).len()..].to_string() } else { format!("{}{l}", head(i)) }).collect();
    let new = new.join("\n");
    let len = new.chars().count();
    (splice(text, start, end, &new), start, start + len)
}

/// Where a long message is cut before "Read more" (a byte position), if it's long enough.
pub(super) fn long_cut(text: &str) -> Option<usize> {
    const CHARS: usize = 900;
    const LINES: usize = 18;
    if text.len() <= CHARS && text.bytes().filter(|b| *b == b'\n').count() <= LINES {
        return None;
    }
    let by_lines = text.match_indices('\n').nth(LINES - 1).map(|(i, _)| i);
    let by_chars = text.char_indices().nth(CHARS).map(|(i, _)| i);
    let cut = by_lines.into_iter().chain(by_chars).min()?;
    // not for the sake of a few words, and at a word's end
    if text[cut..].chars().count() < 80 {
        return None;
    }
    Some(text[..cut].rfind(char::is_whitespace).filter(|i| cut - i < 40).unwrap_or(cut))
}

/// The ✕ at the end of a search box that has text in it. Clears it.
pub(super) fn clear_x(ui: &mut egui::Ui, field: &egui::Response, value: &mut String) -> bool {
    if value.is_empty() {
        return false;
    }
    let r = field.rect;
    // at the far end from where the text starts
    let rtl = super::text::field_align(value) == Align::Max;
    let c = Pos2::new(if rtl { r.left() + 17.0 } else { r.right() - 17.0 }, r.center().y);
    let x = ui.interact(Rect::from_center_size(c, Vec2::splat(24.0)), field.id.with("clear"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter().circle_filled(c, 11.0, if x.hovered() { LINE() } else { RAISED() });
    paint_icon(ui.painter(), Icon::Close, Rect::from_center_size(c, Vec2::splat(11.0)), if x.hovered() { TEXT() } else { MUTED() });
    if x.tip(tr("Clear")).clicked() {
        value.clear();
        field.request_focus();
        return true;
    }
    false
}

/// One line of a pop-up list: something in front, the text, and a quieter second text.
fn hint_row(ui: &mut egui::Ui, on: bool, lead: impl FnOnce(&mut egui::Ui, Rect), text: &str, sub: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 38.0), Sense::click());
    if on || resp.hovered() {
        ui.painter().rect_filled(r, 8, HOVER());
    }
    let mx = |x: f32| if he() { r.left() + r.right() - x } else { x };
    lead(ui, Rect::from_center_size(Pos2::new(mx(r.left() + 20.0), r.center().y), Vec2::splat(26.0)));
    let w = r.width() - 54.0;
    let g = truncated(ui.painter(), text, FontId::proportional(14.5), TEXT(), if sub.is_empty() { w } else { w * 0.45 });
    let gw = g.size().x;
    let put = |g: Arc<Galley>, x: f32, c: Color32| {
        let px = if he() { mx(x) - g.size().x } else { x };
        ui.painter().galley(Pos2::new(px, r.center().y - g.size().y / 2.0), g, c);
    };
    put(g, r.left() + 42.0, TEXT());
    if !sub.is_empty() {
        let one: String = sub.split_whitespace().collect::<Vec<_>>().join(" ");
        put(truncated(ui.painter(), &one, FontId::proportional(13.0), MUTED(), w - gw - 14.0), r.left() + 54.0 + gw, MUTED());
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

impl KestrelApp {
    /// Type into the message box where the cursor is (emoji, a call link, a quick reply).
    pub(super) fn insert_in_composer(&mut self, ctx: &egui::Context, s: &str) {
        let id = uid(COMPOSER);
        let n = self.composer.chars().count();
        let (a, b) = selection(ctx, id).unwrap_or((n, n));
        let (a, b) = (a.min(n), b.min(n));
        self.composer = splice(&self.composer, a, b, s);
        let at = a + s.chars().count();
        select(ctx, id, at, at);
        ctx.memory_mut(|m| m.request_focus(id));
    }

    // ------------------------------------------------------------ suggestions while typing

    fn hints(&self, ctx: &egui::Context, id: Id) -> Option<(usize, usize, String, Vec<Hint>)> {
        let c: Vec<char> = self.composer.chars().collect();
        let end = selection(ctx, id).map_or(c.len(), |s| s.1).min(c.len());
        let start = c[..end].iter().rposition(|x| x.is_whitespace()).map_or(0, |i| i + 1);
        let word: String = c[start..end].iter().collect();
        let rest = word.chars().skip(1).collect::<String>();
        let list: Vec<Hint> = match word.chars().next()? {
            // the first word only: a "/" inside a sentence is just a slash
            '/' if start == 0 && self.editing.is_none() => crate::desk::matching(&self.core.desk.get().quick, &rest).into_iter().take(8).map(Hint::Quick).collect(),
            ':' if rest.chars().count() >= 2 && rest.chars().all(|c| c.is_alphanumeric() || c == '_') => crate::emoji::search(&rest, 7).into_iter().map(Hint::Emoji).collect(),
            '@' => {
                let jid = self.selected.as_deref().filter(|j| j.ends_with("@g.us"))?;
                let q = rest.to_lowercase();
                self.groups.get(jid)?.participants.iter().filter(|p| p.name != "You" && p.name.to_lowercase().split_whitespace().any(|w| w.starts_with(&q)) || (p.name != "You" && p.name.to_lowercase().starts_with(&q))).take(8).map(|p| Hint::Person(p.name.clone(), p.jid.clone())).collect()
            }
            _ => return None,
        };
        (!list.is_empty()).then_some((start, end, word, list))
    }

    /// Suggestions for the word being typed. Up and Down choose, Enter or Tab takes, Esc closes.
    pub(super) fn composer_hints(&mut self, ui: &mut egui::Ui, id: Id, focused: bool, above: Rect) {
        let found = if focused { self.hints(ui.ctx(), id) } else { None };
        let Some((start, end, word, list)) = found.filter(|f| self.small.off.as_ref() != Some(&f.2)) else {
            self.small.open_for = None;
            return;
        };
        if self.small.open_for.as_ref() != Some(&word) {
            self.small.open_for = Some(word.clone());
            self.small.sel = 0;
            self.small.off = None;
        }
        let n = list.len();
        let mut take = None;
        ui.input_mut(|i| {
            if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                self.small.sel = (self.small.sel + 1) % n;
            }
            if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                self.small.sel = (self.small.sel + n - 1) % n;
            }
            if i.consume_key(Modifiers::NONE, Key::Enter) || i.consume_key(Modifiers::NONE, Key::Tab) {
                take = Some(self.small.sel.min(n - 1));
            }
        });
        let sel = self.small.sel.min(n - 1);
        let (pivot, at) = if he() { (Align2::RIGHT_BOTTOM, above.right_top()) } else { (Align2::LEFT_BOTTOM, above.left_top()) };
        egui::Area::new(uid("composer_hints")).order(egui::Order::Foreground).pivot(pivot).fixed_pos(at - Vec2::new(0.0, 8.0)).show(ui.ctx(), |ui| {
            Frame::new().fill(SURFACE()).stroke(Stroke::new(1.0, LINE())).corner_radius(12).inner_margin(Margin::same(6)).show(ui, |ui| {
                ui.set_width(above.width().clamp(260.0, 460.0));
                ui.spacing_mut().item_spacing.y = 1.0;
                for (i, h) in list.iter().enumerate() {
                    let resp = match h {
                        Hint::Emoji(e) => hint_row(
                            ui,
                            i == sel,
                            |ui, r| {
                                let g = line_galley(ui.painter(), e.as_str(), FontId::proportional(20.0), TEXT());
                                ui.painter().galley(r.center() - g.size() / 2.0, g, TEXT());
                            },
                            &format!(":{}", e.shortcode().unwrap_or(e.name())),
                            "",
                        ),
                        Hint::Person(name, jid) => hint_row(ui, i == sel, |ui, r| self.avatar_at(ui, r.center(), 13.0, name, jid), name, ""),
                        Hint::Quick(q) => hint_row(ui, i == sel, |ui, r| paint_icon(ui.painter(), if q.file.is_empty() { Icon::Bolt } else { Icon::Clip }, r.shrink(5.0), ACCENT()), &format!("/{}", q.shortcut), &q.text),
                    };
                    if resp.clicked() {
                        take = Some(i);
                    }
                }
            });
        });
        let Some(h) = take.and_then(|i| list.get(i).cloned()) else { return };
        let put = match h {
            Hint::Emoji(e) => e.as_str().to_string(),
            Hint::Person(name, jid) => {
                let t = format!("@{name} ");
                self.mentions.push((name, jid));
                t
            }
            Hint::Quick(q) => {
                self.use_quick(&q);
                self.small.open_for = None;
                let n = self.composer.chars().count();
                select(ui.ctx(), id, n, n);
                ui.memory_mut(|m| m.request_focus(id));
                return;
            }
        };
        self.composer = splice(&self.composer, start, end, &put);
        let at = start + put.chars().count();
        select(ui.ctx(), id, at, at);
        ui.memory_mut(|m| m.request_focus(id));
        self.small.open_for = None;
    }

    /// Esc closed the suggestions; they come back with the next letter.
    pub(super) fn close_hints(&mut self) -> bool {
        self.small.off = self.small.open_for.take();
        self.small.off.is_some()
    }

    /// Put a quick reply in the message box, with its file (if it has one) ready to send.
    pub(super) fn use_quick(&mut self, q: &crate::desk::QuickReply) {
        let jid = self.selected.clone().unwrap_or_default();
        let text = crate::desk::fill(&q.text, &self.core, &jid);
        if !q.file.is_empty() {
            let p = std::path::PathBuf::from(&q.file);
            if p.exists() {
                self.composer = text;
                self.add_files_to_send(vec![p]);
                return;
            }
            self.toast = Some((tr("That quick reply's file is gone. Only the text was added.").to_string(), DANGER, Instant::now()));
        }
        self.composer = text;
    }

    // ------------------------------------------------------------ formatting

    /// Bold, italic and lists, over the text you selected (like WhatsApp).
    pub(super) fn format_bar(&mut self, ui: &mut egui::Ui, id: Id, focused: bool, above: Rect) {
        let over = self.small.fmt_rect.is_some_and(|r| ui.input(|i| i.pointer.interact_pos().is_some_and(|p| r.contains(p))));
        if focused {
            self.small.fmt = selection(ui.ctx(), id).filter(|(a, b)| a != b);
        } else if !over {
            self.small.fmt = None;
        }
        let Some((a, b)) = self.small.fmt.filter(|_| self.small.open_for.is_none()) else {
            self.small.fmt_rect = None;
            return;
        };
        const B: [(Icon, &str, &str); 8] = [
            (Icon::Bold, "Bold   (Ctrl+B)", "*"),
            (Icon::Italic, "Italic   (Ctrl+I)", "_"),
            (Icon::Strike, "Strikethrough   (Ctrl+Shift+X)", "~"),
            (Icon::Code, "Code", "`"),
            (Icon::Text, "Fixed width   (Ctrl+Shift+M)", "```"),
            (Icon::List, "Bulleted list", "- "),
            (Icon::ListNum, "Numbered list", "1. "),
            (Icon::Quote, "Quote", "> "),
        ];
        let mut hit = None;
        let at = above.center_top() - Vec2::new(0.0, 6.0);
        let shown = egui::Area::new(uid("format_bar")).order(egui::Order::Foreground).pivot(Align2::CENTER_BOTTOM).fixed_pos(at).show(ui.ctx(), |ui| {
            Frame::new().fill(SURFACE()).stroke(Stroke::new(1.0, LINE())).corner_radius(20).inner_margin(Margin::symmetric(8, 3)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (icon, tip, mark) in B {
                        if icon_button(ui, icon, tr(tip)).clicked() {
                            hit = Some(mark);
                        }
                    }
                });
            });
        });
        self.small.fmt_rect = Some(shown.response.rect.expand(4.0));
        if let Some(m) = hit {
            self.format_selection(ui.ctx(), id, a, b, m);
        }
    }

    pub(super) fn format_selection(&mut self, ctx: &egui::Context, id: Id, a: usize, b: usize, mark: &str) {
        let (t, a, b) = if mark.ends_with(' ') { toggle_lines(&self.composer, a, b, mark) } else { toggle_mark(&self.composer, a, b, mark) };
        self.composer = t;
        select(ctx, id, a, b);
        self.small.fmt = Some((a, b));
        ctx.memory_mut(|m| m.request_focus(id));
    }

    // ------------------------------------------------------------ emoji

    /// Search, the ones you use, and every category. Gives the emoji you clicked.
    pub(super) fn emoji_grid(&mut self, ui: &mut egui::Ui, height: f32) -> Option<&'static str> {
        let mut pick = None;
        let r = super::extra::search_field(ui, &mut self.small.emoji_q, tr("Search emoji"));
        if ui.memory(|m| m.focused().is_none()) {
            r.request_focus();
        }
        let q = self.small.emoji_q.trim().to_string();
        let groups = self.small.groups.take().unwrap_or_else(crate::emoji::groups);
        ui.add_space(4.0);
        if q.is_empty() {
            hrow(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (i, (name, icon, _)) in groups.iter().enumerate() {
                    if emoji_cell(ui, icon, 17.0, 36.0).tip(tr(name)).clicked() {
                        self.small.go_group = Some(i);
                    }
                }
            });
        }
        let cell = |ui: &mut egui::Ui, list: &[&'static str], pick: &mut Option<&'static str>| {
            let cols = ((ui.available_width() / 36.0).floor() as usize).max(1);
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            for row in list.chunks(cols) {
                // rows out of sight only take their place
                let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::hover());
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                for (i, e) in row.iter().enumerate() {
                    let x = if he() { rect.right() - 36.0 * (i as f32 + 0.5) } else { rect.left() + 36.0 * (i as f32 + 0.5) };
                    let r = Rect::from_center_size(Pos2::new(x, rect.center().y), Vec2::splat(36.0));
                    let resp = ui.interact(r, ui.scope_id().with((rect.top() as i32, *e)), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(r.shrink(1.0), 8, HOVER());
                    }
                    let g = line_galley(ui.painter(), e, FontId::proportional(21.0), TEXT());
                    ui.painter().galley(r.center() - g.size() / 2.0, g, TEXT());
                    let name = crate::emoji::get(e).map_or("", |x| x.name());
                    if resp.tip(name).clicked() {
                        *pick = Some(*e);
                    }
                }
            }
        };
        let recent: Vec<&'static str> = self.core.cfg().recent_emoji.iter().filter_map(|e| crate::emoji::get(e)).map(|e| e.as_str()).take(27).collect();
        ScrollArea::vertical().id_salt("emoji_grid").max_height(height).min_scrolled_height(height).auto_shrink([false, false]).show(ui, |ui| {
            if !q.is_empty() {
                let hits: Vec<&'static str> = crate::emoji::search(&q, 90).into_iter().map(|e| e.as_str()).collect();
                if hits.is_empty() {
                    ui.add_space(24.0);
                    ui.vertical_centered(|ui| label(ui, tr("No emoji found"), 13.5, MUTED()));
                }
                cell(ui, &hits, &mut pick);
                return;
            }
            if !recent.is_empty() {
                hrow(ui, |ui| label(ui, tr("Recent"), 12.5, MUTED()));
                cell(ui, &recent, &mut pick);
            }
            for (i, (name, _, list)) in groups.iter().enumerate() {
                ui.add_space(6.0);
                let head = hrow(ui, |ui| label(ui, tr(name), 12.5, MUTED()));
                if self.small.go_group == Some(i) {
                    head.scroll_to_me(Some(Align::Min));
                    self.small.go_group = None;
                }
                let list: Vec<&'static str> = list.iter().map(|e| e.as_str()).collect();
                cell(ui, &list, &mut pick);
            }
        });
        self.small.groups = Some(groups);
        if let Some(e) = pick {
            self.core.update_config(|c| {
                c.recent_emoji.retain(|x| x != e);
                c.recent_emoji.insert(0, e.to_string());
                c.recent_emoji.truncate(36);
            });
        }
        pick
    }

    /// The six quick reactions and "+" for any emoji.
    pub(super) fn reaction_picker(&mut self, ui: &mut egui::Ui) -> Option<&'static str> {
        let id = ui.scope_id().with("all_emoji");
        let all = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        let mut pick = None;
        if all {
            ui.set_width(330.0);
            pick = self.emoji_grid(ui, 250.0);
        } else {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for e in QUICK_REACTIONS {
                    if emoji_cell(ui, e, 21.0, 36.0).clicked() {
                        pick = Some(e);
                    }
                }
                if icon_button(ui, Icon::Plus, tr("Any emoji")).clicked() {
                    self.small.emoji_q.clear();
                    ui.data_mut(|d| d.insert_temp(id, true));
                }
            });
        }
        if pick.is_some() {
            ui.data_mut(|d| d.insert_temp(id, false));
            ui.close();
        }
        pick
    }

    // ------------------------------------------------------------ people and scrolling

    /// The day of the messages at the top, floating over them while you scroll.
    pub(super) fn floating_day(&mut self, ui: &egui::Ui, area: Rect, offset: f32, top_ts: Option<i64>, at_bottom: bool) {
        match self.small.scrolled {
            Some((o, _)) if (o - offset).abs() < 0.5 => {}
            // opening a chat isn't scrolling
            None => self.small.scrolled = Some((offset, Instant::now() - Duration::from_secs(60))),
            _ => self.small.scrolled = Some((offset, Instant::now())),
        }
        let (Some(ts), Some((_, at))) = (top_ts, self.small.scrolled) else { return };
        let still = at.elapsed().as_secs_f32();
        if still > 1.8 || at_bottom {
            return;
        }
        let k = ((1.8 - still) / 0.3).clamp(0.0, 1.0);
        day_pill(ui, Pos2::new(area.center().x, area.top() + 22.0), &day_label(ts), k);
        ui.ctx().request_repaint_after(Duration::from_millis(if k < 1.0 { 33 } else { 200 }));
    }

    /// Files held over the window: say where they will go.
    pub(super) fn drop_overlay(&self, ui: &egui::Ui, area: Rect, name: &str) {
        if ui.ctx().input(|i| i.raw.hovered_files.is_empty()) {
            return;
        }
        let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, uid("drop")));
        p.rect_filled(area, 0, SURFACE().gamma_multiply(0.94));
        p.rect_stroke(area.shrink(16.0), 16, Stroke::new(2.0, ACCENT()), egui::StrokeKind::Inside);
        paint_icon(&p, Icon::Download, Rect::from_center_size(area.center() - Vec2::new(0.0, 34.0), Vec2::splat(44.0)), ACCENT());
        let g = line_galley(&p, &format!("{} {name}", tr("Drop files here to send to")), FontId::proportional(17.0), TEXT());
        p.galley(area.center() - Vec2::new(g.size().x / 2.0, -10.0), g, TEXT());
    }

    /// "Kestrel 1.2.0 is ready" above the chats, until you restart or put it off.
    pub(super) fn update_bar(&mut self, ui: &mut egui::Ui) {
        let s = crate::update::state();
        let Some(v) = s.news() else { return };
        if self.solo.is_some() || self.small.update_later.as_deref() == Some(v) {
            return;
        }
        let ready = matches!(s, crate::update::State::Ready { .. });
        let (mut go, mut later) = (false, false);
        Frame::new().fill(RAISED()).inner_margin(Margin::symmetric(14, 7)).show(ui, |ui| {
            // the buttons first, so a long text can't run under them
            farrow(ui, |ui| {
                later = icon_button(ui, Icon::Close, tr("Later")).clicked();
                go = primary_button(ui, tr(if ready { "Restart" } else { "See" })).clicked();
                ui.add_space(6.0);
                let text = tr(if ready { "Kestrel {v} is ready" } else { "Kestrel {v} is out" }).replace("{v}", v);
                hrow(ui, |ui| ui.add(egui::Label::new(truncated(ui.painter(), &text, FontId::proportional(13.5), TEXT(), ui.available_width()))));
            });
        });
        if later {
            self.small.update_later = Some(v.to_string());
        } else if go && ready {
            self.install_update(ui.ctx());
        } else if go {
            ui.ctx().open_url(egui::OpenUrl::new_tab(crate::update::release_url(v)));
        }
    }

    pub(super) fn install_update(&mut self, ctx: &egui::Context) {
        if let Err(e) = crate::update::install(&self.core) {
            self.toast = Some((i18n::tr_any(&e.to_string()), DANGER, Instant::now()));
        }
        ctx.request_repaint();
    }

    /// Settings › Help.
    pub(super) fn help_page(&mut self, ui: &mut egui::Ui, cfg: &crate::core::Config) {
        use crate::update::{self, State};
        let open = |ui: &egui::Ui, url: String| ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        card(ui, |ui| {
            ui.with_layout(col_layout(), |ui| {
                label(ui, &format!("Kestrel {}", update::VERSION), 16.0, TEXT());
                para(ui, tr("A native WhatsApp client with an API for AI agents. Your messages are stored only on this computer."), 13.0, MUTED());
                para(ui, tr("Free and open source. Not made by or connected to WhatsApp."), 13.0, MUTED());
            });
        });
        ui.add_space(24.0);
        section_title(ui, tr("Updates"));
        card(ui, |ui| {
            ui.with_layout(col_layout(), |ui| {
                let s = update::state();
                let text = match &s {
                    State::Idle => tr("Kestrel looks for new versions by itself.").to_string(),
                    State::Checking => tr("Looking for a new version…").to_string(),
                    State::Latest => tr("You have the latest version.").to_string(),
                    State::Downloading { version, percent } => tr("Getting Kestrel {v}: {p}%").replace("{v}", version).replace("{p}", &percent.to_string()),
                    State::Ready { version, .. } => tr("Kestrel {v} is ready").replace("{v}", version),
                    State::Available { version } => tr("Kestrel {v} is out").replace("{v}", version),
                    State::Failed(_) => tr("Couldn't look for updates. Are you online?").to_string(),
                };
                let text = if s == State::Idle && !cfg.auto_update { tr("Automatic updates are off.").to_string() } else { text };
                label(ui, &text, 14.0, TEXT());
                ui.add_space(4.0);
                hrow(ui, |ui| match &s {
                    State::Checking | State::Downloading { .. } => {
                        ui.add(egui::Spinner::new().size(18.0).color(ACCENT()));
                    }
                    State::Ready { version, .. } => {
                        if primary_button(ui, tr("Restart and update")).clicked() {
                            self.install_update(ui.ctx());
                        }
                        if btn(ui, tr("What's new")).clicked() {
                            open(ui, update::release_url(version));
                        }
                    }
                    State::Available { version } => {
                        if primary_button(ui, tr("Open the download page")).clicked() {
                            open(ui, update::release_url(version));
                        }
                    }
                    _ => {
                        if btn(ui, tr("Check for updates")).clicked() {
                            let core = self.core.clone();
                            self.core.rt.spawn(async move { update::check(&core, true).await });
                        }
                    }
                });
                ui.add_space(6.0);
                let mut on = cfg.auto_update;
                if toggle_row(ui, tr("Get updates automatically"), &mut on) {
                    self.core.update_config(|c| c.auto_update = on);
                }
                para(ui, tr("Kestrel asks GitHub for new versions and downloads them. They install only when you click Restart."), 12.5, MUTED());
            });
        });
        ui.add_space(24.0);
        section_title(ui, tr("Something wrong or missing?"));
        card(ui, |ui| {
            ui.with_layout(col_layout(), |ui| {
                hrow(ui, |ui| {
                    if btn(ui, tr("Report a bug")).clicked() {
                        open(ui, update::issue_url(true));
                    }
                    if btn(ui, tr("Suggest a feature")).clicked() {
                        open(ui, update::issue_url(false));
                    }
                });
                para(ui, tr("Opens GitHub in your browser. Everyone can read what you write there, so leave out names, numbers and messages."), 12.5, MUTED());
            });
        });
        ui.add_space(24.0);
        section_title(ui, tr("Support Kestrel"));
        card(ui, |ui| {
            ui.with_layout(col_layout(), |ui| {
                para(ui, tr("Kestrel is free. If it helps you, you can buy its maker a coffee."), 13.0, MUTED());
                hrow(ui, |ui| {
                    if primary_button(ui, tr("Buy me a coffee")).clicked() {
                        open(ui, update::SUPPORT.to_string());
                    }
                    if btn(ui, tr("Source code")).clicked() {
                        open(ui, update::REPO.to_string());
                    }
                });
            });
        });
        ui.add_space(24.0);
        section_title(ui, tr("Files"));
        card(ui, |ui| {
            hrow(ui, |ui| {
                if btn(ui, tr("Open data folder")).clicked() {
                    open_with_system(&self.core.data_dir);
                }
                // Setup and the zip bring it along; a build from source doesn't have it
                let notices = std::env::current_exe().map(|e| e.with_file_name("THIRD-PARTY-NOTICES.txt")).unwrap_or_default();
                if notices.exists() && btn(ui, tr("Open-source licences")).clicked() {
                    open_with_system(&notices);
                }
            });
        });
    }

    /// Unread count in the window's title, on its taskbar button and beside the clock.
    pub(super) fn shell_tick(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use std::sync::atomic::Ordering;
        let shot = cfg!(debug_assertions) && std::env::var_os("KESTREL_SHOT").is_some();
        crate::shell::window(ctx);
        if crate::shell::SHOW.swap(false, Ordering::Relaxed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            // (a test's window, off the screen, must not take the keyboard)
            if !shot {
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        }
        if shot {
            return;
        }
        let cfg = self.core.cfg();
        crate::shell::tray(cfg.tray, [tr("Open Kestrel"), tr("Quit")]);
        let n = self.total_unread.max(0);
        if self.small.shown_unread != Some(n) {
            self.small.shown_unread = Some(n);
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(if n > 0 { format!("({n}) Kestrel") } else { "Kestrel".into() }));
            if let Ok(RawWindowHandle::Win32(h)) = frame.window_handle().map(|h| h.as_raw()) {
                crate::shell::set_badge(h.hwnd.get(), n as u32, &format!("{n} {}", tr("unread")));
            }
            crate::shell::set_unread(n as u32);
        }
        if crate::shell::QUIT.swap(false, Ordering::Relaxed) {
            self.quitting = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        // Closing the window leaves Kestrel beside the clock when you asked for that.
        if ctx.input(|i| i.viewport().close_requested()) && cfg.tray && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
    }
}

/// An emoji you can click.
fn emoji_cell(ui: &mut egui::Ui, e: &str, size: f32, side: f32) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r.shrink(1.0), 8, HOVER());
    }
    let g = line_galley(ui.painter(), e, FontId::proportional(size), TEXT());
    ui.painter().galley(r.center() - g.size() / 2.0, g, TEXT());
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The rounded date label between and over messages.
pub(super) fn day_pill(ui: &egui::Ui, at: Pos2, text: &str, k: f32) {
    let g = line_galley(ui.painter(), text, FontId::proportional(12.5), MUTED());
    let r = Rect::from_center_size(at, g.size() + Vec2::new(24.0, 10.0));
    ui.painter().rect_filled(r, 8, SURFACE().gamma_multiply(k));
    ui.painter().rect_stroke(r, 8, Stroke::new(1.0, LINE().gamma_multiply(k * 0.6)), egui::StrokeKind::Inside);
    ui.painter().add(egui::epaint::TextShape::new(r.center() - g.size() / 2.0, g, MUTED()).with_opacity_factor(k));
}

/// The whole last message of a chat, while the mouse rests on its line in the list. Nothing is
/// marked as read: it's only what's already on this computer.
pub(super) fn peek(ui: &egui::Ui, core: &Arc<Core>, media: &mut MediaCache, row: &egui::Response, c: &Chat, draft: Option<&str>) {
    let r = row.rect;
    if !row.hovered() || c.last_preview.is_empty() && draft.is_none() {
        return;
    }
    // where `chat_row` writes it: past the picture, on the second line
    let (near, far) = (78.0, 20.0 + ROW_ARROW);
    let (a, b) = if he() { (r.left() + far, r.right() - near) } else { (r.left() + near, r.right() - far) };
    let line = Rect::from_x_y_ranges(a..=b, r.top() + 35.0..=r.bottom() - 3.0);
    let tip = ui.interact(line, row.id.with("peek"), Sense::hover());
    let mut t = egui::Tooltip::for_enabled(&tip);
    if he() {
        // under the end the text starts from
        t.popup = t.popup.align(egui::RectAlign::BOTTOM_END);
    }
    t.show(|ui| {
        // as wide as what's in it, so everything is made before anything is placed
        let (who, picture, texts) = peek_parts(ui, core, media, c, draft);
        let who_w = who.as_ref().map_or(0.0, |(t, n)| t.size().x + n.as_ref().map_or(0.0, |n| n.size().x + 8.0));
        let w = texts.iter().map(|g| g.size().x).fold(who_w, f32::max).max(picture.as_ref().map_or(0.0, |p| p.1.x));
        ui.set_width(w.ceil() + 1.0);
        ui.with_layout(col_layout(), |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 4.0);
            ui.spacing_mut().interact_size.y = 0.0;
            if let Some((title, number)) = who {
                hrow(ui, |ui| {
                    ui.add(egui::Label::new(title));
                    if let Some(n) = number {
                        ui.add(egui::Label::new(n));
                    }
                });
            }
            if let Some((t, size)) = &picture {
                ui.add(egui::Image::new((t.id(), *size)).corner_radius(8));
            }
            for g in texts {
                ui.add(egui::Label::new(g));
            }
        });
    });
}

type Who = (Arc<Galley>, Option<Arc<Galley>>);

/// What `peek` shows: who wrote it, its picture, and the lines under it.
fn peek_parts(ui: &egui::Ui, core: &Arc<Core>, media: &mut MediaCache, c: &Chat, draft: Option<&str>) -> (Option<Who>, Option<(egui::TextureHandle, Vec2)>, Vec<Arc<Galley>>) {
    const W: f32 = 330.0;
    let p = ui.painter();
    let plain = |s: &str, size: f32, color: Color32| rtl_galley(p, s, FontId::proportional(size), color, W, false);
    let one = |s: &str| Some((gal(ui, s, 12.5, ACCENT()), None));
    if let Some(d) = draft {
        return (one(tr("Draft:")), None, vec![plain(&shorten(d), 14.0, TEXT())]);
    }
    let Some(m) = core.store.messages(&c.jid, 1, None).ok().and_then(|mut v| v.pop()) else {
        return (None, None, vec![plain(&c.last_preview, 14.0, TEXT())]);
    };
    let when = gal(ui, &full_time(m.ts), 11.0, MUTED());
    if m.kind == "system" {
        return (None, None, vec![plain(&super::people::notice_text(core, &m.text), 13.5, TEXT()), when]);
    }
    let who = if m.from_me {
        one(tr("You"))
    } else if m.chat_jid.ends_with("@g.us") {
        let by = core.person(&m.sender);
        Some(who_galleys(p, &(by.title(), by.number()), 12.5, color_for(&m.sender), W))
    } else {
        None
    };
    if m.deleted {
        return (who, None, vec![plain(tr("This message was deleted"), 14.0, MUTED()), when]);
    }
    let info = media_info(&m);
    let mut picture = None;
    if matches!(info.kind, MediaKind::Image | MediaKind::Video | MediaKind::Gif) && !matches!(special(&m), Special::ViewOnce) {
        // `full` would download a missing file, and resting the mouse here must not
        let whole = info.kind == MediaKind::Image && !m.media_path.is_empty() && std::path::Path::new(&m.media_path).exists();
        let mut tex = if whole { ready(media.full(ui.ctx(), core, &m)) } else { None };
        if tex.is_none() {
            tex = ready(media.thumb(ui.ctx(), &m, info.thumb.clone()));
        }
        picture = tex.map(|t| {
            let size = t.resolution_vec2();
            let k = (300.0 / size.x.max(1.0)).min(220.0 / size.y.max(1.0));
            (t, size * k)
        });
    }
    let text = if info.kind == MediaKind::None { &m.text } else { &info.caption };
    let mut lines = Vec::new();
    if !text.trim().is_empty() {
        lines.push(rich::rich_galley(p, &mention_names(core, &shorten(text)), 14.0, TEXT(), Color32::from_rgb(0x53, 0xBD, 0xEB), W).galley);
    } else if picture.is_none() {
        // a voice message, a file, a poll: as the list calls it
        lines.push(plain(if m.text.is_empty() { &c.last_preview } else { &m.text }, 14.0, TEXT()));
    }
    lines.push(when);
    (who, picture, lines)
}

fn ready(t: Option<&Tex>) -> Option<egui::TextureHandle> {
    match t {
        Some(Tex::Ready(t)) => Some(t.clone()),
        _ => None,
    }
}

/// A very long message would fill the screen: its start, up to a word.
fn shorten(text: &str) -> String {
    const MOST: usize = 700;
    const LINES: usize = 14;
    let lines: Vec<&str> = text.trim().lines().collect();
    let cut = lines[..lines.len().min(LINES)].join("\n");
    let mut out: String = cut.chars().take(MOST).collect();
    if out.len() == cut.len() && lines.len() <= LINES {
        return out;
    }
    if out.len() < cut.len() {
        if let Some(i) = out.rfind(char::is_whitespace).filter(|i| *i > out.len() / 2) {
            out.truncate(i);
        }
    }
    format!("{}…", out.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_long_message_is_shortened() {
        assert_eq!(shorten(" שלום \r\nmore "), "שלום \nmore");
        let many = vec!["line"; 20].join("\n");
        assert_eq!(shorten(&many), format!("{}…", vec!["line"; 14].join("\n")));
        let long = "מילה ".repeat(400);
        let s = shorten(&long);
        assert!(s.ends_with("מילה…") && s.chars().count() <= 701);
        // no spaces to cut at: still cut, and never in the middle of a letter
        assert_eq!(shorten(&"ש".repeat(900)).chars().count(), 701);
    }

    #[test]
    fn marks_go_on_and_come_off() {
        // spaces at the edges stay outside, or WhatsApp shows the stars themselves
        assert_eq!(toggle_mark("say hello now", 3, 10, "*"), ("say *hello* now".into(), 5, 10));
        assert_eq!(toggle_mark("say *hello* now", 5, 10, "*"), ("say hello now".into(), 4, 9));
        assert_eq!(toggle_mark("say *hello* now", 4, 11, "*"), ("say hello now".into(), 4, 9));
        assert_eq!(toggle_mark("שלום לכולם", 0, 4, "_").0, "_שלום_ לכולם");
        assert_eq!(toggle_lines("a\nb\nc", 2, 5, "1. ").0, "a\n1. b\n2. c");
        assert_eq!(toggle_lines("- a\n- b", 0, 7, "- "), ("a\nb".into(), 0, 3));
    }

    #[test]
    fn only_really_long_messages_fold() {
        assert_eq!(long_cut("short"), None);
        assert_eq!(long_cut(&"word ".repeat(185)), None, "a few words over isn't worth a click");
        let t = "word ".repeat(400);
        let cut = long_cut(&t).unwrap();
        assert!(cut <= 900 && t.is_char_boundary(cut) && t[..cut].ends_with("word"));
        let he = "שלום ".repeat(400);
        assert!(he.is_char_boundary(long_cut(&he).unwrap()));
        let lines = "line of text here\n".repeat(40);
        assert_eq!(lines[..long_cut(&lines).unwrap()].lines().count(), 18);
    }
}
