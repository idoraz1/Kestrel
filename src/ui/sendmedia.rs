//! The screen for sending photos and files, like WhatsApp's: a large preview,
//! a caption for each file, a strip with every file and "+" to add more, and
//! photo edits (crop & rotate, draw, text, undo). Edits are baked into a new
//! JPEG only when you press Send; the original file is never changed.

use super::*;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tool {
    None,
    Crop,
    Draw,
    Text,
}

#[derive(Clone)]
struct PenStroke {
    /// Points in the source photo, 0..1 on each axis.
    pts: Vec<Pos2>,
    color: Color32,
    /// Thickness as a fraction of the photo's short side.
    width: f32,
}

#[derive(Clone)]
struct TextMark {
    /// Centre, in the source photo (0..1).
    pos: Pos2,
    text: String,
    color: Color32,
    /// Height as a fraction of the photo's short side.
    size: f32,
}

#[derive(Clone, Default)]
struct Edits {
    /// Quarter turns clockwise.
    rot: u8,
    /// Crop in the rotated photo (0..1), None = whole photo.
    crop: Option<Rect>,
    strokes: Vec<PenStroke>,
    texts: Vec<TextMark>,
}

impl Edits {
    fn is_empty(&self) -> bool {
        self.rot % 4 == 0 && self.crop.is_none() && self.strokes.is_empty() && self.texts.iter().all(|t| t.text.trim().is_empty())
    }
}

pub(super) struct Item {
    pub path: PathBuf,
    pub caption: String,
    edits: Edits,
    undo: Vec<Edits>,
    image: bool,
}

pub(super) struct SendMedia {
    pub items: Vec<Item>,
    pub cur: usize,
    tool: Tool,
    color: Color32,
    pen: f32,
    sel_text: Option<usize>,
    drag: Option<Drag>,
    focus_caption: bool,
    /// Send photos in HD (bigger, sharper, slower to send) — WhatsApp's HD switch.
    pub hd: bool,
    /// "New sticker": each photo goes out as a sticker (512×512 WebP), no caption.
    pub sticker: bool,
}

#[derive(Clone, Copy)]
enum Drag {
    Pen,
    Text(usize, Vec2),
    Crop(Handle, Rect, Pos2),
}

#[derive(Clone, Copy)]
enum Handle {
    Move,
    L,
    R,
    T,
    B,
    Lt,
    Rt,
    Lb,
    Rb,
}

const COLORS: [Color32; 8] = [
    Color32::WHITE,
    Color32::BLACK,
    Color32::from_rgb(0xFF, 0x3B, 0x30),
    Color32::from_rgb(0xFF, 0x95, 0x00),
    Color32::from_rgb(0xFF, 0xCC, 0x00),
    Color32::from_rgb(0x34, 0xC7, 0x59),
    Color32::from_rgb(0x0A, 0x84, 0xFF),
    Color32::from_rgb(0xAF, 0x52, 0xDE),
];
const PENS: [f32; 3] = [0.006, 0.012, 0.024];
const FULL: Rect = Rect { min: Pos2::ZERO, max: Pos2::new(1.0, 1.0) };

pub(super) fn is_video(p: &Path) -> bool {
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    matches!(ext.as_str(), "mp4" | "mov" | "m4v" | "3gp" | "webm" | "mkv" | "avi" | "wmv")
}

fn is_editable(p: &Path) -> bool {
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "bmp")
}

/// Source photo (0..1) → rotated photo (0..1).
fn to_rot(p: Pos2, rot: u8) -> Pos2 {
    match rot % 4 {
        1 => Pos2::new(1.0 - p.y, p.x),
        2 => Pos2::new(1.0 - p.x, 1.0 - p.y),
        3 => Pos2::new(p.y, 1.0 - p.x),
        _ => p,
    }
}

/// Rotated photo (0..1) → source photo (0..1).
fn from_rot(p: Pos2, rot: u8) -> Pos2 {
    match rot % 4 {
        1 => Pos2::new(p.y, 1.0 - p.x),
        2 => Pos2::new(1.0 - p.x, 1.0 - p.y),
        3 => Pos2::new(1.0 - p.y, p.x),
        _ => p,
    }
}

impl SendMedia {
    pub fn new(files: Vec<PathBuf>, hd: bool) -> Self {
        let mut s = SendMedia { items: Vec::new(), cur: 0, tool: Tool::None, color: COLORS[2], pen: PENS[1], sel_text: None, drag: None, focus_caption: true, hd, sticker: false };
        for f in files {
            s.add(f);
        }
        s.cur = 0;
        s
    }

    pub fn add(&mut self, path: PathBuf) {
        if self.items.len() >= 30 || self.items.iter().any(|i| i.path == path) {
            return;
        }
        let image = is_editable(&path);
        self.items.push(Item { path, caption: String::new(), edits: Edits::default(), undo: Vec::new(), image });
        self.cur = self.items.len() - 1;
        self.tool = Tool::None;
        self.sel_text = None;
    }

    /// Dev screenshots: a pen stroke and a text on the current photo.
    pub fn demo_edits(&mut self) {
        self.tool = Tool::Text;
        let it = &mut self.items[self.cur];
        it.edits.strokes.push(PenStroke { pts: (0..24).map(|i| Pos2::new(0.15 + i as f32 * 0.025, 0.62 + (i as f32 * 0.5).sin() * 0.05)).collect(), color: COLORS[4], width: 0.012 });
        it.edits.texts.push(TextMark { pos: Pos2::new(0.5, 0.25), text: "שקיעה Sunset".into(), color: Color32::WHITE, size: 0.08 });
        it.undo.push(Edits::default());
        it.caption = "Look at this".into();
        self.sel_text = Some(0);
        self.focus_caption = false;
    }

    /// Esc: leave the current tool first, then close. Returns true to close.
    pub fn escape(&mut self) -> bool {
        if self.tool != Tool::None {
            self.tool = Tool::None;
            self.sel_text = None;
            false
        } else {
            true
        }
    }

