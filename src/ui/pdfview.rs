//! The in-app PDF viewer: every page in one scrolling column, zoom, page
//! counter, download / open in another app / forward.
//!
//! A worker thread keeps the document open and renders only the pages the
//! viewer asks for (the visible ones); pages far off screen are dropped again,
//! so a 500-page PDF costs no more memory than a 5-page one.

use super::*;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;

/// Pixel width pages are rendered at.
const RENDER_W: u32 = 1400;

#[derive(Default)]
struct Shared {
    /// Pages the viewer wants, most important first.
    wanted: Vec<u32>,
    /// Pages rendered (or being rendered) and not dropped since.
    done: HashSet<u32>,
    closed: bool,
}

pub(super) struct PdfView {
    pub msg: Option<Message>,
    pub path: PathBuf,
    pub title: String,
    pub size: u64,
    /// Page sizes in PDF points, once the document is open.
    sizes: Option<Vec<(f32, f32)>>,
    pages: HashMap<u32, egui::TextureHandle>,
    error: Option<String>,
    zoom: f32,
    shared: Arc<Mutex<Shared>>,
    goto: Option<u32>,
}

impl Drop for PdfView {
    fn drop(&mut self) {
        if let Ok(mut s) = self.shared.lock() {
            s.closed = true;
        }
    }
}

impl KestrelApp {
    pub(super) fn open_pdf(&mut self, path: PathBuf, title: String, msg: Option<Message>) {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        self.pdf = Some(PdfView { msg, path: path.clone(), title, size, sizes: None, pages: HashMap::new(), error: None, zoom: 1.0, shared: shared.clone(), goto: None });
        let (done, ctx, wake) = (self.done_tx.clone(), self.egui_ctx.clone(), self.wake.clone());
        std::thread::spawn(move || {
            let send = |f: Box<dyn FnOnce(&mut PdfView) + Send>| {
                let s2 = shared.clone();
                let _ = done.send(Box::new(move |app: &mut KestrelApp| {
                    if let Some(v) = app.pdf.as_mut().filter(|v| Arc::ptr_eq(&v.shared, &s2)) {
                        f(v);
                    }
                }));
                wake.request_repaint();
            };
            let doc = match crate::pdf::Doc::open(&path) {
                Ok(d) => d,
                Err(e) => {
                    let e = e.to_string();
                    send(Box::new(move |v| v.error = Some(e)));
                    return;
                }
            };
            let n = doc.count().min(3000);
            let sizes: Vec<(f32, f32)> = (0..n).map(|i| doc.page_size(i)).collect();
            send(Box::new(move |v| v.sizes = Some(sizes)));
            loop {
                let next = {
                    let Ok(mut s) = shared.lock() else { return };
                    if s.closed {
                        return;
                    }
                    let next = s.wanted.iter().copied().find(|p| !s.done.contains(p));
                    if let Some(p) = next {
                        s.done.insert(p);
                    }
                    next
                };
                let Some(i) = next else {
                    std::thread::sleep(Duration::from_millis(30));
                    continue;
                };
                match doc.render(i, RENDER_W) {
                    Ok(img) => {
                        let ctx2 = ctx.clone();
                        send(Box::new(move |v| {
                            v.pages.insert(i, ctx2.load_texture(format!("pdf-page-{i}"), img, egui::TextureOptions::LINEAR));
                        }));
                    }
                    Err(e) => log::warn!("pdf page {i}: {e}"),
                }
            }
        });
    }

