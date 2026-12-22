//! Message text with WhatsApp formatting (*bold* _italic_ ~strike~ ```mono```
//! and `inline code`), clickable links and @mentions, laid out right to left
//! when the text is Hebrew.

use std::sync::Arc;

use egui::text::{CCursor, LayoutJob, LayoutSection};
use egui::{pos2, Align, Color32, FontFamily, FontId, Galley, Painter, Rect, Stroke, TextFormat};

use super::text::{base_level, has_rtl, is_rtl_char, mirror, starts_rtl};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub mono: bool,
    /// Index into the link list + 1 (0 = not a link).
    pub link: u16,
    /// An @mention: link-coloured and clickable, but not underlined (like WhatsApp).
    pub mention: bool,
}

pub struct Rich {
    pub galley: Arc<Galley>,
    /// URL for each link number (`Style::link - 1`).
    pub links: Vec<String>,
    /// Link number for every character of the galley's text, in galley order.
    char_links: Vec<u16>,
}

impl Rich {
    /// A galley with no links.
    pub fn plain(galley: Arc<Galley>) -> Self {
        Self { galley, links: Vec::new(), char_links: Vec::new() }
    }

    /// The link under a position relative to the galley's top-left corner.
    pub fn link_at(&self, pos: egui::Vec2) -> Option<&str> {
        // a right-aligned (Hebrew) galley starts left of 0
        let pos = self.galley.rect.min + pos;
        (0..self.links.len()).find(|&n| self.rects(n).iter().any(|r| r.contains(pos))).map(|n| self.links[n].as_str())
    }

    /// Where link number `n` (from 0) stands in the galley, one box for each line it's on.
    pub fn rects(&self, n: usize) -> Vec<Rect> {
        let (mut out, mut i) = (Vec::new(), 0);
        for row in &self.galley.rows {
            let mut on: Option<Rect> = None;
            for g in &row.glyphs {
                if self.char_links.get(i).is_some_and(|&l| l as usize == n + 1) {
                    let r = Rect::from_min_max(pos2(row.pos.x + g.pos.x, row.min_y()), pos2(row.pos.x + g.max_x(), row.max_y()));
                    on = Some(on.map_or(r, |o| o.union(r)));
                }
                i += 1;
            }
            i += row.ends_with_newline as usize;
            out.extend(on);
        }
        out
    }
}

/// Strip WhatsApp markers and return plain text with one style per char.
pub fn parse(text: &str) -> (Vec<char>, Vec<Style>) {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::with_capacity(chars.len());
    let mut styles = Vec::with_capacity(chars.len());
    let mut cur = Style::default();
    let n = chars.len();
    let is_word = |c: char| c.is_alphanumeric();
    // A marker opens when followed by a non-space and a matching closer exists on the line.
    let closes = |i: usize, m: char| -> Option<usize> {
        let mut j = i + 1;
        if j >= n || chars[j].is_whitespace() || chars[j] == m {
            return None;
        }
        while j < n && chars[j] != '\n' {
            if chars[j] == m && !chars[j - 1].is_whitespace() && (j + 1 >= n || !is_word(chars[j + 1])) {
                return Some(j);
            }
            j += 1;
        }
        None
    };
    let mut ends: Vec<(usize, char)> = Vec::new();
    let mut i = 0;
    while i < n {
        let c = chars[i];
        // ```code block```
        if c == '`' && i + 2 < n && chars[i + 1] == '`' && chars[i + 2] == '`' {
            if let Some(end) = (i + 3..n.saturating_sub(2)).find(|&j| chars[j] == '`' && chars[j + 1] == '`' && chars[j + 2] == '`') {
                for &ch in &chars[i + 3..end] {
                    out.push(ch);
                    styles.push(Style { mono: true, ..cur });
                }
                i = end + 3;
                continue;
            }
        }
        if let Some(pos) = ends.iter().position(|&(e, _)| e == i) {
            let (_, m) = ends.remove(pos);
            match m {
                '*' => cur.bold = false,
                '_' => cur.italic = false,
                '~' => cur.strike = false,
                _ => cur.mono = false,
            }
            i += 1;
            continue;
        }
        if matches!(c, '*' | '_' | '~' | '`') && (i == 0 || !is_word(chars[i - 1])) {
            let already = match c {
                '*' => cur.bold,
                '_' => cur.italic,
                '~' => cur.strike,
                _ => cur.mono,
            };
            if !already {
                if let Some(end) = closes(i, c) {
                    ends.push((end, c));
                    match c {
                        '*' => cur.bold = true,
                        '_' => cur.italic = true,
                        '~' => cur.strike = true,
                        _ => cur.mono = true,
                    }
                    i += 1;
                    continue;
                }
            }
        }
        out.push(c);
        styles.push(cur);
        i += 1;
    }
    (out, styles)
}

