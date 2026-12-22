//! Right-to-left (Hebrew/Arabic) text layout for egui.

use std::sync::Arc;

use egui::text::LayoutJob;
use egui::{Align, Color32, FontId, Galley, Painter};

use super::TEXT;

// Right-to-left text for egui.
//
// egui 0.38 shapes text with harfrust, which flips any run whose first letter
// is Hebrew/Arabic, but it has no bidi: it can't order words or mix
// directions. So we run the Unicode bidi algorithm ourselves and hand egui one
// section per piece, in left-to-right screen order: RTL words in their normal
// spelling (the shaper flips each one exactly once), LTR runs as they are.
// Characters are only permuted, never added or dropped, so the composer's
// character count still matches its galley.

pub fn is_rtl_char(c: char) -> bool {
    matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

pub fn has_rtl(s: &str) -> bool {
    s.chars().any(is_rtl_char)
}

/// A phone number the way WhatsApp writes it: "+972 50-123-4567",
/// "+1 (555) 123-4567", "+44 7700 900123", otherwise "+CC 123 456 789".
pub fn phone_format(digits: &str) -> String {
    let d: String = digits.chars().filter(char::is_ascii_digit).collect();
    if d.len() < 8 {
        return format!("+{d}");
    }
    // ITU country codes: 1 and 7 are one digit, these are two, the rest three.
    const TWO: [&str; 44] = [
        "20", "27", "30", "31", "32", "33", "34", "36", "39", "40", "41", "43", "44", "45", "46", "47", "48", "49", "51", "52", "53", "54", "55", "56", "57", "58", "60", "61", "62", "63", "64", "65", "66", "81", "82",
        "84", "86", "90", "91", "92", "93", "94", "95", "98",
    ];
    let cc_len = if d.starts_with('1') || d.starts_with('7') {
        1
    } else if TWO.contains(&&d[..2]) {
        2
    } else {
        3
    };
    let (cc, n) = d.split_at(cc_len);
    let rest = match (cc, n.len()) {
        ("1", 10) => format!("({}) {}-{}", &n[..3], &n[3..6], &n[6..]),
        ("972", 9) => format!("{}-{}-{}", &n[..2], &n[2..5], &n[5..]),
        ("972", 8) => format!("{}-{}-{}", &n[..1], &n[1..4], &n[4..]),
        ("44", 10) => format!("{} {}", &n[..4], &n[4..]),
        ("7", 10) => format!("{} {}-{}-{}", &n[..3], &n[3..6], &n[6..8], &n[8..]),
        (_, 8) => format!("{} {}", &n[..4], &n[4..]),
        _ => {
            let mut parts = Vec::new();
            let mut r = n;
            while r.len() > 5 {
                parts.push(&r[..3]);
                r = &r[3..];
            }
            parts.push(r);
            parts.join(" ")
        }
    };
    format!("+{cc} {rest}")
}

/// `phone_format` kept left to right inside Hebrew text (an LTR isolate, like
/// the web's <bdi dir="ltr">), so "+972 50-…" never flips to "…-50 972+".
pub fn phone_display(digits: &str) -> String {
    format!("\u{2066}{}\u{2069}", phone_format(digits))
}

/// Where a text box starts its text, like the web's dir="auto": by the first
/// letter typed, or by the app's language while it's empty or has no letters.
/// The placeholder follows the same side.
pub fn field_align(text: &str) -> Align {
    let rtl = match text.chars().find(|c| c.is_alphabetic()) {
        Some(c) => is_rtl_char(c),
        None => super::i18n::he(),
    };
    if rtl { Align::Max } else { Align::Min }
}

/// Paragraph direction = direction of its first strong letter (or direction mark).
pub fn starts_rtl(s: &str) -> bool {
    s.chars().find(|c| c.is_alphabetic() || matches!(c, '\u{200e}' | '\u{200f}')).is_some_and(|c| is_rtl_char(c) || c == '\u{200f}')
}

/// The direction all lines of a wrapped paragraph share, also a line that happens to start
/// with a word of the other direction.
pub fn base_level(para: &str) -> unicode_bidi::Level {
    if starts_rtl(para) { unicode_bidi::Level::rtl() } else { unicode_bidi::Level::ltr() }
}

pub fn mirror(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        _ => c,
    }
}

