//! Voice messages, audio, video and GIFs played inside Kestrel, and voice messages
//! recorded from the composer — the way WhatsApp shows them.
//!
//! * A voice message bubble: play/pause, the sender's photo with a microphone (green until
//!   played, blue after), the waveform you can click or drag to seek, the length, and the
//!   1× / 1.5× / 2× speed button in place of the photo while it plays.
//! * Videos play in the media viewer; GIFs loop silently right in their bubble.
//! * With an empty message box the send button is a microphone: click to record, then
//!   delete, pause, or send.

use super::*;
use crate::av;

/// The voice message or audio file playing.
pub(super) struct AudioPlay {
    pub chat: String,
    pub id: String,
    pub player: Option<av::Player>,
    pub failed: bool,
}

/// A video in the viewer, or a GIF playing in its bubble.
pub(super) struct VideoPlay {
    pub chat: String,
    pub id: String,
    pub inline: bool,
    pub player: Option<av::Player>,
    pub tex: Option<egui::TextureHandle>,
    pub error: Option<String>,
}

#[derive(Default)]
pub(super) struct AvState {
    pub audio: Option<AudioPlay>,
    /// Voice speed, kept between messages like WhatsApp.
    pub rate: f64,
    pub video: Option<VideoPlay>,
    /// Waveforms and lengths worked out from downloaded voice messages, by message id.
    pub waveforms: HashMap<String, Vec<u8>>,
    pub recorder: Option<av::Recorder>,
    pub sending_voice: bool,
    /// A video picked for sending, playing in the send screen.
    pub preview: Option<(std::path::PathBuf, VideoPlay)>,
}

const BLUE: Color32 = Color32::from_rgb(0x53, 0xBD, 0xEB);

/// Offscreen screenshot runs never make a sound (someone may be using the PC).
fn quiet() -> bool {
    cfg!(debug_assertions) && std::env::var_os("KESTREL_SHOT").is_some()
}

/// The waveform the sender's phone attached (64 values, 0..100).
pub(super) fn message_waveform(m: &Message) -> Option<Vec<u8>> {
    use whatsapp_rust::proto_helpers::MessageExt as _;
    use whatsapp_rust::waproto::prelude::ProtoMessage as _;
    use whatsapp_rust::waproto::whatsapp as wa;
    let msg = wa::Message::decode_from_slice(m.raw.as_deref()?).ok()?;
    let a = msg.get_base_message().audio_message.as_option()?;
    a.waveform.clone().filter(|w| !w.is_empty())
}