    fn item(&mut self) -> &mut Item {
        &mut self.items[self.cur]
    }

    fn checkpoint(&mut self) {
        let it = self.item();
        let e = it.edits.clone();
        it.undo.push(e);
        if it.undo.len() > 60 {
            it.undo.remove(0);
        }
    }

    fn rotate(&mut self) {
        self.checkpoint();
        let e = &mut self.item().edits;
        e.rot = (e.rot + 1) % 4;
        // The crop turns with the photo.
        if let Some(c) = e.crop {
            let a = to_rot(c.min, 1);
            let b = to_rot(c.max, 1);
            e.crop = Some(Rect::from_two_pos(a, b));
        }
    }
}

impl KestrelApp {
    pub(super) fn add_files_to_send(&mut self, files: Vec<PathBuf>) {
        match &mut self.send_media {
            Some(sm) => files.into_iter().for_each(|f| sm.add(f)),
            None if !files.is_empty() => self.send_media = Some(SendMedia::new(files, self.core.cfg().hd_photos)),
            None => {}
        }
    }

    /// Attach → "New sticker": pick a photo, edit it on the send screen, send it as a sticker.
    pub(super) fn new_sticker(&self) {
        let done = self.done_tx.clone();
        std::thread::spawn(move || {
            let Some(file) = rfd::FileDialog::new().add_filter(tr("Photos"), &["jpg", "jpeg", "png", "webp", "bmp"]).pick_file() else { return };
            let _ = done.send(Box::new(move |app: &mut KestrelApp| {
                let mut sm = SendMedia::new(vec![file], false);
                sm.sticker = true;
                app.send_media = Some(sm);
            }));
        });
    }

    fn pick_more_files(&self) {
        let done = self.done_tx.clone();
        std::thread::spawn(move || {
            if let Some(files) = rfd::FileDialog::new().pick_files() {
                let _ = done.send(Box::new(move |app: &mut KestrelApp| app.add_files_to_send(files)));
            }
        });
    }

    /// Draws the send screen over the conversation. Returns false once it is closed.
    pub(super) fn send_media_ui(&mut self, ui: &mut egui::Ui, jid: &str, name: &str) {
        let Some(mut sm) = self.send_media.take() else { return };
        if sm.items.is_empty() {
            return;
        }
        sm.cur = sm.cur.min(sm.items.len() - 1);
        let mut close = false;
        let mut send = false;
        let ctx = ui.ctx().clone();
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0, BG());
        let top = Rect::from_min_size(full.min, Vec2::new(full.width(), 60.0));
        let bottom = Rect::from_min_max(Pos2::new(full.left(), full.bottom() - 150.0), full.max);
        let tools_h = if sm.tool != Tool::None && sm.items[sm.cur].image { 46.0 } else { 0.0 };
        let stage = Rect::from_min_max(Pos2::new(full.left() + 30.0, top.bottom() + 12.0), Pos2::new(full.right() - 30.0, bottom.top() - 10.0 - tools_h));
        let tools_row = Rect::from_min_max(Pos2::new(full.left(), stage.bottom() + 4.0), Pos2::new(full.right(), stage.bottom() + 4.0 + tools_h));
        let image = sm.items[sm.cur].image;

