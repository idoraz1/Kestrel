//! Taking a photo with this PC's camera: for a chat, your status or your profile. The camera
//! turns on when this screen opens and off the moment it closes or a photo is taken.

use super::*;
use crate::video::{Camera, Live};

#[derive(Clone, PartialEq)]
pub(super) enum For {
    Chat,
    Status,
    /// My profile photo.
    Profile,
    /// The photo of a group or channel I run.
    Of(String),
}

pub(super) struct CameraView {
    to: For,
    /// None once a photo is taken (or it couldn't start).
    cam: Option<Camera>,
    live: Live,
    error: Option<String>,
    tex: Option<(u64, egui::TextureHandle)>,
    shot: Option<Vec<u8>>,
}

const PAPER: Color32 = Color32::from_rgb(0x0B, 0x14, 0x1A);
const INK: Color32 = Color32::WHITE;

impl KestrelApp {
    pub(super) fn open_camera(&mut self, to: For) {
        let wake = self.wake.clone();
        let id = Some(self.core.cfg().call_camera).filter(|c| !c.is_empty());
        let (cam, error) = match Camera::start(id, move || wake.request_repaint()) {
            Ok(c) => (Some(c), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let live = cam.as_ref().map(|c| c.live.clone()).unwrap_or_default();
        self.camera = Some(CameraView { to, cam, live, error, tex: None, shot: None });
    }

    /// Dev only: the camera screen with a drawn picture (no camera is opened).
    pub(super) fn demo_camera(&mut self, taken: bool) {
        let live = Live::default();
        let px = (0..640 * 480)
            .map(|i| {
                let (x, y) = ((i % 640) as f32 / 640.0, (i / 640) as f32 / 480.0);
                Color32::from_rgb((90.0 + 100.0 * x) as u8, (120.0 + 60.0 * y) as u8, 150)
            })
            .collect();
        live.set(egui::ColorImage::new([640, 480], px));
        self.camera = Some(CameraView { to: For::Chat, cam: None, live, error: None, tex: None, shot: taken.then(Vec::new) });
    }

    pub(super) fn camera_view(&mut self, ui: &mut egui::Ui) {
        let Some(mut v) = self.camera.take() else { return };
        let ctx = ui.ctx().clone();
        let screen = ctx.content_rect();
        let (mut close, mut take, mut again, mut use_it) = (false, false, false, false);
        let seq = v.live.seq();
        if v.tex.as_ref().is_none_or(|t| t.0 != seq) {
            if let Some(img) = v.live.get() {
                match &mut v.tex {
                    Some((s, t)) => {
                        t.set(img, egui::TextureOptions::LINEAR);
                        *s = seq;
                    }
                    None => v.tex = Some((seq, ctx.load_texture("camera", img, egui::TextureOptions::LINEAR))),
                }
            }
        }
        let problem = v.cam.as_ref().and_then(|c| c.error()).or_else(|| v.error.clone());
        egui::Area::new(uid("camera_view")).order(egui::Order::Foreground).fixed_pos(screen.min).show(&ctx, |ui| {
            let (all, _) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
            ui.painter().rect_filled(all, 0, PAPER);
            let mx = |x: f32| if he() { all.left() + all.right() - x } else { x };
            let x = Rect::from_center_size(Pos2::new(mx(all.left() + 34.0), all.top() + 32.0), Vec2::splat(36.0));
            let r = ui.interact(x, uid("camera_close"), Sense::click());
            paint_icon(ui.painter(), Icon::Close, x.shrink(10.0), INK);
            close = r.on_hover_cursor(egui::CursorIcon::PointingHand).tip(tr("Close")).clicked();
            let title = line_galley(ui.painter(), if v.shot.is_some() { tr("Use this photo?") } else { tr("Take photo") }, FontId::proportional(17.0), INK);
            ui.painter().galley(Pos2::new(all.center().x - title.size().x / 2.0, all.top() + 22.0), title, INK);

            let area = Rect::from_min_max(Pos2::new(all.left() + 24.0, all.top() + 64.0), Pos2::new(all.right() - 24.0, all.bottom() - 104.0));
            match (&v.tex, &problem) {
                (_, Some(e)) => {
                    let e = i18n::tr_any(e);
                    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_center_size(area.center(), Vec2::new(420.0_f32.min(area.width()), 120.0))).layout(Layout::top_down(Align::Center)));
                    para(&mut c, &e, 15.0, INK);
                }
                (Some((_, t)), None) => {
                    let s = t.resolution_vec2();
                    let k = (area.width() / s.x).min(area.height() / s.y);
                    let r = Rect::from_center_size(area.center(), s * k);
                    egui::Image::from_texture((t.id(), s)).corner_radius(12).paint_at(ui, r);
                    if matches!(v.to, For::Profile | For::Of(_)) {
                        // the part that becomes the round photo
                        ui.painter().circle_stroke(r.center(), r.height().min(r.width()) / 2.0 - 2.0, Stroke::new(2.0, INK));
                    }
                }
                (None, None) => {
                    let g = line_galley(ui.painter(), tr("Starting the camera…"), FontId::proportional(15.0), INK);
                    ui.painter().galley(area.center() - g.size() / 2.0, g, INK);
                }
            }
            let row = Rect::from_center_size(Pos2::new(all.center().x, all.bottom() - 52.0), Vec2::new(300.0, 64.0));
            if v.shot.is_some() {
                let mut c = ui.new_child(egui::UiBuilder::new().max_rect(row).layout(row_layout()));
                c.spacing_mut().item_spacing.x = 14.0;
                c.add_space(52.0);
                again = btn(&mut c, tr("Retake")).clicked();
                use_it = primary_button(&mut c, tr("Use photo")).clicked();
            } else if problem.is_none() {
                let b = Rect::from_center_size(row.center(), Vec2::splat(64.0));
                let r = ui.interact(b, uid("camera_take"), Sense::click());
                ui.painter().circle_stroke(b.center(), 30.0, Stroke::new(3.0, INK));
                ui.painter().circle_filled(b.center(), if r.hovered() { 25.0 } else { 23.0 }, INK);
                let key = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space) || i.consume_key(Modifiers::NONE, Key::Enter));
                take = v.tex.is_some() && (r.on_hover_cursor(egui::CursorIcon::PointingHand).tip(tr("Take photo")).clicked() || key);
            }
        });
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) || close {
            return; // dropping the view turns the camera off
        }
        if take {
            if let Some(c) = &v.cam {
                match c.snap() {
                    Ok(jpeg) => {
                        v.shot = Some(jpeg);
                        v.cam = None;
                    }
                    Err(e) => v.error = Some(e.to_string()),
                }
            }
        }
        if again {
            return self.open_camera(v.to);
        }
        if use_it {
            if let Err(e) = self.use_photo(v.to.clone(), v.shot.as_deref().unwrap_or_default()) {
                self.toast = Some((e.to_string(), DANGER, Instant::now()));
            }
            return;
        }
        self.camera = Some(v);
    }

    fn use_photo(&mut self, to: For, jpeg: &[u8]) -> anyhow::Result<()> {
        let dir = self.core.data_dir.join("outgoing");
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!("camera-{}.jpg", Local::now().format("%Y%m%d-%H%M%S-%3f")));
        std::fs::write(&path, jpeg)?;
        match to {
            For::Chat => self.add_files_to_send(vec![path]),
            For::Status => self.dialog = Some(Dialog::More(moreui::MoreDialog::MediaStatus { path, caption: String::new() })),
            to => self.set_photo_of(to, Some(path)),
        }
        Ok(())
    }

    /// Change your, a group's or a channel's photo, or remove it (None).
    pub(super) fn set_photo_of(&mut self, to: For, photo: Option<std::path::PathBuf>) {
        let core = self.core.clone();
        let whose = match &to {
            For::Of(jid) => Some(jid.clone()),
            _ => core.wa.me(),
        };
        self.task(
            async move {
                match (&to, photo) {
                    (For::Of(j), p) if chanui::is_channel(j) => core.wa.set_channel_photo(&core, j, p.as_deref()).await,
                    (For::Of(j), p) => core.wa.set_group_photo(&core, j, p.as_deref()).await,
                    (_, Some(p)) => core.wa.set_photo(&core, &p).await,
                    (_, None) => core.wa.remove_photo(&core).await,
                }
            },
            move |app, _| {
                if let Some(j) = &whose {
                    app.media.forget_avatar(j);
                }
                app.notify(tr("Saved"));
            },
        );
    }
}