/// Mark URLs (http(s)://…, www.…) in `chars`. Returns the URL list.
pub fn find_links(chars: &[char], styles: &mut [Style]) -> Vec<String> {
    let s: String = chars.iter().collect();
    let mut links = Vec::new();
    let mut ci = 0; // char index of the current word start
    for word in s.split_inclusive(|c: char| c.is_whitespace()) {
        let w = word.trim_end();
        let wl = w.chars().count();
        let lower = w.to_lowercase();
        let start = lower.find("http://").or_else(|| lower.find("https://")).or_else(|| lower.find("www."));
        if let Some(b) = start {
            let pre = w[..b].chars().count();
            let mut url: String = w[b..].to_string();
            while url.ends_with(['.', ',', ')', '!', '?', ';', ':', '"', '\'']) {
                url.pop();
            }
            if url.len() > 4 && links.len() < u16::MAX as usize - 1 {
                links.push(if url.to_lowercase().starts_with("www.") { format!("https://{url}") } else { url.clone() });
                let id = links.len() as u16;
                for k in 0..url.chars().count() {
                    if let Some(st) = styles.get_mut(ci + pre + k) {
                        st.link = id;
                    }
                }
            }
        }
        ci += word.chars().count();
        let _ = wl;
    }
    links
}

/// Mark @mentions: an isolate (U+2066 or U+2068) that starts with '@', up to its
/// U+2069 (see `with_mention_names`). Each becomes the link "mention:<n>", n
/// counting the mentions in the message from 0.
pub fn find_mentions(chars: &[char], styles: &mut [Style], links: &mut Vec<String>) {
    let mut i = 0;
    let mut n = 0;
    while i + 1 < chars.len() {
        if matches!(chars[i], '\u{2066}' | '\u{2068}') && chars[i + 1] == '@' {
            if let Some(len) = chars[i..].iter().position(|&c| c == '\u{2069}') {
                if links.len() < u16::MAX as usize - 1 {
                    links.push(format!("mention:{n}"));
                    let id = links.len() as u16;
                    for st in styles.iter_mut().skip(i).take(len + 1) {
                        st.link = id;
                        st.mention = true;
                    }
                }
                n += 1;
                i += len + 1;
                continue;
            }
        }
        i += 1;
    }
}

/// Fonts per style: bold/italic need their own font families (see `setup_style`).
fn format(st: Style, size: f32, color: Color32, link: Color32) -> TextFormat {
    let family = if st.mono {
        FontFamily::Monospace
    } else if st.bold {
        FontFamily::Name("bold".into())
    } else {
        FontFamily::Proportional
    };
    let mut f = TextFormat::simple(FontId::new(if st.mono { size * 0.92 } else { size }, family), if st.link > 0 { link } else { color });
    f.italics = st.italic;
    if st.strike {
        f.strikethrough = Stroke::new(1.0, color);
    }
    if st.link > 0 && !st.mention {
        f.underline = Stroke::new(1.0, link);
    }
    f
}

fn push(job: &mut LayoutJob, links: &mut Vec<u16>, text: &str, st: Style, size: f32, color: Color32, link: Color32) {
    if text.is_empty() {
        return;
    }
    let start = job.text.len();
    job.text.push_str(text);
    job.sections.push(LayoutSection {
        leading_space: 0.0,
        wrap_indent: 0.0,
        byte_range: egui::text::ByteIndex(start)..egui::text::ByteIndex(job.text.len()),
        format: format(st, size, color, link),
    });
    for _ in text.chars() {
        links.push(st.link);
    }
}