fn mmss(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Draw a texture turned clockwise by `rot` degrees (0, 90, 180, 270) into `r`.
pub(super) fn paint_rotated(p: &Painter, tex: egui::TextureId, r: Rect, rot: u32, tint: Color32) {
    let uv = [Pos2::new(0.0, 0.0), Pos2::new(1.0, 0.0), Pos2::new(1.0, 1.0), Pos2::new(0.0, 1.0)];
    let k = match rot {
        90 => 3,
        180 => 2,
        270 => 1,
        _ => 0,
    };
    let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
    let mut mesh = egui::Mesh::with_texture(tex);
    for (i, c) in corners.iter().enumerate() {
        mesh.vertices.push(egui::epaint::Vertex { pos: *c, uv: uv[(i + k) % 4], color: tint });
    }
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    p.add(egui::Shape::mesh(mesh));
}

impl KestrelApp {
    fn audio_for(&self, m: &Message) -> Option<&AudioPlay> {
        self.av.audio.as_ref().filter(|a| a.chat == m.chat_jid && a.id == m.id)
    }

    /// Play or pause a voice message / audio file (downloading and decoding it the first time).
    pub(super) fn toggle_audio(&mut self, m: &Message) {
        if let Some(a) = self.audio_for(m) {
            if let Some(p) = &a.player {
                if p.playing() {
                    p.pause();
                } else {
                    p.play();
                }
            }
            return;
        }
        self.start_audio(m, None);
    }

    fn start_audio(&mut self, m: &Message, seek: Option<f64>) {
        if self.av.rate <= 0.0 {
            self.av.rate = 1.0;
        }
        self.av.audio = Some(AudioPlay { chat: m.chat_jid.clone(), id: m.id.clone(), player: None, failed: false });
        let (core, ctx) = (self.core.clone(), self.wake.clone());
        let (chat, id) = (m.chat_jid.clone(), m.id.clone());
        let incoming = !m.from_me;
        let cache = self.core.data_dir.join("cache").join("audio");
        let (c2, i2) = (chat.clone(), id.clone());
        self.task(
            async move {
                let res: anyhow::Result<(av::Player, Option<Vec<u8>>)> = async {
                    let path = core.download(&c2, &i2).await?;
                    tokio::task::spawn_blocking(move || -> anyhow::Result<(av::Player, Option<Vec<u8>>)> {
                        // WhatsApp voice messages are Ogg/Opus, which Windows can't open: decode once to WAV.
                        let (play, wf) = if av::is_ogg(&path) {
                            let (wav, _secs, wf) = av::voice_to_wav(&path, &cache)?;
                            (wav, Some(wf))
                        } else {
                            (path, None)
                        };
                        Ok((av::Player::open(&play, false, 0, ctx)?, wf))
                    })
                    .await?
                }
                .await;
                Ok(res.map_err(|e| e.to_string()))
            },
            move |app, res| {
                let Some(a) = app.av.audio.as_mut().filter(|a| a.chat == chat && a.id == id) else { return };
                match res {
                    Ok((player, wf)) => {
                        if let Some(wf) = wf {
                            app.av.waveforms.insert(id.clone(), wf);
                        }
                        player.set_rate(app.av.rate);
                        if quiet() {
                            player.set_muted(true);
                        }
                        if let Some(s) = seek {
                            player.seek(s);
                        }
                        player.play();
                        a.player = Some(player);
                        if incoming {
                            let core = app.core.clone();
                            let (c, i) = (chat.clone(), id.clone());
                            app.core.rt.spawn(async move {
                                if let Err(e) = core.mark_played(&c, &i).await {
                                    log::debug!("played receipt: {e}");
                                }
                            });
                            app.msgs_dirty = true;
                        }
                    }
                    Err(e) => {
                        a.failed = true;
                        app.toast = Some((e, DANGER, Instant::now()));
                    }
                }
            },
        );
    }

    /// Is this sticker's sound on? (how far, 0..1, and whether it's still loading)
    fn sticker_sound(&self, m: &Message) -> Option<(f32, bool)> {
        let a = self.av.audio.as_ref().filter(|a| !a.failed && a.chat == m.chat_jid && a.id.strip_suffix("|sound") == Some(m.id.as_str()))?;
        Some(match &a.player {
            Some(p) => ((p.position() / p.duration().max(0.1)).clamp(0.0, 1.0) as f32, false),
            None => (0.0, true),
        })
    }

    /// Play a sticker's sound from the start, or stop it.
    pub(super) fn toggle_sticker_sound(&mut self, m: &Message) {
        if self.sticker_sound(m).is_some() {
            self.av.audio = None;
            return;
        }
        let (chat, id) = (m.chat_jid.clone(), format!("{}|sound", m.id));
        self.av.audio = Some(AudioPlay { chat: chat.clone(), id: id.clone(), player: None, failed: false });
        let (core, ctx) = (self.core.clone(), self.wake.clone());
        let (c, i) = (m.chat_jid.clone(), m.id.clone());
        let cache = self.core.data_dir.join("cache").join("audio");
        self.task(
            async move {
                let res: anyhow::Result<av::Player> = async {
                    let path = core.sticker_sound(&c, &i).await?;
                    tokio::task::spawn_blocking(move || {
                        let play = if av::is_ogg(&path) { av::voice_to_wav(&path, &cache)?.0 } else { path };
                        av::Player::open(&play, false, 0, ctx)
                    })
                    .await?
                }
                .await;
                Ok(res.map_err(|e| e.to_string()))
            },
            move |app, res| {
                let Some(a) = app.av.audio.as_mut().filter(|a| a.chat == chat && a.id == id) else { return };
                match res {
                    Ok(player) => {
                        if quiet() {
                            player.set_muted(true);
                        }
                        player.play();
                        a.player = Some(player);
                    }
                    Err(e) => {
                        app.av.audio = None;
                        app.toast = Some((e, DANGER, Instant::now()));
                    }
                }
            },
        );
    }

    /// The speaker on a sticker with a sound.
    pub(super) fn sticker_speaker(&mut self, ui: &mut egui::Ui, m: &Message, sticker: Rect) {
        let c = Pos2::new(if he() { sticker.left() + 18.0 } else { sticker.right() - 18.0 }, sticker.bottom() - 18.0);
        let r = Rect::from_center_size(c, Vec2::splat(32.0));
        let on = self.sticker_sound(m);
        let resp = ui.interact(r, uid(("sticker_sound", &m.chat_jid, &m.id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let p = ui.painter();
        p.circle_filled(c, 15.0, Color32::from_black_alpha(if resp.hovered() { 200 } else { 150 }));
        paint_speaker(p, Rect::from_center_size(c, Vec2::splat(16.0)), Color32::WHITE, false);
        match on {
            Some((_, true)) => {
                ui.put(r, egui::Spinner::new().size(30.0).color(Color32::WHITE));
            }
            Some((k, _)) => {
                let pts = (0..=40).map(|i| c + Vec2::angled((i as f32 / 40.0 * k - 0.25) * std::f32::consts::TAU) * 15.0).collect();
                p.add(egui::Shape::line(pts, Stroke::new(2.5, ACCENT())));
                ui.ctx().request_repaint_after(Duration::from_millis(33));
            }
            None => {}
        }
        if resp.tip(if on.is_some() { tr("Stop the sound") } else { tr("Play the sound") }).clicked() {
            self.toggle_sticker_sound(m);
        }
    }

    pub(super) fn sticker_playing(&self, m: &Message) -> bool {
        self.sticker_sound(m).is_some()
    }

    /// Each frame: keep progress moving, and play the next voice message when one ends (like WhatsApp).
    pub(super) fn audio_tick(&mut self, ctx: &egui::Context) {
        let Some(a) = &self.av.audio else { return };
        let Some(p) = &a.player else {
            if !a.failed {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            return;
        };
        if p.playing() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        if p.ended() {
            let (chat, id) = (a.chat.clone(), a.id.clone());
            self.av.audio = None;
            if self.selected.as_deref() == Some(chat.as_str()) {
                if let Some(i) = self.messages.iter().position(|x| x.id == id) {
                    let next = self.messages.get(i + 1).filter(|n| !n.from_me && n.kind == "audio" && media_info(n).voice).cloned();
                    if let Some(n) = next {
                        self.start_audio(&n, None);
                    }
                }
            }
        }
    }

    /// The inside of a voice message or audio file bubble.
    pub(super) fn audio_block(&mut self, ui: &mut egui::Ui, m: &Message, info: &MediaInfo, w: f32) -> Option<MsgAction> {
        let h = 50.0;
        // The length is drawn on the line below, beside the time, like WhatsApp.
        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h - 4.0), Sense::hover());
        let rect = Rect::from_min_size(rect.min, Vec2::new(w, h));
        let active = self.audio_for(m).map(|a| (a.player.as_ref().map(|p| (p.playing(), p.position(), p.duration())), a.failed));
        let loading = matches!(active, Some((None, false)));
        let (playing, pos, dur) = match active {
            Some((Some((pl, pos, d)), _)) => (pl, pos, if d > 0.0 { d } else { info.seconds as f64 }),
            _ => (false, 0.0, info.seconds as f64),
        };
        let progress = if dur > 0.0 { (pos / dur).clamp(0.0, 1.0) as f32 } else { 0.0 };
        let played = if m.from_me { m.status >= 4 } else { m.status >= 4 || active.is_some() };
        let rtl = he();
        let side = |x: f32| if rtl { rect.right() - (x - rect.left()) } else { x };

        // play / pause
        let play_c = Pos2::new(side(rect.left() + 18.0), rect.top() + h / 2.0);
        let play_r = Rect::from_center_size(play_c, Vec2::splat(34.0));
        let play = ui.interact(play_r, uid(("aplay", &m.chat_jid, &m.id)), Sense::click());
        let p = ui.painter().clone();
        let icol = if play.hovered() { TEXT() } else { MUTED() };
        if loading {
            p.circle_stroke(play_c, 11.0, Stroke::new(2.0, MUTED().gamma_multiply(0.4)));
            let t = ui.input(|i| i.time) as f32;
            let pts: Vec<Pos2> = (0..12).map(|k| play_c + Vec2::angled(t * 5.0 + k as f32 * 0.18) * 11.0).collect();
            p.add(egui::Shape::line(pts, Stroke::new(2.0, ACCENT())));
            ui.ctx().request_repaint();
        } else if playing {
            for dx in [-4.0, 4.0] {
                p.rect_filled(Rect::from_center_size(play_c + Vec2::new(dx, 0.0), Vec2::new(4.0, 16.0)), 1, icol);
            }
        } else {
            paint_icon(&p, Icon::Play, Rect::from_center_size(play_c + Vec2::new(2.0, 0.0), Vec2::splat(18.0)), icol);
        }
        if play.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.toggle_audio(m);
        }

        // photo (voice) or headphones (audio file); the speed button replaces it while playing
        let av_c = Pos2::new(side(rect.right() - 26.0), rect.top() + h / 2.0);
        let is_active = active.is_some() && !loading;
        if is_active && info.voice {
            let r = Rect::from_center_size(av_c, Vec2::new(40.0, 24.0));
            let resp = ui.interact(r, uid(("arate", &m.chat_jid, &m.id)), Sense::click());
            p.rect_filled(r, 12, if resp.hovered() { LINE() } else { Color32::from_black_alpha(50) });
            let label = match self.av.rate {
                r if (r - 1.5).abs() < 0.01 => "1.5×",
                r if (r - 2.0).abs() < 0.01 => "2×",
                _ => "1×",
            };
            p.text(r.center(), Align2::CENTER_CENTER, label, FontId::proportional(13.0), TEXT());
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                self.av.rate = match label {
                    "1×" => 1.5,
                    "1.5×" => 2.0,
                    _ => 1.0,
                };
                if let Some(pl) = self.av.audio.as_ref().and_then(|a| a.player.as_ref()) {
                    pl.set_rate(self.av.rate);
                }
            }
        } else if info.voice {
            let who = if m.from_me { self.core.wa.me().unwrap_or_default() } else if m.sender.is_empty() { m.chat_jid.clone() } else { m.sender.clone() };
            let name = if m.from_me { tr("You").to_string() } else { m.sender_name.clone() };
            self.avatar_at(ui, av_c, 22.0, &name, &who);
            // microphone badge: green until played, blue after
            let mc = av_c + Vec2::new(if rtl { 16.0 } else { -16.0 }, 14.0);
            p.circle_filled(mc, 9.0, if m.from_me { MINE() } else { INCOMING() });
            paint_mic(&p, Rect::from_center_size(mc, Vec2::splat(13.0)), if played { BLUE } else { ACCENT() });
        } else {
            p.circle_filled(av_c, 22.0, Color32::from_rgb(0xFF, 0x8F, 0x1F));
            paint_headphones(&p, Rect::from_center_size(av_c, Vec2::splat(22.0)), Color32::WHITE);
        }

        // waveform (or a plain track before we know it) with a knob; click or drag to seek
        let (x0, x1) = (rect.left() + 42.0, rect.right() - 56.0);
        let track = Rect::from_min_max(Pos2::new(x0, rect.top() + h / 2.0 - 13.0), Pos2::new(x1, rect.top() + h / 2.0 + 13.0));
        let seek = ui.interact(track, uid(("aseek", &m.chat_jid, &m.id)), Sense::click_and_drag());
        let frac_at = |x: f32| {
            let f = ((x - track.left()) / track.width()).clamp(0.0, 1.0);
            if rtl { 1.0 - f } else { f }
        };
        let shown = if seek.dragged() { seek.interact_pointer_pos().map_or(progress, |pp| frac_at(pp.x)) } else { progress };
        let xpos = |f: f32| if rtl { track.right() - f * track.width() } else { track.left() + f * track.width() };
        if info.voice && !self.av.waveforms.contains_key(&m.id) {
            // decode the sender's waveform once (empty = none, so we don't try every frame)
            self.av.waveforms.insert(m.id.clone(), message_waveform(m).unwrap_or_default());
        }
        let wf = self.av.waveforms.get(&m.id).cloned();
        let (done_col, todo_col) = if m.from_me { (TEXT().gamma_multiply(0.9), MINE_MUTED().gamma_multiply(0.6)) } else { (TEXT().gamma_multiply(0.9), MUTED().gamma_multiply(0.55)) };
        match wf {
            Some(wf) if wf.len() >= 8 => {
                let bars = ((track.width() / 4.0) as usize).clamp(8, 64);
                for b in 0..bars {
                    let a = b * wf.len() / bars;
                    let z = ((b + 1) * wf.len() / bars).max(a + 1);
                    let v = wf[a..z.min(wf.len())].iter().copied().max().unwrap_or(0) as f32 / 100.0;
                    let f = (b as f32 + 0.5) / bars as f32;
                    let x = xpos(f);
                    let bh = 3.0 + v * (track.height() - 4.0);
                    p.line_segment([Pos2::new(x, track.center().y - bh / 2.0), Pos2::new(x, track.center().y + bh / 2.0)], Stroke::new(2.4, if f <= shown { done_col } else { todo_col }));
                }
            }
            _ => {
                p.line_segment([Pos2::new(track.left(), track.center().y), Pos2::new(track.right(), track.center().y)], Stroke::new(3.0, todo_col));
                p.line_segment([Pos2::new(xpos(0.0), track.center().y), Pos2::new(xpos(shown), track.center().y)], Stroke::new(3.0, done_col));
            }
        }
        p.circle_filled(Pos2::new(xpos(shown), track.center().y), 6.5, if played || m.from_me { BLUE } else { ACCENT() });
        if seek.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if seek.drag_stopped() || seek.clicked() {
            if let Some(pp) = seek.interact_pointer_pos() {
                let f = frac_at(pp.x) as f64;
                match self.av.audio.as_ref().filter(|a| a.chat == m.chat_jid && a.id == m.id).and_then(|a| a.player.as_ref()) {
                    Some(pl) => pl.seek(f * pl.duration()),
                    None => self.start_audio(m, Some(f * info.seconds as f64)),
                }
            }
        }

        // length (or where we are) under the waveform
        let t = if is_active && (playing || pos > 0.0) { mmss(pos) } else { mmss(dur) };
        let ty = rect.bottom() + 6.0;
        let (tx, al) = if rtl { (track.right(), Align2::RIGHT_CENTER) } else { (track.left(), Align2::LEFT_CENTER) };
        p.text(Pos2::new(tx, ty), al, t, FontId::proportional(11.5), if m.from_me { MINE_MUTED() } else { MUTED() });
        None
    }

    /// Start (or stop) a GIF looping in its bubble.
    pub(super) fn toggle_inline_gif(&mut self, m: &Message) {
        if self.av.video.as_ref().is_some_and(|v| v.inline && v.chat == m.chat_jid && v.id == m.id) {
            self.av.video = None;
            return;
        }
        self.load_video(m, true);
    }

    fn load_video(&mut self, m: &Message, inline: bool) {
        self.av.video = Some(VideoPlay { chat: m.chat_jid.clone(), id: m.id.clone(), inline, player: None, tex: None, error: None });
        let (core, ctx) = (self.core.clone(), self.wake.clone());
        let (chat, id) = (m.chat_jid.clone(), m.id.clone());
        let gif = media_info(m).kind == MediaKind::Gif;
        let (c2, i2) = (chat.clone(), id.clone());
        self.task(
            async move {
                let res: anyhow::Result<av::Player> = async {
                    let path = core.download(&c2, &i2).await?;
                    tokio::task::spawn_blocking(move || av::Player::open(&path, true, if inline { 640 } else { 1600 }, ctx)).await?
                }
                .await;
                Ok(res.map_err(|e| e.to_string()))
            },
            move |app, res| {
                let Some(v) = app.av.video.as_mut().filter(|v| v.chat == chat && v.id == id) else { return };
                match res {
                    Ok(p) => {
                        if gif {
                            p.set_looping(true);
                            p.set_muted(true);
                        }
                        if quiet() {
                            p.set_muted(true);
                        }
                        p.play();
                        v.player = Some(p);
                    }
                    Err(e) => v.error = Some(e),
                }
            },
        );
    }

    /// Newest frame of the playing video as a texture.
    fn video_texture(&mut self, ctx: &egui::Context) -> Option<(egui::TextureHandle, u32)> {
        frame_of(self.av.video.as_mut()?, ctx)
    }

    /// A video chosen for sending: plays in the preview, click to pause, with its length.
    pub(super) fn preview_video(&mut self, ui: &mut egui::Ui, path: &std::path::Path, stage: Rect) {
        let ctx = ui.ctx().clone();
        if self.av.preview.as_ref().map(|(p, _)| p.as_path()) != Some(path) {
            let key = path.to_string_lossy().to_string();
            self.av.preview = Some((path.to_path_buf(), VideoPlay { chat: String::new(), id: key.clone(), inline: false, player: None, tex: None, error: None }));
            let (p2, c2) = (path.to_path_buf(), self.wake.clone());
            self.task(
                async move { Ok(tokio::task::spawn_blocking(move || av::Player::open(&p2, true, 1280, c2).map_err(|e| e.to_string())).await?) },
                move |app, res| {
                    let Some((_, v)) = app.av.preview.as_mut().filter(|(_, v)| v.id == key) else { return };
                    match res {
                        Ok(p) => {
                            if quiet() {
                                p.set_muted(true);
                            }
                            p.set_looping(true);
                            p.play();
                            v.player = Some(p);
                        }
                        Err(e) => v.error = Some(e),
                    }
                },
            );
        }
        let Some((_, v)) = self.av.preview.as_mut() else { return };
        let painter = ui.painter_at(stage);
        let frame = frame_of(v, &ctx);
        let shown = match &frame {
            Some((t, rot)) => {
                let ts = t.resolution_vec2();
                let (w, h) = if *rot == 90 || *rot == 270 { (ts.y, ts.x) } else { (ts.x, ts.y) };
                let s = (stage.width() / w).min(stage.height() / h).min(1.5);
                let r = Rect::from_center_size(stage.center(), Vec2::new(w * s, h * s));
                paint_rotated(&painter, t.id(), r, *rot, Color32::WHITE);
                r
            }
            None => {
                let r = Rect::from_center_size(stage.center(), Vec2::new(320.0, 180.0).min(stage.size()));
                painter.rect_filled(r, 8, RAISED());
                let msg = v.error.as_deref().map_or_else(|| tr("Loading…").to_string(), i18n::tr_any);
                bidi_text(&painter, r.center(), Align2::CENTER_CENTER, &msg, FontId::proportional(14.0), MUTED());
                r
            }
        };
        let Some(p) = v.player.as_ref() else { return };
        let resp = ui.interact(shown, uid("sm_video"), Sense::click());
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            if p.playing() { p.pause() } else { p.play() }
        }
        if !p.playing() {
            painter.circle_filled(shown.center(), 30.0, Color32::from_black_alpha(150));
            paint_icon(&painter, Icon::Play, Rect::from_center_size(shown.center() + Vec2::new(3.0, 0.0), Vec2::splat(26.0)), Color32::WHITE);
        }
        let t = format!("{} / {}", mmss(p.position()), mmss(p.duration()));
        let g = ui.painter().layout_no_wrap(t, FontId::proportional(12.5), Color32::WHITE);
        let br = Rect::from_min_size(shown.left_bottom() + Vec2::new(10.0, -g.size().y - 16.0), g.size() + Vec2::new(12.0, 6.0));
        painter.rect_filled(br, 4, Color32::from_black_alpha(150));
        painter.galley(br.min + Vec2::new(6.0, 3.0), g, Color32::WHITE);
    }
}