        // ---------------- stage
        if image {
            self.edit_stage(ui, &mut sm, stage);
        } else if is_video(&sm.items[sm.cur].path) {
            let path = sm.items[sm.cur].path.clone();
            self.preview_video(ui, &path, stage);
        } else {
            let it = &sm.items[sm.cur];
            let pdf_tex = if crate::pdf::is_pdf(&it.path) {
                match self.media.pdf_first_page(&ctx, &it.path) {
                    Some(Tex::Ready(t)) => Some(t.clone()),
                    _ => None,
                }
            } else {
                None
            };
            let p = ui.painter();
            let n = it.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let size = std::fs::metadata(&it.path).map(|m| m.len()).unwrap_or(0);
            let ext = it.path.extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default();
            match pdf_tex {
                Some(t) => {
                    let ts = t.resolution_vec2();
                    let k = ((stage.height() - 70.0) / ts.y).min((stage.width() * 0.6) / ts.x).min(1.0);
                    let r = Rect::from_center_size(stage.center() - Vec2::new(0.0, 30.0), ts * k);
                    p.rect_filled(r.translate(Vec2::new(0.0, 3.0)), 4, Color32::from_black_alpha(60));
                    egui::Image::from_texture(&t).paint_at(ui, r);
                    let g = truncated(p, &n, FontId::proportional(15.0), TEXT(), stage.width() - 40.0);
                    p.galley(Pos2::new(stage.center().x - g.size().x / 2.0, r.bottom() + 14.0), g, TEXT());
                }
                None => {
                    let c = stage.center() - Vec2::new(0.0, 40.0);
                    p.rect_filled(Rect::from_center_size(c, Vec2::new(110.0, 130.0)), 10, RAISED());
                    paint_icon(p, Icon::Doc, Rect::from_center_size(c - Vec2::new(0.0, 10.0), Vec2::splat(46.0)), MUTED());
                    p.text(c + Vec2::new(0.0, 40.0), Align2::CENTER_CENTER, &ext, FontId::proportional(12.0), MUTED());
                    let g = truncated(p, &n, FontId::proportional(16.0), TEXT(), stage.width() - 40.0);
                    p.galley(Pos2::new(stage.center().x - g.size().x / 2.0, c.y + 84.0), g, TEXT());
                    let line = [tr("No preview available").to_string(), human_size(size)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ·  ");
                    bidi_text(p, Pos2::new(stage.center().x, c.y + 116.0), Align2::CENTER_CENTER, &line, FontId::proportional(13.0), MUTED());
                }
            }
        }

        // ---------------- tool options (colours, pen size, text, rotate)
        if tools_h > 0.0 {
            let mut row = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_center_size(tools_row.center(), Vec2::new(tools_row.width().min(760.0), 40.0))).layout(Layout::left_to_right(Align::Center)));
            row.spacing_mut().item_spacing.x = 6.0;
            match sm.tool {
                Tool::Crop => {
                    row.add_space(((row.available_width() - 330.0) / 2.0).max(0.0));
                    if btn(&mut row, &format!("⟳  {}", tr("Rotate"))).clicked() {
                        sm.rotate();
                    }
                    if btn(&mut row, tr("Reset")).clicked() {
                        sm.checkpoint();
                        let e = &mut sm.item().edits;
                        e.crop = None;
                        e.rot = 0;
                    }
                    if primary_button(&mut row, tr("Done")).clicked() {
                        sm.tool = Tool::None;
                    }
                }
                Tool::Draw | Tool::Text => {
                    let text_mode = sm.tool == Tool::Text;
                    let field_w = if text_mode { 260.0 } else { 0.0 };
                    row.add_space(((row.available_width() - (COLORS.len() as f32 * 30.0 + 110.0 + field_w)) / 2.0).max(0.0));
                    for c in COLORS {
                        let (r, resp) = row.allocate_exact_size(Vec2::splat(24.0), Sense::click());
                        let on = sm.color == c;
                        row.painter().circle_filled(r.center(), if on { 11.0 } else { 9.0 }, c);
                        row.painter().circle_stroke(r.center(), if on { 11.0 } else { 9.0 }, Stroke::new(if on { 2.5 } else { 1.0 }, if on { ACCENT() } else { LINE() }));
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            sm.color = c;
                            if let (Tool::Text, Some(i)) = (sm.tool, sm.sel_text) {
                                sm.checkpoint();
                                if let Some(t) = sm.item().edits.texts.get_mut(i) {
                                    t.color = c;
                                }
                            }
                        }
                    }
                    row.add_space(10.0);
                    if text_mode {
                        match sm.sel_text {
                            Some(i) if i < sm.items[sm.cur].edits.texts.len() => {
                                let id = uid(("sm_text", sm.cur, i));
                                let t = &mut sm.items[sm.cur].edits.texts[i];
                                let hint = gal(&row, tr("Type text"), 14.0, MUTED());
                                let r = edit_box(&mut row, &mut t.text, id, Lines::One, 14.0, |t| t.hint_text(hint).desired_width(field_w).margin(Margin::symmetric(10, 6))).response();
                                if !r.has_focus() && t.text.is_empty() && !r.lost_focus() {
                                    r.request_focus();
                                }
                                for (k, s) in [0.05f32, 0.08, 0.13].into_iter().enumerate() {
                                    let size = [12.0, 15.0, 19.0][k];
                                    let on = (t.size - s).abs() < 0.001;
                                    if row.add(egui::Button::new(RichText::new("A").size(size).color(if on { ACCENT() } else { TEXT() })).frame(false)).clicked() {
                                        t.size = s;
                                    }
                                }
                            }
                            _ => {
                                label(&mut row, tr("Click on the photo to add text"), 13.0, MUTED());
                            }
                        }
                    } else {
                        for (k, w) in PENS.iter().enumerate() {
                            let (r, resp) = row.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                            let on = (sm.pen - w).abs() < 0.0001;
                            if on {
                                row.painter().circle_filled(r.center(), 12.0, RAISED());
                            }
                            row.painter().circle_filled(r.center(), [2.5, 4.0, 6.5][k], TEXT());
                            if resp.clicked() {
                                sm.pen = *w;
                            }
                        }
                    }
                }
                Tool::None => {}
            }
        }

        // ---------------- top bar: close + tools
        let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(top.shrink2(Vec2::new(16.0, 12.0))).layout(row_layout()));
        if icon_button(&mut bar, Icon::Close, tr("Close")).clicked() {
            close = true;
        }
        let it_name = if sm.sticker { tr("New sticker").to_string() } else { sm.items[sm.cur].path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default() };
        let g = truncated(bar.painter(), &it_name, FontId::proportional(14.0), MUTED(), (top.width() / 2.0 - 170.0).max(40.0));
        bar.add(egui::Label::new(g));
        if image {
            let mut mid = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_center_size(top.center(), Vec2::new(5.0 * 40.0, 40.0))).layout(Layout::left_to_right(Align::Center)));
            mid.spacing_mut().item_spacing.x = 6.0;
            for (icon, tool, tip) in [(Icon::Crop, Tool::Crop, "Crop and rotate"), (Icon::Pen, Tool::Draw, "Draw"), (Icon::Text, Tool::Text, "Add text")] {
                if tool_button(&mut mid, icon, sm.tool == tool, tr(tip)).clicked() {
                    sm.tool = if sm.tool == tool { Tool::None } else { tool };
                    sm.sel_text = None;
                }
            }
            let can_undo = !sm.items[sm.cur].undo.is_empty();
            let r = mid.add_enabled_ui(can_undo, |ui| tool_button(ui, Icon::Undo, false, tr("Undo"))).inner;
            if r.clicked() || (can_undo && ctx.input(|i| i.modifiers.command && i.key_pressed(Key::Z)) && ctx.memory(|m| m.focused().is_none())) {
                if let Some(e) = sm.item().undo.pop() {
                    sm.item().edits = e;
                    sm.sel_text = None;
                }
            }
            if tool_button(&mut mid, Icon::Rotate, false, tr("Rotate")).clicked() {
                sm.rotate();
            }
        }

        // HD / SD switch for photos, top right like WhatsApp (stickers are always 512×512)
        if sm.items.iter().any(|i| i.image) && !sm.sticker {
            let r = Rect::from_center_size(Pos2::new(top.right() - 46.0, top.center().y), Vec2::new(48.0, 28.0));
            let resp = ui.interact(r, uid("sm_hd"), Sense::click());
            let p = ui.painter();
            if sm.hd {
                p.rect_filled(r, 6, ACCENT());
            } else {
                p.rect_stroke(r, 6, Stroke::new(1.5, if resp.hovered() { TEXT() } else { MUTED() }), egui::StrokeKind::Inside);
            }
            p.text(r.center(), Align2::CENTER_CENTER, if sm.hd { "HD" } else { "SD" }, FontId::proportional(13.5), if sm.hd { ON_ACCENT() } else { TEXT() });
            let tip = if sm.hd { tr("HD quality: sharper photos, larger files") } else { tr("Standard quality: faster to send") };
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).tip(tip).clicked() {
                sm.hd = !sm.hd;
            }
        }

        // ---------------- caption + strip + send
        let cap_rect = Rect::from_center_size(Pos2::new(bottom.center().x, bottom.top() + 26.0), Vec2::new(bottom.width().min(680.0) - 40.0, 44.0));
        let mut cap = ui.new_child(egui::UiBuilder::new().max_rect(cap_rect).layout(Layout::top_down(Align::Min)));
        let cap_id = uid(("sm_caption", sm.cur));
        let editing_text = sm.tool == Tool::Text && sm.sel_text.is_some();
        let cur = sm.cur;
        let hint = gal(&cap, tr(if sm.sticker { "Stickers have no caption" } else { "Add a caption" }), 15.0, MUTED());
        if sm.sticker {
            sm.items[cur].caption.clear();
        }
        if sm.sticker {
            cap.disable();
        }
        let r = edit_box(&mut cap, &mut sm.items[cur].caption, cap_id, Lines::One, 15.0, |t| {
            t.hint_text(hint).desired_width(f32::INFINITY).margin(Margin::symmetric(14, 10)).background_color(RAISED())
        })
        .response();
        if sm.focus_caption && !editing_text {
            r.request_focus();
            sm.focus_caption = false;
        }
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift) {
            send = true;
        }

        // strip
        let strip_y = bottom.top() + 62.0;
        let thumb = 54.0;
        let n = sm.items.len();
        let strip_w = (n as f32 + 1.0) * (thumb + 8.0);
        let mut x = bottom.center().x - strip_w / 2.0;
        let mut remove: Option<usize> = None;
        let mut pick: Option<usize> = None;
        for i in 0..n {
            let r = Rect::from_min_size(Pos2::new(x, strip_y), Vec2::splat(thumb));
            let resp = ui.interact(r, uid(("sm_thumb", i)), Sense::click());
            let p = ui.painter();
            let path = sm.items[i].path.clone();
            let tex = if sm.items[i].image || path.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif")) {
                match self.media.file(&ctx, &path) {
                    Some(Tex::Ready(t)) => Some(t.clone()),
                    _ => None,
                }
            } else if crate::pdf::is_pdf(&path) {
                match self.media.pdf_first_page(&ctx, &path) {
                    Some(Tex::Ready(t)) => Some(t.clone()),
                    _ => None,
                }
            } else if is_video(&path) {
                match self.media.video_thumb(&ctx, &path) {
                    Some(Tex::Ready(t)) => Some(t.clone()),
                    _ => None,
                }
            } else {
                None
            };
            match tex {
                Some(t) => {
                    let ts = t.resolution_vec2();
                    // centre-crop to a square
                    let s = ts.x.min(ts.y);
                    let uv = Rect::from_center_size(Pos2::new(0.5, 0.5), Vec2::new(s / ts.x, s / ts.y));
                    egui::Image::from_texture(&t).uv(uv).corner_radius(6).paint_at(ui, r);
                }
                None => {
                    p.rect_filled(r, 6, RAISED());
                    paint_icon(p, Icon::Doc, r.shrink(16.0), MUTED());
                }
            }
            let p = ui.painter();
            if i == sm.cur {
                p.rect_stroke(r, 6, Stroke::new(2.5, ACCENT()), egui::StrokeKind::Outside);
            }
            if resp.hovered() {
                let xr = Rect::from_center_size(r.right_top() + Vec2::new(-10.0, 10.0), Vec2::splat(16.0));
                p.circle_filled(xr.center(), 8.0, Color32::from_black_alpha(170));
                paint_icon(p, Icon::Close, xr.shrink(4.0), Color32::WHITE);
                if resp.clicked() && resp.interact_pointer_pos().is_some_and(|pp| xr.expand(2.0).contains(pp)) {
                    remove = Some(i);
                } else if resp.clicked() {
                    pick = Some(i);
                }
            }
            x += thumb + 8.0;
        }
        let plus = Rect::from_min_size(Pos2::new(x, strip_y), Vec2::splat(thumb));
        let presp = ui.interact(plus, uid("sm_plus"), Sense::click());
        ui.painter().rect_stroke(plus, 6, Stroke::new(1.0, if presp.hovered() { TEXT() } else { MUTED() }), egui::StrokeKind::Inside);
        paint_icon(ui.painter(), Icon::Plus, Rect::from_center_size(plus.center(), Vec2::splat(18.0)), if presp.hovered() { TEXT() } else { MUTED() });
        if presp.tip(tr("Add file")).clicked() {
            self.pick_more_files();
        }
        // send button
        let sc = Pos2::new(if he() { bottom.left() + 52.0 } else { bottom.right() - 52.0 }, strip_y + thumb / 2.0);
        let sresp = ui.interact(Rect::from_center_size(sc, Vec2::splat(56.0)), uid("sm_send"), Sense::click());
        ui.painter().circle_filled(sc, 28.0, if sresp.hovered() { ACCENT().gamma_multiply(0.85) } else { ACCENT() });
        paint_icon(ui.painter(), Icon::Send, Rect::from_center_size(sc, Vec2::splat(22.0)), ON_ACCENT());
        if n > 1 {
            let bc = sc + Vec2::new(20.0, -20.0);
            ui.painter().circle_filled(bc, 11.0, SURFACE());
            ui.painter().text(bc, Align2::CENTER_CENTER, n.to_string(), FontId::proportional(12.0), TEXT());
        }
        if sresp.tip(format!("{} {name}", tr("Send to"))).clicked() {
            send = true;
        }
        if let Some(i) = pick {
            sm.cur = i;
            sm.tool = Tool::None;
            sm.sel_text = None;
            sm.focus_caption = true;
        }
        if let Some(i) = remove {
            sm.items.remove(i);
            if sm.items.is_empty() {
                close = true;
            } else {
                sm.cur = sm.cur.min(sm.items.len() - 1);
            }
        }

        if send {
            let jobs: Vec<(PathBuf, String, Option<Edits>)> = sm
                .items
                .iter()
                .map(|it| (it.path.clone(), it.caption.trim().to_string(), (it.image && !it.edits.is_empty()).then(|| it.edits.clone())))
                .collect();
            let (core, j, out) = (self.core.clone(), jid.to_string(), self.core.data_dir.join("outgoing"));
            let (hd, sticker) = (sm.hd, sm.sticker);
            // of several, the first one is the answer
            let mut quote = self.reply_to.take().map(Box::new);
            self.spawn(async move {
                for (path, caption, edits) in jobs {
                    let path = match edits {
                        Some(e) => {
                            let o = out.clone();
                            tokio::task::spawn_blocking(move || bake(&path, &e, &o)).await??
                        }
                        None => path,
                    };
                    core.send_file_opts(Actor::Human, &j, &path, &caption, crate::wa::SendOpts { hd, sticker, quote: quote.take(), ..Default::default() }).await?;
                }
                Ok(())
            });
            self.scroll_bottom = true;
            self.av.preview = None;
            return;
        }
        if close {
            self.av.preview = None;
        } else {
            self.send_media = Some(sm);
        }
    }

    /// The photo with its edits, and the mouse handling for the current tool.
    fn edit_stage(&mut self, ui: &mut egui::Ui, sm: &mut SendMedia, stage: Rect) {
        let ctx = ui.ctx().clone();
        let path = sm.items[sm.cur].path.clone();
        let t = match self.media.file(&ctx, &path) {
            Some(Tex::Ready(t)) => t.clone(),
            Some(Tex::Failed(e)) => {
                bidi_text(ui.painter(), stage.center(), Align2::CENTER_CENTER, &i18n::tr_any(e), FontId::proportional(14.0), DANGER);
                return;
            }
            _ => {
                super::bidi_text(ui.painter(), stage.center(), Align2::CENTER_CENTER, tr("Loading…"), FontId::proportional(14.0), MUTED());
                return;
            }
        };
        let [tw, th] = t.resolution();
        let (w, h) = (tw as f32, th as f32);
        let cropping = sm.tool == Tool::Crop;
        let e = sm.items[sm.cur].edits.clone();
        let rot = e.rot;
        let (rw, rh) = if rot % 2 == 1 { (h, w) } else { (w, h) };
        let c = if cropping { FULL } else { e.crop.unwrap_or(FULL) };
        let (cw, ch) = (rw * c.width(), rh * c.height());
        let pad = if cropping { 24.0 } else { 0.0 };
        let k = ((stage.width() - pad * 2.0) / cw).min((stage.height() - pad * 2.0) / ch).min(3.0);
        let view = Rect::from_center_size(stage.center(), Vec2::new(cw * k, ch * k));
        let ruv_to_screen = |p: Pos2| view.min + (p - c.min) / c.size() * view.size();
        let screen_to_ruv = |s: Pos2| c.min + (s - view.min) / view.size() * c.size();
        let src_to_screen = |p: Pos2| ruv_to_screen(to_rot(p, rot));
        let screen_to_src = |s: Pos2| from_rot(screen_to_ruv(s), rot);
        let short_px = w.min(h) * k;

        // photo
        let mut mesh = egui::Mesh::with_texture(t.id());
        let corners = [view.left_top(), view.right_top(), view.right_bottom(), view.left_bottom()];
        let ruvs = [c.left_top(), c.right_top(), c.right_bottom(), c.left_bottom()];
        for i in 0..4 {
            mesh.vertices.push(egui::epaint::Vertex { pos: corners[i], uv: from_rot(ruvs[i], rot), color: Color32::WHITE });
        }
        mesh.indices = vec![0, 1, 2, 0, 2, 3];
        ui.painter().add(egui::Shape::mesh(mesh));

        // drawings and text, clipped to the photo
        let p = ui.painter_at(view);
        for s in &e.strokes {
            let pts: Vec<Pos2> = s.pts.iter().map(|q| src_to_screen(*q)).collect();
            let width = (s.width * short_px).max(1.0);
            if pts.len() == 1 {
                p.circle_filled(pts[0], width / 2.0, s.color);
            } else {
                p.add(egui::Shape::line(pts.clone(), Stroke::new(width, s.color)));
                for q in &pts {
                    p.circle_filled(*q, width / 2.0, s.color);
                }
            }
        }
        let mut text_rects: Vec<(usize, Rect)> = Vec::new();
        for (i, tm) in e.texts.iter().enumerate() {
            let shown = if tm.text.is_empty() && sm.sel_text == Some(i) { "|" } else { tm.text.as_str() };
            let font = FontId::proportional((tm.size * short_px).max(6.0));
            let g = line_galley(&p, shown, font.clone(), tm.color);
            let center = src_to_screen(tm.pos);
            let at = center - g.size() / 2.0;
            let shadow = line_galley(&p, shown, font, Color32::from_black_alpha(110));
            p.galley(at + Vec2::splat((tm.size * short_px * 0.04).max(1.0)), shadow, Color32::from_black_alpha(110));
            p.galley(at, g.clone(), tm.color);
            let r = Rect::from_min_size(at, g.size()).expand(4.0);
            if sm.sel_text == Some(i) && sm.tool == Tool::Text {
                p.rect_stroke(r, 4, Stroke::new(1.5, Color32::WHITE), egui::StrokeKind::Outside);
            }
            text_rects.push((i, r));
        }

        // crop overlay
        let cr = e.crop.unwrap_or(FULL);
        if cropping {
            let sr = Rect::from_two_pos(ruv_to_screen(cr.min), ruv_to_screen(cr.max));
            let dim = Color32::from_black_alpha(150);
            let pp = ui.painter();
            pp.rect_filled(Rect::from_min_max(view.min, Pos2::new(view.right(), sr.top())), 0, dim);
            pp.rect_filled(Rect::from_min_max(Pos2::new(view.left(), sr.bottom()), view.max), 0, dim);
            pp.rect_filled(Rect::from_min_max(Pos2::new(view.left(), sr.top()), Pos2::new(sr.left(), sr.bottom())), 0, dim);
            pp.rect_filled(Rect::from_min_max(Pos2::new(sr.right(), sr.top()), Pos2::new(view.right(), sr.bottom())), 0, dim);
            pp.rect_stroke(sr, 0, Stroke::new(1.5, Color32::WHITE), egui::StrokeKind::Middle);
            for f in [1.0 / 3.0, 2.0 / 3.0] {
                let x = sr.left() + sr.width() * f;
                let y = sr.top() + sr.height() * f;
                pp.line_segment([Pos2::new(x, sr.top()), Pos2::new(x, sr.bottom())], Stroke::new(1.0, Color32::from_white_alpha(90)));
                pp.line_segment([Pos2::new(sr.left(), y), Pos2::new(sr.right(), y)], Stroke::new(1.0, Color32::from_white_alpha(90)));
            }
            let l = 18.0;
            let s = Stroke::new(4.0, Color32::WHITE);
            for (corner, dx, dy) in [(sr.left_top(), 1.0, 1.0), (sr.right_top(), -1.0, 1.0), (sr.left_bottom(), 1.0, -1.0), (sr.right_bottom(), -1.0, -1.0)] {
                pp.line_segment([corner, corner + Vec2::new(l * dx, 0.0)], s);
                pp.line_segment([corner, corner + Vec2::new(0.0, l * dy)], s);
            }
        }

        // mouse
        let resp = ui.interact(stage, uid("sm_stage"), Sense::click_and_drag());
        let pos = resp.interact_pointer_pos().or(resp.hover_pos());
        let hit_text = |p: Pos2| text_rects.iter().rev().find(|(_, r)| r.contains(p)).map(|(i, _)| *i);
        if let Some(pp) = resp.hover_pos() {
            match sm.tool {
                Tool::Draw => ctx.set_cursor_icon(egui::CursorIcon::Crosshair),
                Tool::Text if hit_text(pp).is_none() && view.contains(pp) => ctx.set_cursor_icon(egui::CursorIcon::Text),
                _ if hit_text(pp).is_some() => ctx.set_cursor_icon(egui::CursorIcon::Grab),
                _ => {}
            }
        }
        if resp.drag_started() {
            if let Some(pp) = resp.interact_pointer_pos() {
                match sm.tool {
                    Tool::Crop => {
                        let sr = Rect::from_two_pos(ruv_to_screen(cr.min), ruv_to_screen(cr.max));
                        let near = |a: f32, b: f32| (a - b).abs() < 14.0;
                        let (l, r, t, b) = (near(pp.x, sr.left()), near(pp.x, sr.right()), near(pp.y, sr.top()), near(pp.y, sr.bottom()));
                        let handle = match (l, r, t, b) {
                            (true, _, true, _) => Some(Handle::Lt),
                            (_, true, true, _) => Some(Handle::Rt),
                            (true, _, _, true) => Some(Handle::Lb),
                            (_, true, _, true) => Some(Handle::Rb),
                            (true, ..) => Some(Handle::L),
                            (_, true, ..) => Some(Handle::R),
                            (_, _, true, _) => Some(Handle::T),
                            (_, _, _, true) => Some(Handle::B),
                            _ if sr.contains(pp) => Some(Handle::Move),
                            _ => None,
                        };
                        if let Some(hd) = handle {
                            sm.checkpoint();
                            sm.drag = Some(Drag::Crop(hd, cr, screen_to_ruv(pp)));
                        }
                    }
                    Tool::Draw if view.contains(pp) => {
                        sm.checkpoint();
                        let (color, width) = (sm.color, sm.pen);
                        sm.item().edits.strokes.push(PenStroke { pts: vec![screen_to_src(pp)], color, width });
                        sm.drag = Some(Drag::Pen);
                    }
                    _ => {
                        if let Some(i) = hit_text(pp) {
                            sm.checkpoint();
                            let off = sm.items[sm.cur].edits.texts[i].pos - screen_to_src(pp);
                            sm.drag = Some(Drag::Text(i, off));
                            sm.sel_text = Some(i);
                        }
                    }
                }
            }
        }
        if resp.dragged() {
            if let Some(pp) = pos {
                match sm.drag {
                    Some(Drag::Pen) => {
                        let q = screen_to_src(pp);
                        if let Some(s) = sm.item().edits.strokes.last_mut() {
                            let last = *s.pts.last().unwrap_or(&q);
                            if src_to_screen(last).distance(pp) > 1.5 {
                                s.pts.push(q);
                            }
                        }
                    }
                    Some(Drag::Text(i, off)) => {
                        let q = screen_to_src(pp) + off;
                        if let Some(t) = sm.item().edits.texts.get_mut(i) {
                            t.pos = Pos2::new(q.x.clamp(0.0, 1.0), q.y.clamp(0.0, 1.0));
                        }
                    }
                    Some(Drag::Crop(hd, start, from)) => {
                        let now = screen_to_ruv(pp);
                        let d = now - from;
                        let min = 0.06;
                        let mut r = start;
                        match hd {
                            Handle::Move => {
                                let dx = d.x.clamp(-start.left(), 1.0 - start.right());
                                let dy = d.y.clamp(-start.top(), 1.0 - start.bottom());
                                r = start.translate(Vec2::new(dx, dy));
                            }
                            _ => {
                                if matches!(hd, Handle::L | Handle::Lt | Handle::Lb) {
                                    r.min.x = (start.min.x + d.x).clamp(0.0, start.max.x - min);
                                }
                                if matches!(hd, Handle::R | Handle::Rt | Handle::Rb) {
                                    r.max.x = (start.max.x + d.x).clamp(start.min.x + min, 1.0);
                                }
                                if matches!(hd, Handle::T | Handle::Lt | Handle::Rt) {
                                    r.min.y = (start.min.y + d.y).clamp(0.0, start.max.y - min);
                                }
                                if matches!(hd, Handle::B | Handle::Lb | Handle::Rb) {
                                    r.max.y = (start.max.y + d.y).clamp(start.min.y + min, 1.0);
                                }
                            }
                        }
                        let full = r.min.x <= 0.001 && r.min.y <= 0.001 && r.max.x >= 0.999 && r.max.y >= 0.999;
                        sm.item().edits.crop = (!full).then_some(r);
                    }
                    None => {}
                }
            }
        }
        if resp.drag_stopped() {
            sm.drag = None;
        }
        if resp.clicked() {
            if let Some(pp) = resp.interact_pointer_pos() {
                match (sm.tool, hit_text(pp)) {
                    (Tool::Text | Tool::None, Some(i)) => {
                        sm.tool = Tool::Text;
                        sm.sel_text = Some(i);
                    }
                    (Tool::Text, None) if view.contains(pp) => {
                        // drop empty texts, then start a new one here
                        sm.checkpoint();
                        let color = sm.color;
                        let it = sm.item();
                        it.edits.texts.retain(|t| !t.text.trim().is_empty());
                        it.edits.texts.push(TextMark { pos: screen_to_src(pp), text: String::new(), color, size: 0.08 });
                        let n = it.edits.texts.len();
                        sm.sel_text = Some(n - 1);
                    }
                    (Tool::Draw, None) if view.contains(pp) => {
                        sm.checkpoint();
                        let (color, width) = (sm.color, sm.pen);
                        sm.item().edits.strokes.push(PenStroke { pts: vec![screen_to_src(pp)], color, width });
                    }
                    _ => {}
                }
            }
        }
        if sm.tool != Tool::Text {
            let it = sm.item();
            it.edits.texts.retain(|t| !t.text.trim().is_empty());
            if sm.sel_text.is_some_and(|i| i >= sm.items[sm.cur].edits.texts.len()) {
                sm.sel_text = None;
            }
        }
    }
}