/// Lay out formatted message text, wrapped at `max_w`.
pub fn rich_galley(p: &Painter, text: &str, size: f32, color: Color32, link: Color32, max_w: f32) -> Rich {
    let (chars, mut styles) = parse(text);
    let mut links = find_links(&chars, &mut styles);
    find_mentions(&chars, &mut styles, &mut links);
    lay(p, chars, styles, links, size, color, link, max_w)
}

/// Plain text with some pieces that can be clicked: each piece, and what it links to if it does.
pub fn marked(p: &Painter, parts: &[(String, Option<String>)], size: f32, color: Color32, link: Color32, max_w: f32) -> Rich {
    let (mut chars, mut styles, mut links) = (Vec::new(), Vec::new(), Vec::new());
    for (text, to) in parts {
        let mut st = Style::default();
        if let Some(to) = to {
            links.push(to.clone());
            st = Style { link: links.len() as u16, mention: true, ..st };
            // a name keeps its own direction inside the other language
            chars.push('\u{2068}');
        }
        chars.extend(text.chars());
        if to.is_some() {
            chars.push('\u{2069}');
        }
        styles.resize(chars.len(), st);
    }
    lay(p, chars, styles, links, size, color, link, max_w)
}

fn lay(p: &Painter, chars: Vec<char>, styles: Vec<Style>, links: Vec<String>, size: f32, color: Color32, link: Color32, max_w: f32) -> Rich {
    let plain: String = chars.iter().collect();
    let mut job = LayoutJob::default();
    let mut char_links = Vec::with_capacity(chars.len());

    if !has_rtl(&plain) {
        // Plain left-to-right: one section per style run, egui wraps.
        let mut i = 0;
        while i < chars.len() {
            let st = styles[i];
            let mut j = i;
            while j < chars.len() && styles[j] == st {
                j += 1;
            }
            let s: String = chars[i..j].iter().collect();
            push(&mut job, &mut char_links, &s, st, size, color, link);
            i = j;
        }
        job.wrap.max_width = max_w;
        return Rich { galley: p.layout_job(job), links, char_links };
    }

    // Right-to-left: wrap in reading order, then order each line for the screen.
    let font = FontId::proportional(size);
    let width = |s: &str| p.layout_no_wrap(s.to_string(), font.clone(), color).size().x;
    let mut lines: Vec<(usize, usize, unicode_bidi::Level)> = Vec::new(); // char ranges, and the direction of their paragraph
    let mut para_start = 0;
    for (pi, para) in plain.split('\n').enumerate() {
        let _ = pi;
        let pc: Vec<char> = para.chars().collect();
        let w_of = |a: usize, b: usize| width(&pc[a..b].iter().collect::<String>());
        let mut line_start = 0;
        let base = base_level(para);
        let mut last_space = None;
        let mut k = 0;
        while k <= pc.len() {
            if k == pc.len() || pc[k] == ' ' {
                if w_of(line_start, k) > max_w {
                    if let Some(sp) = last_space.filter(|&s| s > line_start) {
                        lines.push((para_start + line_start, para_start + sp, base));
                        line_start = sp + 1;
                        last_space = None;
                        continue;
                    }
                    // One word longer than the whole line (a long link): break it where it fits.
                    let (mut lo, mut hi) = (line_start + 1, k.saturating_sub(1));
                    while lo < hi {
                        let mid = (lo + hi).div_ceil(2);
                        if w_of(line_start, mid) <= max_w {
                            lo = mid;
                        } else {
                            hi = mid - 1;
                        }
                    }
                    if lo < k {
                        lines.push((para_start + line_start, para_start + lo, base));
                        line_start = lo;
                        continue;
                    }
                }
                last_space = Some(k);
            }
            k += 1;
        }
        lines.push((para_start + line_start, para_start + pc.len(), base));
        para_start += pc.len() + 1;
    }
    for (li, &(a, b, base)) in lines.iter().enumerate() {
        if li > 0 {
            push(&mut job, &mut char_links, "\n", Style::default(), size, color, link);
        }
        let line: String = chars[a..b].iter().collect();
        for (piece, idx) in visual_pieces(&line, base) {
            // Split LTR pieces further at style changes.
            let pcs: Vec<char> = piece.chars().collect();
            let rtl_piece = pcs.first().is_some_and(|c| is_rtl_char(*c));
            if rtl_piece {
                push(&mut job, &mut char_links, &piece, styles[a + idx], size, color, link);
            } else {
                let mut s = 0;
                while s < pcs.len() {
                    let st = styles[a + idx + s];
                    let mut e = s;
                    while e < pcs.len() && styles[a + idx + e] == st {
                        e += 1;
                    }
                    let t: String = pcs[s..e].iter().collect();
                    push(&mut job, &mut char_links, &t, st, size, color, link);
                    s = e;
                }
            }
        }
    }
    if starts_rtl(&plain) {
        let natural = p.layout_job(job.clone()).size().x;
        job.wrap.max_width = natural.ceil() + 1.0;
        job.halign = Align::RIGHT;
    }
    Rich { galley: p.layout_job(job), links, char_links }
}