    pub(super) fn pdf_viewer(&mut self, ui: &mut egui::Ui) {
        if self.pdf.is_none() {
            return;
        }
        let ctx = ui.ctx().clone();
        let screen = ctx.content_rect();
        let mut close = false;
        let mut act: Option<&'static str> = None;
        egui::Area::new(uid("pdf_viewer")).order(egui::Order::Foreground).fixed_pos(screen.min).show(&ctx, |ui| {
            let Some(v) = self.pdf.as_mut() else { return };
            let (bg, _) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(bg, 0, viewer_backdrop());
            let bar = Rect::from_min_size(screen.min, Vec2::new(screen.width(), 60.0));
            let body = Rect::from_min_max(Pos2::new(screen.left(), bar.bottom()), screen.max);

            // Pages
            let mut body_ui = ui.new_child(egui::UiBuilder::new().max_rect(body).layout(Layout::top_down(Align::Center)));
            let zoom_in = ui.input(|i| i.modifiers.command && (i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals)));
            let zoom_out = ui.input(|i| i.modifiers.command && i.key_pressed(Key::Minus));
            let wheel = ui.input(|i| if i.modifiers.command { i.smooth_scroll_delta.y } else { 0.0 });
            if zoom_in {
                v.zoom = (v.zoom * 1.2).min(4.0);
            }
            if zoom_out {
                v.zoom = (v.zoom / 1.2).max(0.4);
            }
            if wheel != 0.0 {
                v.zoom = (v.zoom * (1.0 + wheel / 500.0)).clamp(0.4, 4.0);
            }
            let mut current = 0u32;
            match (&v.error, &v.sizes) {
                (Some(e), _) => {
                    body_ui.add_space(body.height() / 3.0);
                    label(&mut body_ui, &i18n::tr_any(e), 15.0, TEXT());
                    body_ui.add_space(10.0);
                    if btn(&mut body_ui, tr("Open in another app")).clicked() {
                        act = Some("system");
                    }
                }
                (None, None) => {
                    body_ui.add_space(body.height() / 3.0);
                    body_ui.spinner();
                }
                (None, Some(sizes)) => {
                    let page_w = ((body.width() - 120.0).min(900.0) * v.zoom).max(200.0);
                    let goto = v.goto.take();
                    let mut visible: Vec<u32> = Vec::new();
                    let out = ScrollArea::both().auto_shrink([false, false]).id_salt("pdf_pages").show(&mut body_ui, |ui| {
                        ui.with_layout(Layout::top_down(Align::Center), |ui| {
                            ui.add_space(20.0);
                            let clip = ui.clip_rect();
                            for (i, (w, h)) in sizes.iter().enumerate() {
                                let i = i as u32;
                                let ph = page_w * h / w.max(1.0);
                                let (r, resp) = ui.allocate_exact_size(Vec2::new(page_w, ph), Sense::hover());
                                if goto == Some(i) {
                                    resp.scroll_to_me(Some(Align::Min));
                                }
                                if r.intersects(clip.expand(ph.max(600.0))) {
                                    visible.push(i);
                                }
                                if r.top() <= clip.center().y {
                                    current = i;
                                }
                                if ui.is_rect_visible(r) {
                                    let p = ui.painter();
                                    p.rect_filled(r.translate(Vec2::new(0.0, 2.0)), 2, Color32::from_black_alpha(60));
                                    match v.pages.get(&i) {
                                        Some(t) => {
                                            egui::Image::from_texture(t).paint_at(ui, r);
                                        }
                                        None => {
                                            p.rect_filled(r, 2, Color32::WHITE);
                                        }
                                    }
                                }
                                ui.add_space(14.0);
                            }
                            ui.add_space(20.0);
                        });
                    });
                    let _ = out;
                    // Ask for the visible pages (nearest the middle first) and drop far ones.
                    visible.sort_by_key(|p| (*p as i64 - current as i64).abs());
                    let keep: HashSet<u32> = visible.iter().copied().collect();
                    let far: Vec<u32> = v.pages.keys().copied().filter(|p| !keep.contains(p) && (*p as i64 - current as i64).abs() > 4).collect();
                    if let Ok(mut s) = v.shared.lock() {
                        s.wanted = visible;
                        for p in &far {
                            s.done.remove(p);
                        }
                    }
                    for p in far {
                        v.pages.remove(&p);
                    }
                }
            }

            // Top bar, drawn last so pages never cover it.
            ui.painter().rect_filled(bar, 0, SURFACE());
            ui.painter().line_segment([bar.left_bottom(), bar.right_bottom()], Stroke::new(1.0, LINE()));
            let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(bar.shrink2(Vec2::new(16.0, 10.0))).layout(row_layout()));
            let (r, _) = inner.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
            inner.painter().rect_filled(r.shrink(2.0), 6, Color32::from_rgb(0xE5, 0x3E, 0x3E));
            inner.painter().text(r.center(), Align2::CENTER_CENTER, "PDF", FontId::proportional(10.5), Color32::WHITE);
            inner.add_space(6.0);
            inner.with_layout(col_layout(), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let g = truncated(ui.painter(), &v.title, FontId::proportional(15.0), TEXT(), (bar.width() * 0.4).max(120.0));
                ui.add(egui::Label::new(g));
                let pages = v.sizes.as_ref().map(|s| s.len()).unwrap_or(0);
                let mut sub = Vec::new();
                if pages > 0 {
                    sub.push(format!("{} {} {} {pages}", tr("Page"), current + 1, tr("of")));
                }
                if v.size > 0 {
                    sub.push(human_size(v.size));
                }
                label(ui, &sub.join("  ·  "), 12.0, MUTED());
            });
            farrow(&mut inner, |ui| {
                if icon_button(ui, Icon::Close, tr("Close")).clicked() {
                    close = true;
                }
                if v.msg.is_some() && icon_button(ui, Icon::Forward, tr("Forward")).clicked() {
                    act = Some("forward");
                }
                if icon_button(ui, Icon::Download, tr("Download")).clicked() {
                    act = Some("save");
                }
                if icon_button(ui, Icon::External, tr("Open in another app")).clicked() {
                    act = Some("system");
                }
                ui.add_space(10.0);
                if icon_button(ui, Icon::ZoomIn, tr("Zoom in")).clicked() {
                    v.zoom = (v.zoom * 1.2).min(4.0);
                }
                let pct = format!("{:.0}%", v.zoom * 100.0);
                if ui.add(egui::Label::new(RichText::new(pct).size(12.5).color(MUTED())).sense(Sense::click())).tip(tr("Reset zoom")).clicked() {
                    v.zoom = 1.0;
                }
                if icon_button(ui, Icon::ZoomOut, tr("Zoom out")).clicked() {
                    v.zoom = (v.zoom / 1.2).max(0.4);
                }
            });
            if ui.input(|i| i.key_pressed(Key::Home)) {
                v.goto = Some(0);
            }
            if ui.input(|i| i.key_pressed(Key::End)) {
                v.goto = v.sizes.as_ref().map(|s| s.len().saturating_sub(1) as u32);
            }
        });
        if let Some(a) = act {
            let Some(v) = self.pdf.as_ref() else { return };
            match a {
                "system" => open_with_system(&v.path),
                "forward" => {
                    if let Some(m) = v.msg.clone() {
                        self.pdf = None;
                        self.do_msg_action(ui, &m, MsgAction::Forward);
                    }
                }
                _ => match v.msg.clone() {
                    Some(m) => self.save_media_as(&m),
                    None => open_with_system(&v.path),
                },
            }
        }
        if close {
            self.pdf = None;
        }
    }
}

/// The dimmed backdrop behind the photo and PDF viewers.
pub(super) fn viewer_backdrop() -> Color32 {
    SURFACE()
}