/// One line (no '\n') as pieces in left-to-right screen order.
///
/// egui 0.38 mis-positions glyphs when its shaper runs right-to-left on more
/// than one character, so every RTL character becomes its own piece (a single
/// character looks the same either way) and everything else is grouped into
/// plain left-to-right pieces.
pub fn screen_pieces(line: &str, base: unicode_bidi::Level) -> Vec<String> {
    if !has_rtl(line) {
        return vec![line.to_string()];
    }
    let mut out = Vec::new();
    let mut ltr = String::new();
    for (_, g, _) in screen_order(line, base) {
        if g.chars().next().is_some_and(is_rtl_char) {
            if !ltr.is_empty() {
                out.push(std::mem::take(&mut ltr));
            }
            out.push(g);
        } else {
            ltr.push_str(&g);
        }
    }
    if !ltr.is_empty() {
        out.push(ltr);
    }
    out
}

/// The letters of one line from left to right: the character each starts at in the text, the
/// letter with its marks (a bracket turned the way it's seen), and whether it runs right to left.
pub fn screen_order(line: &str, base: unicode_bidi::Level) -> Vec<(usize, String, bool)> {
    use unicode_segmentation::UnicodeSegmentation as _;
    let info = unicode_bidi::BidiInfo::new(line, Some(base));
    let mut nth = vec![0usize; line.len() + 1];
    for (n, (at, _)) in line.char_indices().enumerate() {
        nth[at] = n;
    }
    let mut out = Vec::with_capacity(line.len());
    // more than one only with odd line breaks in the text, like a lone \r
    for para in &info.paragraphs {
        let (levels, runs) = info.visual_runs(para, para.range.clone());
        for run in runs {
            let from = run.start;
            let letters = line[run].grapheme_indices(true).map(|(at, g)| (nth[from + at], g));
            if levels[from].is_rtl() {
                out.extend(letters.rev().map(|(n, g)| (n, g.chars().map(mirror).collect(), true)));
            } else {
                out.extend(letters.map(|(n, g)| (n, g.to_string(), false)));
            }
        }
    }
    out
}

pub fn push_line(job: &mut LayoutJob, line: &str, base: unicode_bidi::Level, font: &FontId, color: Color32) {
    for piece in screen_pieces(line, base) {
        push_section(job, &piece, font, color);
    }
}

/// Like `LayoutJob::append`, but never merges with the previous section:
/// each piece must be shaped on its own.
pub fn push_section(job: &mut LayoutJob, text: &str, font: &FontId, color: Color32) {
    if text.is_empty() {
        return;
    }
    let start = job.text.len();
    job.text.push_str(text);
    let range = egui::text::ByteIndex(start)..egui::text::ByteIndex(job.text.len());
    job.sections.push(egui::text::LayoutSection::new(range, egui::TextFormat::simple(font.clone(), color)));
}

/// One line of possibly-mixed text, no wrapping.
pub fn line_galley(p: &Painter, text: &str, font: FontId, color: Color32) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    push_line(&mut job, &text.replace('\n', " "), base_level(text), &font, color);
    p.layout_job(job)
}

/// Wrap one logical paragraph at spaces so each line fits `max_w`.
/// With `split_words`, a word longer than a whole line (a long link, say) is
/// broken where it fits instead of sticking out of the bubble.
pub fn wrap_logical(p: &Painter, para: &str, font: &FontId, max_w: f32, split_words: bool) -> Vec<String> {
    let width = |s: &str| p.layout_no_wrap(s.to_string(), font.clone(), TEXT()).size().x;
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in para.split(' ') {
        let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
        if cur.is_empty() || width(&cand) <= max_w {
            cur = cand;
        } else {
            lines.push(std::mem::take(&mut cur));
            cur = word.to_string();
        }
        while split_words && cur.chars().count() > 1 && width(&cur) > max_w {
            let chars: Vec<char> = cur.chars().collect();
            let (mut lo, mut hi) = (1usize, chars.len() - 1);
            while lo < hi {
                let mid = (lo + hi).div_ceil(2);
                if width(&chars[..mid].iter().collect::<String>()) <= max_w {
                    lo = mid;
                } else {
                    hi = mid - 1;
                }
            }
            lines.push(chars[..lo].iter().collect());
            cur = chars[lo..].iter().collect();
        }
    }
    lines.push(cur);
    lines
}