fn tool_button(ui: &mut egui::Ui, icon: Icon, on: bool, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
    let p = ui.painter();
    if on {
        p.circle_filled(rect.center(), 17.0, ACCENT());
    } else if resp.hovered() {
        p.circle_filled(rect.center(), 17.0, RAISED());
    }
    let color = if on {
        ON_ACCENT()
    } else if ui.is_enabled() {
        TEXT()
    } else {
        MUTED().gamma_multiply(0.5)
    };
    paint_icon(p, icon, rect.shrink(9.0), color);
    resp.tip(tip)
}

// ---------------------------------------------------------------- baking

/// Apply the edits to the full-size photo and save it as a new JPEG.
fn bake(src: &Path, e: &Edits, out_dir: &Path) -> anyhow::Result<PathBuf> {
    let img = media::open_oriented(src)?.to_rgba8();
    let mut img = match e.rot % 4 {
        1 => image::imageops::rotate90(&img),
        2 => image::imageops::rotate180(&img),
        3 => image::imageops::rotate270(&img),
        _ => img,
    };
    let (w, h) = (img.width() as f32, img.height() as f32);
    let short = w.min(h);
    let to_px = |p: Pos2| {
        let r = to_rot(p, e.rot);
        (r.x * w, r.y * h)
    };
    for s in &e.strokes {
        let rad = (s.width * short / 2.0).max(1.0);
        let pts: Vec<(f32, f32)> = s.pts.iter().map(|p| to_px(*p)).collect();
        if pts.len() == 1 {
            segment(&mut img, pts[0], pts[0], rad, s.color);
        }
        for win in pts.windows(2) {
            segment(&mut img, win[0], win[1], rad, s.color);
        }
    }
    let texts: Vec<&TextMark> = e.texts.iter().filter(|t| !t.text.trim().is_empty()).collect();
    if !texts.is_empty() {
        draw_texts(&mut img, &texts, short, &to_px);
    }
    if let Some(c) = e.crop {
        let x = (c.min.x * w).round().clamp(0.0, w - 1.0) as u32;
        let y = (c.min.y * h).round().clamp(0.0, h - 1.0) as u32;
        let cw = ((c.width() * w).round() as u32).clamp(1, img.width() - x);
        let ch = ((c.height() * h).round() as u32).clamp(1, img.height() - y);
        img = image::imageops::crop_imm(&img, x, y, cw, ch).to_image();
    }
    std::fs::create_dir_all(out_dir)?;
    let path = out_dir.join(format!("edited-{}.jpg", chrono::Local::now().format("%Y%m%d-%H%M%S%3f")));
    let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
    let mut f = std::io::BufWriter::new(std::fs::File::create(&path)?);
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut f, 92).encode_image(&rgb)?;
    Ok(path)
}

