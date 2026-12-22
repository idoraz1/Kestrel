//! A text box in which Hebrew and Arabic can be written and edited.
//!
//! egui's `TextEdit` takes the typing, undo, copy and paste. It thinks the first character of a
//! line is the leftmost one, though, so in right-to-left text its caret, clicks, selection and
//! arrow keys are all mirrored. Here the text is laid out in screen order and painted by us, and
//! `TextEdit` gets a stand-in galley: no pixels, the characters in reading order, each placed
//! where the caret before it belongs. Clicks, up/down and left/right are worked out here.

use std::cell::RefCell;
use std::sync::Arc;

use egui::text::{CCursor, CCursorRange, LayoutJob};
use egui::{Align, Color32, Event, FontId, Galley, Id, Key, Painter, Pos2, Rect, TextEdit, Vec2};

use super::text::{base_level, field_align, has_rtl, push_section, screen_order, starts_rtl};
use super::TEXT;

/// One letter (with its marks) as it stands on the screen.
struct Cell {
    /// The first of its characters, counted from the start of the line in reading order.
    at: usize,
    len: usize,
    left: f32,
    right: f32,
    rtl: bool,
}

struct Line {
    /// The first character of the line in the whole text.
    start: usize,
    len: usize,
    top: f32,
    bottom: f32,
    /// From left to right.
    cells: Vec<Cell>,
    /// Where the caret stands before each character, and after the last one.
    carets: Vec<f32>,
    /// A character of the text (a line break or a space) ends this line.
    eats: bool,
    rtl: bool,
}

struct Laid {
    /// What's painted.
    shown: Arc<Galley>,
    /// What `TextEdit` works with.
    stand_in: Arc<Galley>,
    lines: Vec<Line>,
}

/// Lines that fit `max_w`, and whether a space of the text was taken out at the end of each.
/// Every other character stays, however many spaces there are.
fn wrap(p: &Painter, para: &str, font: &FontId, max_w: f32) -> Vec<(String, bool)> {
    // spaces at the end of a line may hang over the edge
    let fits = |s: &str| p.layout_no_wrap(s.trim_end_matches(' ').to_string(), font.clone(), Color32::WHITE).size().x <= max_w;
    if !max_w.is_finite() || fits(para) {
        return vec![(para.to_string(), false)];
    }
    let mut lines = Vec::new();
    let mut cur: Option<String> = None;
    for word in para.split(' ') {
        let with = cur.as_ref().map(|c| format!("{c} {word}"));
        let mut line = match with {
            Some(w) if fits(&w) => w,
            Some(_) => {
                lines.push((cur.take().unwrap_or_default(), true));
                word.to_string()
            }
            None => word.to_string(),
        };
        // a word longer than a whole line is broken where it fits
        while line.chars().count() > 1 && !fits(&line) {
            let chars: Vec<char> = line.chars().collect();
            let (mut lo, mut hi) = (1usize, chars.len() - 1);
            while lo < hi {
                let mid = (lo + hi).div_ceil(2);
                if fits(&chars[..mid].iter().collect::<String>()) {
                    lo = mid;
                } else {
                    hi = mid - 1;
                }
            }
            lines.push((chars[..lo].iter().collect(), false));
            line = chars[lo..].iter().collect();
        }
        cur = Some(line);
    }
    lines.push((cur.unwrap_or_default(), false));
    lines
}