/// Lay out possibly-RTL text wrapped at `max_w`. Pure LTR text takes egui's normal path.
pub fn rtl_galley(p: &Painter, text: &str, font: FontId, color: Color32, max_w: f32, editing: bool) -> Arc<Galley> {
    if !has_rtl(text) {
        return p.layout(text.to_string(), font, color, max_w);
    }
    let nl = |job: &mut LayoutJob| push_section(job, "\n", &font, color);
    let mut job = LayoutJob::default();
    for (i, para) in text.split('\n').enumerate() {
        if i > 0 {
            nl(&mut job);
        }
        // Wrap in reading order first; each '\n' replaces exactly the space we broke at.
        for (j, line) in wrap_logical(p, para, &font, max_w, !editing).iter().enumerate() {
            if j > 0 {
                nl(&mut job);
            }
            push_line(&mut job, line, base_level(para), &font, color);
        }
    }
    // While typing, every character must map 1:1 to the text (the cursor depends on it).
    if editing && job.text.chars().count() != text.chars().count() {
        return p.layout(text.to_string(), font, color, max_w);
    }
    if starts_rtl(text) {
        // Right-align inside the widest line (or the whole field while typing).
        let natural = p.layout_job(job.clone()).size().x;
        job.wrap.max_width = if editing { max_w } else { natural.ceil() + 1.0 };
        job.halign = Align::RIGHT;
    }
    p.layout_job(job)
}

/// One line, cut with an ellipsis at the *logical* end so RTL text keeps its beginning.
pub fn truncated(p: &Painter, text: &str, font: FontId, color: Color32, max_w: f32) -> Arc<Galley> {
    let flat = text.replace('\n', " ");
    let full = line_galley(p, &flat, font.clone(), color);
    if full.size().x <= max_w {
        return full;
    }
    let chars: Vec<char> = flat.chars().collect();
    let cut = |n: usize| chars[..n].iter().collect::<String>().trim_end().to_string() + "…";
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if p.layout_no_wrap(cut(mid), font.clone(), color).size().x <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    line_galley(p, &cut(lo), font, color)
}


/// A misspelled word in a laid-out text box.
pub struct SpellSpan {
    /// The word's box, relative to the galley.
    pub rect: egui::Rect,
    /// Its baseline (galley coordinates), for the wavy underline.
    pub baseline: f32,
    /// The word in reading order (Hebrew flipped back from screen order).
    pub word: String,
}

/// Misspelled words in `galley`, read off its glyphs so it also works for
/// Hebrew lines laid out in screen order. Links, @mentions, hashtags and
/// `skip` (the word still being typed) are left alone.
pub fn misspelled_spans(galley: &Galley, skip: &str) -> Vec<SpellSpan> {
    let word_char = |c: char| c.is_alphanumeric() || matches!(c, '\'' | '’' | '״' | '׳');
    let mut out = Vec::new();
    for row in &galley.rows {
        // screen order, left to right (the shaper may keep a run in its own order)
        let mut g: Vec<&egui::epaint::text::Glyph> = row.row.glyphs.iter().collect();
        g.sort_by(|a, b| a.pos.x.total_cmp(&b.pos.x));
        let mut i = 0;
        while i < g.len() {
            // one whitespace-separated chunk at a time
            if g[i].chr.is_whitespace() {
                i += 1;
                continue;
            }
            let start = i;
            while i < g.len() && !g[i].chr.is_whitespace() {
                i += 1;
            }
            let chunk: String = g[start..i].iter().map(|x| x.chr).collect();
            let link_like = chunk.contains(['@', '/', '\\', '#', '_', '=']) || chunk.contains("www.") || chunk.chars().collect::<Vec<_>>().windows(2).any(|w| w[0] == '.' && w[1].is_alphanumeric());
            if link_like {
                continue;
            }
            let mut j = start;
            while j < i {
                if !word_char(g[j].chr) {
                    j += 1;
                    continue;
                }
                let ws = j;
                while j < i && word_char(g[j].chr) {
                    j += 1;
                }
                let token: String = g[ws..j].iter().map(|x| x.chr).collect();
                let logical: String = if has_rtl(&token) { token.chars().rev().collect() } else { token };
                let word = logical.trim_matches(|c| matches!(c, '\'' | '’' | '״' | '׳')).to_string();
                if word.is_empty() || word == skip || !crate::spell::misspelled(&word) {
                    continue;
                }
                let (a, b) = (g[ws], g[j - 1]);
                let x0 = row.pos.x + a.pos.x;
                let x1 = row.pos.x + b.pos.x + b.advance_width;
                out.push(SpellSpan {
                    rect: egui::Rect::from_min_max(egui::pos2(x0, row.pos.y), egui::pos2(x1, row.pos.y + row.row.size.y)),
                    baseline: row.pos.y + a.pos.y,
                    word,
                });
            }
        }
    }
    out
}