fn blend(px: &mut image::Rgba<u8>, c: Color32, cov: f32) {
    let a = cov * c.a() as f32 / 255.0;
    for (i, v) in [c.r(), c.g(), c.b()].into_iter().enumerate() {
        px.0[i] = (px.0[i] as f32 * (1.0 - a) + v as f32 * a).round() as u8;
    }
    px.0[3] = px.0[3].max((a * 255.0) as u8);
}

/// A round-capped line of radius `r` from `a` to `b`, anti-aliased.
fn segment(img: &mut image::RgbaImage, a: (f32, f32), b: (f32, f32), r: f32, c: Color32) {
    let (iw, ih) = (img.width() as i64, img.height() as i64);
    let x0 = ((a.0.min(b.0) - r - 1.0).floor() as i64).clamp(0, iw);
    let x1 = ((a.0.max(b.0) + r + 1.0).ceil() as i64).clamp(0, iw);
    let y0 = ((a.1.min(b.1) - r - 1.0).floor() as i64).clamp(0, ih);
    let y1 = ((a.1.max(b.1) + r + 1.0).ceil() as i64).clamp(0, ih);
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    for y in y0..y1 {
        for x in x0..x1 {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let t = if len2 > 0.0 { (((px - a.0) * dx + (py - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
            let (qx, qy) = (a.0 + t * dx, a.1 + t * dy);
            let d = ((px - qx).powi(2) + (py - qy).powi(2)).sqrt();
            let cov = (r + 0.5 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend(img.get_pixel_mut(x as u32, y as u32), c, cov);
            }
        }
    }
}

/// Text in screen order (Hebrew right to left), with Segoe UI like the editor.
fn draw_texts(img: &mut image::RgbaImage, texts: &[&TextMark], short: f32, to_px: &dyn Fn(Pos2) -> (f32, f32)) {
    use ab_glyph::{Font, FontVec, PxScale, ScaleFont, point};
    let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") else { return };
    let Ok(font) = FontVec::try_from_vec(bytes) else { return };
    let fallback = std::fs::read(r"C:\Windows\Fonts\seguisym.ttf").ok().and_then(|b| FontVec::try_from_vec(b).ok());
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    for t in texts {
        let visual = {
            let info = unicode_bidi::BidiInfo::new(&t.text, None);
            match info.paragraphs.first() {
                Some(p) => info.reorder_line(p, p.range.clone()).into_owned(),
                None => t.text.clone(),
            }
        };
        let px = t.size * short;
        let scale = PxScale::from(px);
        let sf = font.as_scaled(scale);
        let mut x = 0.0;
        let mut glyphs: Vec<(bool, ab_glyph::Glyph)> = Vec::new();
        for ch in visual.chars() {
            let id = font.glyph_id(ch);
            let use_fb = id.0 == 0 && fallback.as_ref().is_some_and(|f| f.glyph_id(ch).0 != 0);
            let (gid, adv) = match (use_fb, &fallback) {
                (true, Some(f)) => {
                    let id = f.glyph_id(ch);
                    (id, f.as_scaled(scale).h_advance(id))
                }
                _ => (id, sf.h_advance(id)),
            };
            glyphs.push((use_fb, gid.with_scale_and_position(scale, point(x, sf.ascent()))));
            x += adv;
        }
        let (cx, cy) = to_px(t.pos);
        let height = sf.ascent() - sf.descent();
        let origin = (cx - x / 2.0, cy - height / 2.0);
        for (off, col) in [((px * 0.04).max(1.0), Color32::from_black_alpha(110)), (0.0, t.color)] {
            for (fb, g) in &glyphs {
                let outlined = match (fb, &fallback) {
                    (true, Some(f)) => f.outline_glyph(g.clone()),
                    _ => font.outline_glyph(g.clone()),
                };
                let Some(o) = outlined else { continue };
                let bb = o.px_bounds();
                o.draw(|gx, gy, cov| {
                    let x = origin.0 + off + bb.min.x + gx as f32;
                    let y = origin.1 + off + bb.min.y + gy as f32;
                    if x >= 0.0 && y >= 0.0 && x < iw && y < ih {
                        blend(img.get_pixel_mut(x as u32, y as u32), col, cov);
                    }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_round_trips() {
        for rot in 0..4 {
            for p in [Pos2::new(0.1, 0.2), Pos2::new(0.9, 0.0), Pos2::new(0.5, 0.75)] {
                let q = from_rot(to_rot(p, rot), rot);
                assert!((p - q).length() < 1e-6, "rot {rot}: {p:?} -> {q:?}");
            }
        }
        // a quarter turn clockwise moves the top-left corner to the top-right
        assert_eq!(to_rot(Pos2::new(0.0, 0.0), 1), Pos2::new(1.0, 0.0));
    }

    #[test]
    fn bake_rotates_crops_and_draws() {
        let dir = std::env::temp_dir().join(format!("kestrel-bake-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("in.png");
        image::RgbaImage::from_pixel(40, 20, image::Rgba([0, 0, 255, 255])).save(&src).unwrap();
        let e = Edits {
            rot: 1,
            crop: Some(Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 0.5))),
            strokes: vec![PenStroke { pts: vec![Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)], color: Color32::RED, width: 0.2 }],
            texts: vec![],
        };
        let out = bake(&src, &e, &dir).unwrap();
        let img = image::open(&out).unwrap();
        // 40x20 turned a quarter is 20x40; the top half of that is 20x20
        assert_eq!((img.width(), img.height()), (20, 20));
        // text is drawn (Hebrew and Latin, Segoe UI)
        let t = Edits { texts: vec![TextMark { pos: Pos2::new(0.5, 0.5), text: "שלום Hi".into(), color: Color32::WHITE, size: 0.5 }], ..Default::default() };
        let src2 = dir.join("in2.png");
        image::RgbaImage::from_pixel(200, 100, image::Rgba([0, 0, 255, 255])).save(&src2).unwrap();
        let out2 = bake(&src2, &t, &dir).unwrap();
        let img2 = image::open(&out2).unwrap().to_rgb8();
        let whiteish = img2.pixels().filter(|p| p.0[0] > 200 && p.0[1] > 200).count();
        assert!(whiteish > 100, "text pixels: {whiteish}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