impl Laid {
    fn new(p: &Painter, text: &str, font: &FontId, color: Color32, max_w: f32) -> Option<Laid> {
        let mut job = LayoutJob { keep_trailing_whitespace: true, ..Default::default() };
        // the letters of every line in screen order: (first character, how many, right to left)
        let mut plan: Vec<(Vec<(usize, usize, bool)>, bool, bool)> = Vec::new();
        let paras: Vec<&str> = text.split('\n').collect();
        for (k, para) in paras.iter().enumerate() {
            let base = base_level(para);
            let lines = wrap(p, para, font, max_w);
            let last = lines.len() - 1;
            for (j, (line, at_space)) in lines.into_iter().enumerate() {
                if !plan.is_empty() {
                    push_section(&mut job, "\n", font, color);
                }
                let (mut letters, mut ltr) = (Vec::new(), String::new());
                for (at, letter, rtl) in screen_order(&line, base) {
                    letters.push((at, letter.chars().count(), rtl));
                    // egui misplaces right-to-left runs of more than one letter: one at a time
                    if letter.chars().next().is_some_and(super::text::is_rtl_char) {
                        push_section(&mut job, &std::mem::take(&mut ltr), font, color);
                        push_section(&mut job, &letter, font, color);
                    } else {
                        ltr.push_str(&letter);
                    }
                }
                push_section(&mut job, &ltr, font, color);
                plan.push((letters, at_space || (j == last && k + 1 < paras.len()), base.is_rtl()));
            }
        }
        if starts_rtl(text) && max_w.is_finite() {
            job.halign = Align::RIGHT;
        }
        let shown = p.layout_job(job);
        if shown.rows.len() != plan.len() {
            return None;
        }
        let chars: Vec<char> = text.chars().collect();
        let mut stand_in = (*shown).clone();
        let mut lines = Vec::with_capacity(plan.len());
        let mut start = 0;
        for (row, (letters, eats, rtl)) in stand_in.rows.iter_mut().zip(plan) {
            let len: usize = letters.iter().map(|l| l.1).sum();
            if row.glyphs.len() != len {
                return None;
            }
            let x = row.pos.x;
            let mut glyphs = row.glyphs.clone();
            let mut carets = vec![x; len + 1];
            let mut cells = Vec::with_capacity(letters.len());
            let mut v = 0;
            for (at, n, rtl) in letters {
                let own = &row.glyphs[v..v + n];
                let left = x + own.iter().map(|g| g.pos.x).fold(f32::INFINITY, f32::min);
                let right = x + own.iter().map(|g| g.max_x()).fold(f32::NEG_INFINITY, f32::max);
                let (before, after) = if rtl { (right, left) } else { (left, right) };
                if at == 0 {
                    carets[0] = before;
                }
                carets[at + 1..=at + n].fill(after);
                for (i, g) in own.iter().enumerate() {
                    glyphs[at + i] = *g;
                }
                cells.push(Cell { at, len: n, left, right, rtl });
                v += n;
            }
            for (i, g) in glyphs.iter_mut().enumerate() {
                g.chr = chars[start + i];
                g.pos.x = carets[i] - x;
                g.first_vertex = 0;
            }
            lines.push(Line { start, len, top: row.min_y(), bottom: row.max_y(), cells, carets, eats, rtl });
            row.ends_with_newline = eats;
            let r = Arc::make_mut(&mut row.row);
            r.size.x = lines[lines.len() - 1].carets[len] - x;
            r.glyphs = glyphs;
            r.visuals.mesh = Default::default();
            r.visuals.glyph_index_start = 0;
            r.visuals.glyph_vertex_range = 0..0;
            start += len + eats as usize;
        }
        if start != chars.len() {
            return None;
        }
        stand_in.job = Arc::new(LayoutJob::simple(text.to_string(), font.clone(), color, max_w));
        (stand_in.num_vertices, stand_in.num_indices) = (0, 0);
        Some(Laid { shown, stand_in: Arc::new(stand_in), lines })
    }

    /// The place in the text nearest to a point.
    fn hit(&self, at: Vec2) -> CCursor {
        let l = self.lines.iter().position(|l| at.y <= l.bottom).unwrap_or(self.lines.len() - 1);
        self.hit_in(l, at.x)
    }

    fn hit_in(&self, line: usize, x: f32) -> CCursor {
        let l = &self.lines[line];
        let off = |c: &Cell| (c.left - x).max(x - c.right).max(0.0);
        let col = l.cells.iter().min_by(|a, b| off(a).total_cmp(&off(b))).map_or(0, |c| {
            // the half of the letter nearer to its end puts the caret after it
            if (x < (c.left + c.right) / 2.0) == c.rtl { c.at + c.len } else { c.at }
        });
        let mut c = super::rich::ccursor(l.start + col);
        c.prefer_next_row = col < l.len;
        c
    }