/// A red wavy line from `x0` to `x1` at height `y`, like a browser's spell check.
pub fn squiggle(p: &Painter, x0: f32, x1: f32, y: f32) {
    let mut pts = Vec::new();
    let mut x = x0;
    let mut up = false;
    while x < x1 {
        pts.push(egui::pos2(x, if up { y } else { y + 2.0 }));
        x += 2.0;
        up = !up;
    }
    pts.push(egui::pos2(x1, if up { y } else { y + 2.0 }));
    p.add(egui::Shape::line(pts, egui::Stroke::new(1.2, Color32::from_rgb(0xE5, 0x48, 0x4D))));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{setup_style, TEXT};
    use egui::FontId;

    /// Lay `text` out with the real fonts and read the glyphs back left to right.
    fn on_screen(text: &str) -> String {
        let ctx = egui::Context::default();
        setup_style(&ctx);
        let mut out = String::new();
        for _ in 0..2 {
            let mut full = ctx.run_ui(Default::default(), |ui| {
                let g = line_galley(ui.painter(), text, FontId::proportional(15.0), TEXT());
                let mut glyphs: Vec<(f32, char)> = g.rows.iter().flat_map(|r| r.glyphs.iter()).map(|gl| (gl.pos.x, gl.chr)).collect();
                if std::env::var_os("RTL_DEBUG").is_some() {
                    eprintln!("pieces {:?}", screen_pieces(text, base_level(text)));
                    eprintln!("galley text {:?}", g.job.text);
                    for r in &g.rows { eprintln!("row y{} {:?}", r.pos.y, r.glyphs.iter().map(|gl| (gl.chr, gl.pos.x as i32)).collect::<Vec<_>>()); }
                }
                glyphs.sort_by(|a, b| a.0.total_cmp(&b.0));
                out = glyphs.into_iter().map(|(_, c)| c).collect();
            });
            full.textures_delta.clear();
        }
        out
    }

    #[test]
    fn spell_check_finds_hebrew_and_english_typos_in_the_composer() {
        let ctx = egui::Context::default();
        setup_style(&ctx);
        let mut words: Vec<Vec<String>> = Vec::new();
        for text in ["שלומ לכולם, נתראה מחר.", "Thiss is a tset."] {
            let mut found = Vec::new();
            for _ in 0..2 {
                let mut full = ctx.run_ui(Default::default(), |ui| {
                    let g = rtl_galley(ui.painter(), text, FontId::proportional(15.0), TEXT(), 400.0, true);
                    found = misspelled_spans(&g, "").into_iter().map(|s| s.word).collect();
                });
                full.textures_delta.clear();
            }
            words.push(found);
        }
        // only where Windows has both dictionaries (it does on this PC)
        if crate::spell::misspelled("שלומ") {
            assert_eq!(words[0], vec!["שלומ".to_string()]);
        }
        if crate::spell::misspelled("tset") {
            assert_eq!(words[1], vec!["Thiss".to_string(), "tset".to_string()]);
        }
    }

    #[test]
    fn phone_numbers_look_like_whatsapps() {
        assert_eq!(phone_format("972501234567"), "+972 50-123-4567");
        assert_eq!(phone_format("97231234567"), "+972 3-123-4567");
        assert_eq!(phone_format("15551234567"), "+1 (555) 123-4567");
        assert_eq!(phone_format("447700900123"), "+44 7700 900123");
        assert_eq!(phone_format("4915123456789"), "+49 151 234 56789");
        assert_eq!(phone_format("12345"), "+12345");
        // inside Hebrew the number stays in one piece, "+" first
        let shown: String = on_screen(&format!("שלום {} מה", phone_display("972501234567"))).chars().filter(|c| !matches!(c, '\u{2066}'..='\u{2069}')).collect();
        assert!(shown.contains("+972 50-123-4567"), "{shown}");
    }

    #[test]
    fn mentions_become_coloured_links_without_underline() {
        let text = "hi \u{2068}@Dana Levi\u{2069} and \u{2066}@+972 50-000-0000\u{2069}!";
        let (chars, mut styles) = super::super::rich::parse(text);
        let mut links = Vec::new();
        super::super::rich::find_mentions(&chars, &mut styles, &mut links);
        assert_eq!(links, vec!["mention:0".to_string(), "mention:1".to_string()]);
        let at = chars.iter().position(|&c| c == 'D').unwrap();
        assert!(styles[at].mention && styles[at].link == 1);
        assert_eq!(styles[0].link, 0);
    }

    #[test]
    fn hebrew_reads_right_to_left_on_screen() {
        // Expected strings are what you see left to right.
        assert_eq!(on_screen("שלום עולם"), "םלוע םולש");
        assert_eq!(on_screen("hello"), "hello");
        assert_eq!(on_screen("נפגשים ב-8 ב Starbucks"), "Starbucks ב 8-ב םישגפנ");
        assert_eq!(on_screen("hello שלום world"), "hello םולש world");
        assert_eq!(on_screen("היי, מה קורה?"), "?הרוק המ ,ייה");
        assert_eq!(on_screen("שלום 123 עולם"), "םלוע 123 םולש");
        assert_eq!(on_screen("דנה כהן"), "ןהכ הנד");
        // a direction mark decides, whatever word comes first
        assert_eq!(on_screen("\u{200f}Claude עונה").replace('\u{200f}', ""), "הנוע Claude");
        // a wrapped line of a Hebrew message stays right to left when it starts with an English word
        assert_eq!(screen_pieces("WhatsApp חדש", base_level("זה הכול עם")).concat(), "שדח WhatsApp");
    }

    #[test]
    fn wrapped_hebrew_keeps_line_order() {
        let ctx = egui::Context::default();
        setup_style(&ctx);
        let mut rows: Vec<String> = Vec::new();
        for _ in 0..2 {
            let mut full = ctx.run_ui(Default::default(), |ui| {
                let g = rtl_galley(ui.painter(), "אחת שתיים שלוש ארבע חמש שש", FontId::proportional(15.0), TEXT(), 90.0, false);
                rows = g
                    .rows
                    .iter()
                    .map(|r| {
                        let mut gl: Vec<(f32, char)> = r.glyphs.iter().map(|g| (g.pos.x, g.chr)).collect();
                        gl.sort_by(|a, b| a.0.total_cmp(&b.0));
                        gl.into_iter().map(|(_, c)| c).collect::<String>()
                    })
                    .collect();
            });
            full.textures_delta.clear();
        }
        assert!(rows.len() >= 2, "{rows:?}");
        // First line on screen holds the first words, read right to left.
        assert!(rows[0].ends_with("תחא"), "{rows:?}");
        assert!(rows.last().unwrap().starts_with("שש"), "{rows:?}");
    }

    #[test]
    fn pieces_keep_every_character() {
        for s in ["שלום (עולם) 123", "mixed עברית and English!", "?מה קורה", "מעולה 🚗 נתראה"] {
            let joined: String = screen_pieces(s, base_level(s)).concat();
            assert_eq!(joined.chars().count(), s.chars().count(), "{s}");
        }
    }

    #[test]
    fn rtl_starts_detected_by_first_letter() {
        assert!(starts_rtl("123 שלום"));
        assert!(!starts_rtl("hi שלום"));
    }
}