/// Upload the newest decoded frame of `v` into its texture.
fn frame_of(v: &mut VideoPlay, ctx: &egui::Context) -> Option<(egui::TextureHandle, u32)> {
    {
        let p = v.player.as_ref()?;
        if let Some(img) = p.take_frame() {
            match &mut v.tex {
                Some(t) if t.resolution() == img.resolution() => t.set(img, egui::TextureOptions::LINEAR),
                _ => v.tex = Some(ctx.load_texture("video", img, egui::TextureOptions::LINEAR)),
            }
        }
        if p.playing() {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
        v.tex.clone().map(|t| (t, p.rotation))
    }
}

impl KestrelApp {

    /// A GIF bubble's picture while it plays inline; `None` when it isn't playing.
    pub(super) fn inline_gif_frame(&mut self, ctx: &egui::Context, m: &Message) -> Option<Option<(egui::TextureHandle, u32)>> {
        if !self.av.video.as_ref().is_some_and(|v| v.inline && v.chat == m.chat_jid && v.id == m.id) {
            return None;
        }
        Some(self.video_texture(ctx))
    }

    /// The video (or GIF) in the media viewer: picture, then play/pause, time, seek bar and sound.
    pub(super) fn viewer_video(&mut self, ui: &mut egui::Ui, m: &Message, info: &MediaInfo, area: Rect, clip: Rect) {
        let ctx = ui.ctx().clone();
        if !self.av.video.as_ref().is_some_and(|v| !v.inline && v.chat == m.chat_jid && v.id == m.id) {
            self.load_video(m, false);
        }
        let gif = info.kind == MediaKind::Gif;
        let frame = self.video_texture(&ctx);
        let controls_h = if gif { 0.0 } else { 54.0 };
        let stage = Rect::from_min_max(area.min, Pos2::new(area.right(), area.bottom() - controls_h));
        let painter = ui.painter_at(clip);
        let fit = |w: f32, h: f32| {
            let s = (stage.width() / w).min(stage.height() / h).min(if gif { 3.0 } else { 1.6 });
            Rect::from_center_size(stage.center(), Vec2::new(w * s, h * s))
        };
        let shown = match &frame {
            Some((t, rot)) => {
                let ts = t.resolution_vec2();
                let (w, h) = if *rot == 90 || *rot == 270 { (ts.y, ts.x) } else { (ts.x, ts.y) };
                let r = fit(w, h);
                paint_rotated(&painter, t.id(), r, *rot, Color32::WHITE);
                r
            }
            None => {
                // the preview from the message while it downloads and opens
                let (iw, ih) = if info.width > 0 && info.height > 0 { (info.width as f32, info.height as f32) } else { (16.0, 9.0) };
                let r = fit(iw, ih);
                if let Some(Tex::Ready(t)) = self.media.thumb(&ctx, m, info.thumb.clone()) {
                    painter.image(t.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::from_white_alpha(170));
                } else {
                    painter.rect_filled(r, 0, RAISED());
                }
                let err = self.av.video.as_ref().and_then(|v| v.error.clone());
                match err {
                    Some(e) => {
                        let g = rtl_galley(ui.painter(), &i18n::tr_any(&e), FontId::proportional(14.0), TEXT(), r.width().max(240.0) - 24.0, false);
                        let br = Rect::from_center_size(r.center(), g.size() + Vec2::splat(20.0));
                        painter.rect_filled(br, 8, Color32::from_black_alpha(190));
                        painter.galley(br.min + Vec2::splat(10.0), g, TEXT());
                    }
                    None => {
                        painter.circle_filled(r.center(), 26.0, Color32::from_black_alpha(150));
                        let t = ui.input(|i| i.time) as f32;
                        let pts: Vec<Pos2> = (0..14).map(|k| r.center() + Vec2::angled(t * 5.0 + k as f32 * 0.18) * 16.0).collect();
                        painter.add(egui::Shape::line(pts, Stroke::new(3.0, Color32::WHITE)));
                        ctx.request_repaint();
                    }
                }
                r
            }
        };
        let Some(v) = self.av.video.as_ref() else { return };
        let Some(p) = v.player.as_ref() else { return };
        // click the picture / Space: play or pause
        let pic = ui.interact(shown, uid("viewer_video"), Sense::click());
        let space = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space));
        if pic.clicked() || space {
            if p.playing() { p.pause() } else { p.play() }
        }
        if !p.playing() && !gif {
            painter.circle_filled(shown.center(), 30.0, Color32::from_black_alpha(150));
            paint_icon(&painter, Icon::Play, Rect::from_center_size(shown.center() + Vec2::new(3.0, 0.0), Vec2::splat(26.0)), Color32::WHITE);
        }
        if gif {
            return;
        }
        // controls
        let bar = Rect::from_min_max(Pos2::new(shown.left().max(area.left()), stage.bottom() + 10.0), Pos2::new(shown.right().min(area.right()), area.bottom()));
        let bar = if bar.width() < 360.0 { Rect::from_center_size(bar.center(), Vec2::new(360.0f32.min(area.width()), bar.height())) } else { bar };
        let (pos, dur) = (p.position(), p.duration());
        let mut x = bar.left();
        let cy = bar.top() + 16.0;
        let pp = Rect::from_center_size(Pos2::new(x + 14.0, cy), Vec2::splat(28.0));
        let pr = ui.interact(pp, uid("vplay"), Sense::click());
        if p.playing() {
            for dx in [-4.0, 4.0] {
                painter.rect_filled(Rect::from_center_size(pp.center() + Vec2::new(dx, 0.0), Vec2::new(4.0, 16.0)), 1, TEXT());
            }
        } else {
            paint_icon(&painter, Icon::Play, pp.shrink(6.0), TEXT());
        }
        if pr.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            if p.playing() { p.pause() } else { p.play() }
        }
        x += 36.0;
        let time = format!("{} / {}", mmss(pos), mmss(dur));
        let tg = ui.painter().layout_no_wrap(time, FontId::proportional(12.5), TEXT());
        let tw = tg.size().x;
        painter.galley(Pos2::new(x, cy - tg.size().y / 2.0), tg, TEXT());
        x += tw + 14.0;
        let mute_r = Rect::from_center_size(Pos2::new(bar.right() - 14.0, cy), Vec2::splat(26.0));
        let vol_r = Rect::from_min_max(Pos2::new(mute_r.left() - 74.0, cy - 8.0), Pos2::new(mute_r.left() - 6.0, cy + 8.0));
        let seek_r = Rect::from_min_max(Pos2::new(x, cy - 8.0), Pos2::new(vol_r.left() - 18.0, cy + 8.0));
        let sr = ui.interact(seek_r, uid("vseek"), Sense::click_and_drag());
        let mut f = if dur > 0.0 { (pos / dur) as f32 } else { 0.0 };
        if let Some(ptr) = sr.interact_pointer_pos().filter(|_| sr.dragged() || sr.clicked()) {
            f = ((ptr.x - seek_r.left()) / seek_r.width()).clamp(0.0, 1.0);
            if sr.drag_stopped() || sr.clicked() || sr.dragged() {
                p.seek(f as f64 * dur);
            }
        }
        let line_y = seek_r.center().y;
        painter.line_segment([Pos2::new(seek_r.left(), line_y), Pos2::new(seek_r.right(), line_y)], Stroke::new(4.0, Color32::from_white_alpha(60)));
        let fx = seek_r.left() + f.clamp(0.0, 1.0) * seek_r.width();
        painter.line_segment([Pos2::new(seek_r.left(), line_y), Pos2::new(fx, line_y)], Stroke::new(4.0, ACCENT()));
        painter.circle_filled(Pos2::new(fx, line_y), if sr.hovered() || sr.dragged() { 7.0 } else { 5.5 }, ACCENT());
        if sr.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let muted = p.muted();
        let vr = ui.interact(vol_r, uid("vvol"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if let Some(ptr) = vr.interact_pointer_pos().filter(|_| vr.dragged() || vr.clicked()) {
            p.set_volume(((ptr.x - vol_r.left()) / vol_r.width()) as f64);
            p.set_muted(false);
        }
        let vol = if muted { 0.0 } else { p.volume() as f32 };
        let vx = vol_r.left() + vol * vol_r.width();
        painter.line_segment([Pos2::new(vol_r.left(), cy), Pos2::new(vol_r.right(), cy)], Stroke::new(3.0, Color32::from_white_alpha(60)));
        painter.line_segment([Pos2::new(vol_r.left(), cy), Pos2::new(vx, cy)], Stroke::new(3.0, TEXT()));
        painter.circle_filled(Pos2::new(vx, cy), if vr.hovered() || vr.dragged() { 6.0 } else { 4.5 }, TEXT());
        vr.tip(tr("Volume"));
        let mr = ui.interact(mute_r, uid("vmute"), Sense::click());
        paint_speaker(&painter, mute_r.shrink(4.0), TEXT(), muted);
        if mr.tip(if muted { tr("Unmute") } else { tr("Mute") }).clicked() {
            p.set_muted(!muted);
        }
    }

    /// Drop the video player when the viewer closes or moves to another item.
    pub(super) fn stop_viewer_video(&mut self) {
        if self.av.video.as_ref().is_some_and(|v| !v.inline) {
            self.av.video = None;
        }
    }

    // ---------- recording ----------

    pub(super) fn start_recording(&mut self) {
        self.av.audio = None;
        self.av.recorder = Some(av::Recorder::start(self.wake.clone()));
    }

    pub(super) fn cancel_recording(&mut self) {
        if let Some(r) = self.av.recorder.take() {
            std::thread::spawn(move || drop(r.finish()));
        }
    }

    fn send_recording(&mut self) {
        let Some(rec) = self.av.recorder.take() else { return };
        let Some(jid) = self.selected.clone() else { return };
        self.av.sending_voice = true;
        let quote = self.reply_to.take().map(Box::new);
        let core = self.core.clone();
        let dir = self.core.data_dir.join("outgoing");
        self.task(
            async move {
                let (path, secs, wf) = tokio::task::spawn_blocking(move || -> anyhow::Result<(std::path::PathBuf, u32, Vec<u8>)> {
                    let pcm = rec.finish();
                    if pcm.len() < av::RATE as usize / 2 {
                        anyhow::bail!("{}", tr("Too short. Hold on a little longer."));
                    }
                    let ogg = av::encode_voice(&pcm)?;
                    std::fs::create_dir_all(&dir)?;
                    let path = dir.join(format!("voice-{}.ogg", chrono::Local::now().format("%Y%m%d-%H%M%S")));
                    std::fs::write(&path, ogg)?;
                    Ok((path, (pcm.len() as f32 / av::RATE as f32).round() as u32, av::waveform(&pcm)))
                })
                .await??;
                let opts = crate::wa::SendOpts { voice: true, seconds: secs, waveform: wf, quote, ..Default::default() };
                core.send_file_opts(Actor::Human, &jid, &path, "", opts).await
            },
            |app, _id| app.av.sending_voice = false,
        );
        // the task reports errors as a toast; clear the "sending" state either way soon after
        let tx = self.done_tx.clone();
        self.core.rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(20)).await;
            let _ = tx.send(Box::new(|app: &mut KestrelApp| app.av.sending_voice = false));
        });
    }

    /// The composer while recording: delete · ● time · live waveform · pause/resume · send.
    pub(super) fn recorder_row(&mut self, ui: &mut egui::Ui) {
        if let Some(e) = self.av.recorder.as_ref().and_then(|r| r.error()) {
            let e = match e.as_str() {
                av::MIC_BLOCKED => tr(av::MIC_BLOCKED).to_string(),
                av::NO_MIC => tr(av::NO_MIC).to_string(),
                _ => e,
            };
            self.av.recorder = None;
            self.toast = Some((e, DANGER, Instant::now()));
            return;
        }
        let Some(rec) = &self.av.recorder else { return };
        let (secs, levels, paused) = (rec.seconds(), rec.levels(), rec.paused());
        ui.ctx().request_repaint_after(Duration::from_millis(80));
        let mut action = 0;
        hrow(ui, |ui| {
            if icon_button(ui, Icon::Trash, tr("Delete")).clicked() {
                action = 1;
            }
            ui.add_space(6.0);
            let (dot, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
            let blink = paused || (ui.input(|i| i.time) * 2.0) as i64 % 2 == 0;
            ui.painter().circle_filled(dot.center(), 5.0, if blink { DANGER } else { DANGER.gamma_multiply(0.3) });
            label(ui, &mmss(secs as f64), 15.0, TEXT());
            ui.add_space(8.0);
            let wave_w = (ui.available_width() - 2.0 * 40.0 - 24.0).max(60.0);
            let (wr, _) = ui.allocate_exact_size(Vec2::new(wave_w, 36.0), Sense::hover());
            let p = ui.painter();
            let n = (wr.width() / 4.0) as usize;
            let start = levels.len().saturating_sub(n);
            for (k, v) in levels[start..].iter().enumerate() {
                let x = if he() { wr.right() - k as f32 * 4.0 - 2.0 } else { wr.left() + k as f32 * 4.0 + 2.0 };
                let bh = 3.0 + v * (wr.height() - 6.0);
                p.line_segment([Pos2::new(x, wr.center().y - bh / 2.0), Pos2::new(x, wr.center().y + bh / 2.0)], Stroke::new(2.4, if paused { MUTED() } else { TEXT() }));
            }
            ui.add_space(6.0);
            let pause = icon_button(ui, if paused { Icon::Mic } else { Icon::Pause }, if paused { tr("Resume") } else { tr("Pause") });
            if pause.clicked() {
                action = 2;
            }
            let (r, b) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
            ui.painter().circle_filled(r.center(), 20.0, ACCENT());
            paint_icon(ui.painter(), Icon::Send, r.shrink(12.0), ON_ACCENT());
            if b.tip(tr("Send")).clicked() || ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
                action = 3;
            }
        });
        match action {
            1 => self.cancel_recording(),
            2 => {
                if let Some(r) = &self.av.recorder {
                    r.set_paused(!r.paused());
                }
            }
            3 => self.send_recording(),
            _ => {}
        }
    }
}