    fn caret(&self, c: CCursor) -> Rect {
        self.stand_in.pos_from_cursor(c)
    }

    /// The boxes behind the characters from `a` to `b`: more than one on a line with both directions.
    fn marked(&self, a: usize, b: usize) -> Vec<Rect> {
        let mut out: Vec<Rect> = Vec::new();
        for l in &self.lines {
            let first = out.len();
            for c in l.cells.iter().filter(|c| (a..b).contains(&(l.start + c.at))) {
                let touching = out.len() > first;
                match out.last_mut() {
                    Some(r) if touching && (r.right() - c.left).abs() < 1.0 => r.set_right(c.right),
                    _ => out.push(Rect::from_min_max(Pos2::new(c.left, l.top), Pos2::new(c.right, l.bottom))),
                }
            }
            // the line break is marked too
            if l.eats && (a..b).contains(&(l.start + l.len)) {
                let x = l.carets[l.len];
                let (x0, x1) = if l.rtl { (x - 5.0, x) } else { (x, x + 5.0) };
                out.push(Rect::from_min_max(Pos2::new(x0, l.top), Pos2::new(x1, l.bottom)));
            }
        }
        out
    }
}

/// A shown text box.
pub(super) struct Edited {
    pub out: egui::text_edit::TextEditOutput,
    /// The text as it's painted (`out.galley` is only right for asking where the caret is).
    pub shown: Arc<Galley>,
}