/// Like `text::screen_pieces`, but each piece is a contiguous logical range and
/// carries its starting char index. RTL characters come one per piece.
fn visual_pieces(line: &str, base: unicode_bidi::Level) -> Vec<(String, usize)> {
    use unicode_segmentation::UnicodeSegmentation as _;
    let info = unicode_bidi::BidiInfo::new(line, Some(base));
    let Some(para) = info.paragraphs.first() else { return vec![(line.to_string(), 0)] };
    let (levels, runs) = info.visual_runs(para, para.range.clone());
    let byte_to_char = |b: usize| line[..b].chars().count();
    let mut out = Vec::new();
    for run in runs {
        let text = &line[run.clone()];
        let base = byte_to_char(run.start);
        if levels[run.start].is_rtl() {
            let gs: Vec<(usize, &str)> = text.grapheme_indices(true).collect();
            for (bi, g) in gs.into_iter().rev() {
                let idx = base + text[..bi].chars().count();
                if g.chars().next().is_some_and(is_rtl_char) {
                    out.push((g.chars().map(mirror).collect(), idx));
                } else {
                    // Digits / neutrals inside an RTL run keep their own order.
                    out.push((g.chars().map(mirror).collect(), idx));
                }
            }
        } else {
            out.push((text.to_string(), base));
        }
    }
    out
}

/// True for short messages made only of emoji (shown large, like WhatsApp).
pub fn emoji_only(text: &str) -> bool {
    use unicode_segmentation::UnicodeSegmentation as _;
    let t = text.trim();
    if t.is_empty() || t.graphemes(true).count() > 3 {
        return false;
    }
    t.chars().all(|c| {
        let u = c as u32;
        c.is_whitespace() || u == 0x200D || u == 0xFE0F || (0x1F000..=0x1FAFF).contains(&u) || (0x2600..=0x27BF).contains(&u) || (0x1F1E6..=0x1F1FF).contains(&u) || (0x2190..=0x21FF).contains(&u) || (0x2B00..=0x2BFF).contains(&u)
    })
}

/// Cursor helper so callers don't need egui's text types.
pub fn ccursor(i: usize) -> CCursor {
    CCursor::new(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(s: &str) -> String {
        parse(s).0.into_iter().collect()
    }

    #[test]
    fn markers_are_stripped() {
        assert_eq!(plain("*bold* and _it_ ~x~"), "bold and it x");
        assert_eq!(plain("2*3*4"), "2*3*4");
        assert_eq!(plain("a * b"), "a * b");
        assert_eq!(plain("```let x```"), "let x");
        let (_, st) = parse("*hi*");
        assert!(st.iter().all(|s| s.bold));
    }

    #[test]
    fn links_found() {
        let (c, mut st) = parse("see https://example.com/a, ok");
        let l = find_links(&c, &mut st);
        assert_eq!(l, vec!["https://example.com/a".to_string()]);
        assert_eq!(st.iter().filter(|s| s.link > 0).count(), "https://example.com/a".len());
    }

    #[test]
    fn emoji_detection() {
        assert!(emoji_only("😂"));
        assert!(emoji_only("👍🏽❤️"));
        assert!(!emoji_only("ok 👍"));
    }
}