/// A small microphone (for voice message badges and the record button).
pub(super) fn paint_mic(p: &Painter, r: Rect, color: Color32) {
    let at = |x: f32, y: f32| Pos2::new(r.left() + x * r.width(), r.top() + y * r.height());
    let s = Stroke::new((r.width() * 0.11).max(1.4), color);
    p.rect_filled(Rect::from_min_max(at(0.34, 0.04), at(0.66, 0.6)), r.width() * 0.16, color);
    p.add(egui::Shape::line(vec![at(0.18, 0.42), at(0.2, 0.58), at(0.3, 0.7), at(0.5, 0.76), at(0.7, 0.7), at(0.8, 0.58), at(0.82, 0.42)], s));
    p.line_segment([at(0.5, 0.76), at(0.5, 0.96)], s);
}

fn paint_headphones(p: &Painter, r: Rect, color: Color32) {
    let at = |x: f32, y: f32| Pos2::new(r.left() + x * r.width(), r.top() + y * r.height());
    let s = Stroke::new(2.0, color);
    let c = at(0.5, 0.55);
    let rad = r.width() * 0.38;
    let pts: Vec<Pos2> = (0..=18).map(|k| c + Vec2::angled((180.0 + k as f32 * 10.0).to_radians()) * rad).collect();
    p.add(egui::Shape::line(pts, s));
    p.rect_filled(Rect::from_min_max(at(0.08, 0.55), at(0.3, 0.9)), 3, color);
    p.rect_filled(Rect::from_min_max(at(0.7, 0.55), at(0.92, 0.9)), 3, color);
}

pub(super) fn paint_speaker(p: &Painter, r: Rect, color: Color32, muted: bool) {
    let at = |x: f32, y: f32| Pos2::new(r.left() + x * r.width(), r.top() + y * r.height());
    p.add(egui::Shape::convex_polygon(vec![at(0.05, 0.36), at(0.26, 0.36), at(0.52, 0.1), at(0.52, 0.9), at(0.26, 0.64), at(0.05, 0.64)], color, Stroke::NONE));
    let s = Stroke::new(1.8, color);
    if muted {
        p.line_segment([at(0.66, 0.34), at(0.94, 0.66)], s);
        p.line_segment([at(0.94, 0.34), at(0.66, 0.66)], s);
    } else {
        for (k, rad) in [(0, 0.16f32), (1, 0.3)] {
            let c = at(0.52, 0.5);
            let pts: Vec<Pos2> = (0..=8).map(|i| c + Vec2::angled((-50.0 + i as f32 * 12.5).to_radians()) * r.width() * (rad + 0.1 * k as f32)).collect();
            p.add(egui::Shape::line(pts, s));
        }
    }
}