impl Edited {
    pub fn response(&self) -> egui::Response {
        (*self.out.response).clone()
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Lines {
    One,
    Many,
}

/// Left and right the way they look: in a right-to-left paragraph the left arrow goes on in the text.
fn swap_sides(events: &mut [Event]) {
    for e in events {
        if let Event::Key { key, .. } = e {
            *key = match *key {
                Key::ArrowLeft => Key::ArrowRight,
                Key::ArrowRight => Key::ArrowLeft,
                k => k,
            };
        }
    }
}

/// Show a text box for `value`. `build` adds the hint, width, margin and the like.
pub(super) fn edit_box(ui: &mut egui::Ui, value: &mut String, id: Id, lines: Lines, size: f32, build: impl for<'a> FnOnce(TextEdit<'a>) -> TextEdit<'a>) -> Edited {
    let font = FontId::proportional(size);
    let align = field_align(value);
    let was_empty = value.is_empty();
    let ours = has_rtl(value);
    let before = TextEdit::load_state(ui.ctx(), id).unwrap_or_default().cursor;
    let at = before.char_range().map_or(0, |r| r.primary.index.0);

    let (mut swapped, mut updown) = (false, Vec::new());
    if ours && ui.memory(|m| m.has_focus(id)) {
        let head: String = value.chars().take(at).collect();
        let from = head.rfind('\n').map_or(0, |i| i + 1);
        swapped = base_level(value[from..].split('\n').next().unwrap_or_default()).is_rtl();
        ui.input_mut(|i| {
            if swapped {
                swap_sides(&mut i.events);
            }
            if lines == Lines::Many {
                i.events.retain(|e| {
                    let mine = matches!(e, Event::Key { key: Key::ArrowUp | Key::ArrowDown, pressed: true, modifiers, .. } if !modifiers.alt && !modifiers.ctrl && !modifiers.command);
                    if mine {
                        updown.push(e.clone());
                    }
                    !mine
                });
            }
        });
    }

    let laid: RefCell<Option<Laid>> = RefCell::new(None);
    let style = ui.style().clone();
    if ours {
        let v = ui.visuals_mut();
        v.text_cursor.stroke.color = Color32::TRANSPARENT;
        v.selection.bg_fill = Color32::TRANSPARENT;
    }
    let mut out = {
        let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, width: f32| -> Arc<Galley> {
            let max_w = if lines == Lines::One { f32::INFINITY } else { width };
            let l = has_rtl(buf.as_str()).then(|| Laid::new(ui.painter(), buf.as_str(), &font, TEXT(), max_w)).flatten();
            let g = match &l {
                Some(l) => l.stand_in.clone(),
                None => ui.painter().layout(buf.as_str().to_string(), font.clone(), TEXT(), max_w),
            };
            *laid.borrow_mut() = l;
            g
        };
        let (edit, middle) = if lines == Lines::One { (TextEdit::singleline(value), Align::Center) } else { (TextEdit::multiline(value), Align::TOP) };
        build(edit.id(id).align(egui::Align2([align, middle])).layouter(&mut layouter)).show(ui)
    };
    ui.set_style(style);
    if swapped || !updown.is_empty() {
        ui.input_mut(|i| {
            if swapped {
                swap_sides(&mut i.events);
            }
            i.events.extend(updown.iter().cloned());
        });
    }
    // The first letter typed over the hint shows in the next frame, as in every egui text box.
    let Some(l) = laid.into_inner().filter(|_| !was_empty) else {
        return Edited { shown: out.galley.clone(), out };
    };

    let origin = out.galley_pos - Vec2::new(l.shown.rect.left(), 0.0);
    let resp = (*out.response).clone();
    let (mut moved, mut pressed) = (false, false);
    if let Some(pos) = resp.interact_pointer_pos().filter(|_| ours && !resp.changed()) {
        // TextEdit just did this with its own idea of what's under the pointer
        let mut c = before;
        let drag = ui.ctx().is_being_dragged(id);
        if c.pointer_interaction(ui, &resp, l.hit(pos - origin), &l.stand_in, drag) {
            out.state.cursor = c;
            (moved, pressed) = (true, true);
        }
    }
    let goal = id.with("goal x");
    for e in &updown {
        let Event::Key { key, modifiers, .. } = e else { continue };
        let r = out.state.cursor.range(&l.stand_in).unwrap_or_default();
        let line = l.stand_in.layout_from_cursor(r.primary).row;
        // keep to one column on the way through shorter lines
        let x = ui.data(|d| d.get_temp::<(usize, f32)>(goal)).filter(|g| g.0 == r.primary.index.0).map_or(l.caret(r.primary).left(), |g| g.1);
        let to = match key {
            Key::ArrowUp if line == 0 => super::rich::ccursor(0),
            Key::ArrowUp => l.hit_in(line - 1, x),
            _ if line + 1 >= l.lines.len() => l.stand_in.end(),
            _ => l.hit_in(line + 1, x),
        };
        ui.data_mut(|d| d.insert_temp(goal, (to.index.0, x)));
        out.state.cursor.set_char_range(Some(CCursorRange { primary: to, secondary: if modifiers.shift { r.secondary } else { to }, h_pos: None }));
        moved = true;
    }
    let range = out.state.cursor.range(&l.stand_in);
    if moved {
        out.state.clone().store(ui.ctx(), id);
        out.cursor_range = range;
    }

    let p = ui.painter_at(out.text_clip_rect.expand(1.0));
    let focused = ui.memory(|m| m.has_focus(id));
    if let Some(r) = range.filter(|r| focused && !r.is_empty()) {
        let c = r.as_sorted_char_range();
        for m in l.marked(c.start.0, c.end.0) {
            p.rect_filled(m.translate(origin.to_vec2()), 0, ui.visuals().selection.bg_fill);
        }
    }
    p.galley(origin, l.shown.clone(), TEXT());
    if let Some(r) = range.filter(|_| focused) {
        let caret = l.caret(r.primary).translate(origin.to_vec2());
        if !updown.is_empty() {
            ui.scroll_to_rect(caret, None);
        }
        if ours && ui.input(|i| i.focused) {
            blink(ui, &p, caret, id, (r.primary.index.0, value.len()), pressed);
        }
    }
    Edited { shown: l.shown, out }
}

/// The caret: steady while you type or click, then blinking.
fn blink(ui: &egui::Ui, p: &Painter, caret: Rect, id: Id, state: (usize, usize), pressed: bool) {
    let (key, now) = (id.with("caret"), ui.input(|i| i.time));
    let since = ui.data(|d| d.get_temp::<((usize, usize), f64)>(key)).filter(|(s, _)| *s == state && !pressed).map_or(now, |(_, t)| t);
    ui.data_mut(|d| d.insert_temp(key, (state, since)));
    let c = &ui.visuals().text_cursor;
    let (on, whole) = (c.on_duration as f64, (c.on_duration + c.off_duration) as f64);
    let t = if c.blink && whole > 0.0 { (now - since) % whole } else { 0.0 };
    if t < on {
        p.line_segment([caret.center_top(), caret.center_bottom()], c.stroke);
    }
    if c.blink && whole > 0.0 {
        ui.request_repaint_after(std::time::Duration::from_secs_f64((if t < on { on - t } else { whole - t }).max(0.01)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::setup_style;

    /// A text box in a window that is never shown, driven like a real one.
    struct Bench {
        ctx: egui::Context,
        /// For measuring: a frame of `ctx` without the box in it would take its focus away.
        ruler: egui::Context,
        text: String,
        time: f64,
        width: f32,
        lines: Lines,
        last: Option<Edited>,
    }

    impl Bench {
        fn new(text: &str, width: f32) -> Bench {
            let (ctx, ruler) = (egui::Context::default(), egui::Context::default());
            setup_style(&ctx);
            setup_style(&ruler);
            let mut b = Bench { ctx, ruler, text: text.into(), time: 0.0, width, lines: Lines::Many, last: None };
            b.frame(vec![]);
            b.ctx.memory_mut(|m| m.request_focus(b.id()));
            b.frame(vec![]);
            b
        }

        fn id(&self) -> Id {
            Id::unique("bench")
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.time += 1.0;
            let (id, width, lines) = (self.id(), self.width, self.lines);
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 400.0))), time: Some(self.time), events, focused: true, ..Default::default() };
            let (text, last) = (&mut self.text, &mut self.last);
            let mut full = self.ctx.clone().run_ui(input, |ui| {
                *last = Some(edit_box(ui, text, id, lines, 15.0, |t| t.desired_width(width)));
            });
            full.textures_delta.clear();
        }

        fn key(&mut self, key: Key, modifiers: egui::Modifiers) {
            self.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }]);
            self.frame(vec![Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers }]);
        }

        fn typed(&mut self, s: &str) {
            for c in s.chars() {
                self.frame(vec![Event::Text(c.to_string())]);
            }
        }

        fn button(&mut self, pos: Pos2, pressed: bool) {
            self.frame(vec![Event::PointerMoved(pos), Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
        }

        fn click(&mut self, pos: Pos2) {
            self.button(pos, true);
            self.button(pos, false);
        }

        fn at(&self) -> (usize, usize) {
            let r = TextEdit::load_state(&self.ctx, self.id()).unwrap().cursor.char_range().unwrap();
            (r.primary.index.0, r.secondary.index.0)
        }

        fn put(&mut self, i: usize) {
            let mut st = TextEdit::load_state(&self.ctx, self.id()).unwrap();
            st.cursor.set_char_range(Some(CCursorRange::one(super::super::rich::ccursor(i))));
            st.store(&self.ctx, self.id());
            self.frame(vec![]);
        }

        fn laid(&self) -> Laid {
            let (mut out, text, width) = (None, self.text.clone(), self.width);
            let mut full = self.ruler.clone().run_ui(Default::default(), |ui| out = Laid::new(ui.painter(), &text, &FontId::proportional(15.0), TEXT(), width));
            full.textures_delta.clear();
            out.unwrap()
        }

        /// The middle of the letter that is character `i`, on the screen, and its box.
        fn letter(&self, i: usize) -> Rect {
            let l = self.laid();
            let e = self.last.as_ref().unwrap();
            let origin = e.out.galley_pos - Vec2::new(e.shown.rect.left(), 0.0);
            let line = l.lines.iter().find(|r| (r.start..r.start + r.len).contains(&i)).unwrap();
            let c = line.cells.iter().find(|c| (line.start + c.at..line.start + c.at + c.len).contains(&i)).unwrap();
            Rect::from_min_max(Pos2::new(c.left, line.top), Pos2::new(c.right, line.bottom)).translate(origin.to_vec2())
        }

        fn caret(&self) -> f32 {
            let l = self.laid();
            l.caret(super::super::rich::ccursor(self.at().0)).left()
        }
    }

    #[test]
    fn hebrew_is_typed_from_the_right() {
        let mut b = Bench::new("", 300.0);
        let mut last = f32::INFINITY;
        for (n, c) in "שלום לכולם".chars().enumerate() {
            b.typed(&c.to_string());
            assert_eq!(b.at(), (n + 1, n + 1));
            // every letter pushes the caret on to the left, and it stands at the text's left end
            assert!(b.caret() < last, "caret at {} after {n}", b.caret());
            last = b.caret();
        }
        assert_eq!(b.text, "שלום לכולם");
        let l = b.laid();
        assert!((last - l.lines[0].cells[0].left).abs() < 0.1);
    }

    #[test]
    fn a_click_lands_where_it_points() {
        for text in ["שלום לכולם", "hello world", "שלום abc נתראה 123", "say שלום now"] {
            let mut b = Bench::new(text, 400.0);
            for i in 0..text.chars().count() {
                let (r, rtl) = (b.letter(i), super::super::text::is_rtl_char(text.chars().nth(i).unwrap()));
                if text.chars().nth(i) == Some(' ') {
                    continue;
                }
                let (first, second) = (r.center() - Vec2::new(r.width() / 4.0, 0.0), r.center() + Vec2::new(r.width() / 4.0, 0.0));
                let (before, after) = if rtl { (second, first) } else { (first, second) };
                b.click(before);
                assert_eq!(b.at().0, i, "before letter {i} of {text}");
                b.time += 5.0;
                b.click(after);
                assert_eq!(b.at().0, i + 1, "after letter {i} of {text}");
                b.time += 5.0;
            }
        }
        // and typing goes on from there
        let mut b = Bench::new("שלום מחר", 300.0);
        let r = b.letter(5);
        b.click(r.right_center() - Vec2::new(1.0, 0.0));
        b.typed("כן ");
        assert_eq!(b.text, "שלום כן מחר");
        b.key(Key::Backspace, Default::default());
        b.key(Key::Backspace, Default::default());
        assert_eq!(b.text, "שלום כמחר");
    }

    #[test]
    fn arrows_go_the_way_they_point() {
        let mut b = Bench::new("שלום", 300.0);
        b.put(0);
        let x = b.caret();
        b.key(Key::ArrowLeft, Default::default());
        assert_eq!(b.at().0, 1);
        assert!(b.caret() < x);
        b.key(Key::ArrowRight, Default::default());
        assert_eq!(b.at().0, 0);
        b.key(Key::End, Default::default());
        assert_eq!(b.at().0, 4);
        b.key(Key::Home, Default::default());
        assert_eq!(b.at().0, 0);
        b.key(Key::ArrowLeft, egui::Modifiers::SHIFT);
        b.key(Key::ArrowLeft, egui::Modifiers::SHIFT);
        assert_eq!(b.at(), (2, 0));
        // English keeps its own way
        let mut b = Bench::new("hello", 300.0);
        b.put(0);
        b.key(Key::ArrowRight, Default::default());
        assert_eq!(b.at().0, 1);
    }

    #[test]
    fn dragging_marks_what_you_drag_over() {
        let mut b = Bench::new("שלום לכולם", 300.0);
        let (a, z) = (b.letter(5), b.letter(9));
        b.button(a.right_center() - Vec2::new(1.0, 0.0), true);
        b.frame(vec![Event::PointerMoved(z.center())]);
        b.frame(vec![Event::PointerMoved(z.left_center() + Vec2::new(1.0, 0.0))]);
        b.button(z.left_center() + Vec2::new(1.0, 0.0), false);
        assert_eq!(b.at(), (10, 5));
        // one box, over exactly the second word
        let m = b.laid().marked(5, 10);
        assert_eq!(m.len(), 1);
        assert!((m[0].width() - (a.right() - z.left())).abs() < 1.0);
        b.typed("אמא");
        assert_eq!(b.text, "שלום אמא");
        // a double click takes the word under the pointer
        b.time += 5.0;
        let r = b.letter(1).center();
        for down in [true, false, true, false] {
            b.time -= 0.95;
            b.button(r, down);
        }
        assert_eq!(b.at(), (4, 0));
    }

    #[test]
    fn up_and_down_keep_their_column() {
        let mut b = Bench::new("שורה ראשונה כאן\nאב\nשורה שלישית כאן", 300.0);
        b.put(8);
        let x = b.caret();
        b.key(Key::ArrowDown, Default::default());
        assert_eq!(b.at().0, 18, "the end of the short line");
        b.key(Key::ArrowDown, Default::default());
        // the nearest place in that line to where it came from
        let l = b.laid();
        let nearest = l.lines[2].carets.iter().map(|c| (c - x).abs()).fold(f32::INFINITY, f32::min);
        assert!((b.caret() - x).abs() <= nearest + 0.01, "{} {x} {nearest}", b.caret());
        assert!(b.at().0 > 19);
        b.key(Key::ArrowUp, Default::default());
        b.key(Key::ArrowUp, Default::default());
        assert_eq!(b.at().0, 8);
        b.key(Key::ArrowUp, Default::default());
        assert_eq!(b.at().0, 0);
    }

    #[test]
    fn no_character_is_lost_however_it_wraps() {
        let long = "א".repeat(80);
        for text in ["שלום  לכולם   מה  קורה איתכם היום", " מתחיל ברווח", "סוף ברווח   ", "שורה\n\nשורה\n", "שָׁלוֹם לְכֻלָּם", "מעולה 🚗👍🏽 (נתראה) ב-8:30!", "abc שלום\nשלום abc", &long, "\u{200f}Claude עונה"] {
            for width in [60.0, 95.0, 140.0, 400.0] {
                let mut b = Bench::new("א", width);
                b.text = text.to_string();
                b.frame(vec![]);
                let l = b.laid();
                let n = text.chars().count();
                assert_eq!(l.stand_in.end().index.0, n, "{text:?} at {width}");
                assert_eq!(l.stand_in.text(), text);
                let mut read = String::new();
                for row in &l.stand_in.rows {
                    read.extend(row.glyphs.iter().map(|g| g.chr));
                    if row.ends_with_newline {
                        read.push(text.chars().nth(read.chars().count()).unwrap());
                    }
                }
                assert_eq!(read, text);
                // every line's letters stand next to each other, and every caret touches one
                for line in &l.lines {
                    assert!(line.cells.windows(2).all(|w| w[0].left <= w[1].left + 0.5));
                    assert_eq!(line.cells.iter().map(|c| c.len).sum::<usize>(), line.len);
                    for x in &line.carets {
                        assert!(line.cells.is_empty() || line.cells.iter().any(|c| (c.left - x).abs() < 0.6 || (c.right - x).abs() < 0.6));
                    }
                }
                assert!(!l.marked(0, n).is_empty());
            }
        }
    }

    #[test]
    fn one_line_never_wraps_and_follows_the_caret() {
        let mut b = Bench::new("א", 120.0);
        b.lines = Lines::One;
        b.typed(&"מילה ".repeat(12));
        let e = b.last.as_ref().unwrap();
        assert_eq!(e.shown.rows.len(), 1);
        let seen = |b: &Bench| {
            let e = b.last.as_ref().unwrap();
            let x = e.out.galley_pos.x + e.out.galley.pos_from_cursor(super::super::rich::ccursor(b.at().0)).left() - e.shown.rect.left();
            e.out.text_clip_rect.expand(1.5).x_range().contains(x)
        };
        assert!(seen(&b), "the end is in view while typing");
        b.key(Key::Home, Default::default());
        b.frame(vec![]);
        assert_eq!(b.at().0, 0);
        assert!(seen(&b), "and the start after Home");
    }
}
