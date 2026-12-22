//! Photos, stickers and video thumbnails as egui textures.
//!
//! Decoding happens off the UI thread; finished images arrive over a channel
//! and become textures on the next frame. Each image is keyed by
//! `"thumb|full" + chat + id`, so a chat scrolls without re-decoding.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Instant;

use egui::{ColorImage, TextureHandle, TextureOptions};

use crate::core::Core;
use crate::store::Message;
use crate::wake::Wake;

pub enum Tex {
    Loading,
    Ready(TextureHandle),
    Failed(String),
}

pub struct MediaCache {
    tex: HashMap<String, Tex>,
    tx: mpsc::Sender<(String, Result<ColorImage, String>)>,
    rx: mpsc::Receiver<(String, Result<ColorImage, String>)>,
    /// Stickers that move, by message.
    moving: HashMap<String, Moving>,
    frames_tx: mpsc::Sender<(String, Vec<(ColorImage, f32)>)>,
    frames_rx: mpsc::Receiver<(String, Vec<(ColorImage, f32)>)>,
}

enum Moving {
    Loading,
    /// An ordinary sticker (or one that couldn't be read).
    Still,
    Ready { frames: Vec<(TextureHandle, f32)>, total: f32, since: Instant, used: Instant },
}

/// Moving stickers kept in memory at once.
const MOVING_MAX: usize = 10;

/// Largest side we upload as a texture; bigger photos are scaled down.
const MAX_SIDE: u32 = 1600;

impl MediaCache {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let (frames_tx, frames_rx) = mpsc::channel();
        Self { tex: HashMap::new(), tx, rx, moving: HashMap::new(), frames_tx, frames_rx }
    }

    /// The picture a moving sticker shows right now; None while it rests on its first one (or
    /// doesn't move at all). Like WhatsApp's: it plays three times when it comes into view, and
    /// again while `play` (the mouse is on it, or its sound is on).
    pub fn sticker_frame(&mut self, ctx: &egui::Context, m: &Message, play: bool) -> Option<TextureHandle> {
        static AT_WORK: AtomicUsize = AtomicUsize::new(0);
        if !m.media_path.ends_with(".webp") {
            return None;
        }
        let key = format!("{}|{}", m.chat_jid, m.id);
        match self.moving.get_mut(&key) {
            Some(Moving::Ready { frames, total, since, used }) => {
                *used = Instant::now();
                let mut t = since.elapsed().as_secs_f32();
                if t > *total * 3.0 {
                    if !play {
                        return None;
                    }
                    *since = Instant::now();
                    t = 0.0;
                }
                let mut at = t % *total;
                for (tex, secs) in frames.iter() {
                    if at < *secs {
                        ctx.request_repaint_after(std::time::Duration::from_secs_f32((*secs - at).max(0.015)));
                        return Some(tex.clone());
                    }
                    at -= secs;
                }
                frames.last().map(|f| f.0.clone())
            }
            Some(_) => None,
            None => {
                if AT_WORK.load(Ordering::Relaxed) >= 2 {
                    ctx.request_repaint_after(std::time::Duration::from_millis(150));
                    return None;
                }
                AT_WORK.fetch_add(1, Ordering::Relaxed);
                self.moving.insert(key.clone(), Moving::Loading);
                let (tx, ctx, path) = (self.frames_tx.clone(), Wake::of(ctx), m.media_path.clone());
                std::thread::spawn(move || {
                    let frames = std::fs::read(&path).ok().and_then(|b| sticker_frames(&b)).unwrap_or_default();
                    AT_WORK.fetch_sub(1, Ordering::Relaxed);
                    let _ = tx.send((key, frames));
                    ctx.request_repaint();
                });
                None
            }
        }
    }

    /// Turn finished decodes into textures.
    pub fn pump(&mut self, ctx: &egui::Context) {
        while let Ok((key, res)) = self.rx.try_recv() {
            let t = match res {
                Ok(img) => Tex::Ready(ctx.load_texture(key.clone(), img, TextureOptions::LINEAR)),
                Err(e) => Tex::Failed(e),
            };
            self.tex.insert(key, t);
        }
        while let Ok((key, frames)) = self.frames_rx.try_recv() {
            if frames.is_empty() {
                self.moving.insert(key, Moving::Still);
                continue;
            }
            let ready = |m: &Moving| if let Moving::Ready { used, .. } = m { Some(*used) } else { None };
            if self.moving.values().filter(|m| ready(m).is_some()).count() >= MOVING_MAX {
                if let Some(old) = self.moving.iter().filter_map(|(k, m)| Some((ready(m)?, k.clone()))).min().map(|(_, k)| k) {
                    self.moving.remove(&old);
                }
            }
            let total = frames.iter().map(|f| f.1).sum();
            let frames = frames.into_iter().enumerate().map(|(i, (img, secs))| (ctx.load_texture(format!("{key}|{i}"), img, TextureOptions::LINEAR), secs)).collect();
            self.moving.insert(key, Moving::Ready { frames, total, since: Instant::now(), used: Instant::now() });
        }
    }

    pub fn get(&self, key: &str) -> Option<&Tex> {
        self.tex.get(key)
    }

    /// The inline preview WhatsApp ships inside the message (tiny JPEG).
    pub fn thumb(&mut self, ctx: &egui::Context, m: &Message, bytes: Option<Vec<u8>>) -> Option<&Tex> {
        let key = format!("thumb|{}|{}", m.chat_jid, m.id);
        if !self.tex.contains_key(&key) {
            let Some(bytes) = bytes.filter(|b| !b.is_empty()) else { return None };
            self.tex.insert(key.clone(), Tex::Loading);
            let (tx, ctx) = (self.tx.clone(), Wake::of(ctx));
            let k = key.clone();
            std::thread::spawn(move || {
                let _ = tx.send((k, decode(&bytes)));
                ctx.request_repaint();
            });
        }
        self.tex.get(&key)
    }

    /// The full image: downloads it once, then decodes from disk.
    pub fn full(&mut self, ctx: &egui::Context, core: &Arc<Core>, m: &Message) -> Option<&Tex> {
        let key = format!("full|{}|{}", m.chat_jid, m.id);
        if !self.tex.contains_key(&key) {
            self.tex.insert(key.clone(), Tex::Loading);
            let (tx, ctx, core) = (self.tx.clone(), Wake::of(ctx), core.clone());
            let (chat, id, k) = (m.chat_jid.clone(), m.id.clone(), key.clone());
            core.clone().rt.spawn(async move {
                let res = match core.download(&chat, &id).await {
                    Ok(path) => tokio::task::spawn_blocking(move || std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| decode(&b)))
                        .await
                        .unwrap_or_else(|e| Err(e.to_string())),
                    Err(e) => Err(e.to_string()),
                };
                let _ = tx.send((k, res));
                ctx.request_repaint();
            });
        }
        self.tex.get(&key)
    }

    /// A profile photo (small), fetched at most a few at a time.
    pub fn avatar(&mut self, ctx: &egui::Context, core: &Arc<Core>, jid: &str) -> Option<TextureHandle> {
        static IN_FLIGHT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        if jid.is_empty() || jid.ends_with("@broadcast") || jid.ends_with("@newsletter") {
            return None;
        }
        let key = format!("avatar|{jid}");
        match self.tex.get(&key) {
            Some(Tex::Ready(t)) => return Some(t.clone()),
            Some(_) => return None,
            None => {}
        }
        if IN_FLIGHT.load(std::sync::atomic::Ordering::Relaxed) >= 4 {
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
            return None;
        }
        IN_FLIGHT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.tex.insert(key.clone(), Tex::Loading);
        let (tx, ctx, core, jid) = (self.tx.clone(), Wake::of(ctx), core.clone(), jid.to_string());
        core.clone().rt.spawn(async move {
            let res = match core.wa.avatar(&core, &jid).await {
                Some(path) => tokio::task::spawn_blocking(move || std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| decode(&b)))
                    .await
                    .unwrap_or_else(|e| Err(e.to_string())),
                None => Err("none".into()),
            };
            IN_FLIGHT.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
            let _ = tx.send((key, res));
            ctx.request_repaint();
        });
        None
    }

    pub fn forget_avatar(&mut self, jid: &str) {
        self.tex.remove(&format!("avatar|{jid}"));
    }

    /// Any local image file (media previews before sending).
    pub fn file(&mut self, ctx: &egui::Context, path: &std::path::Path) -> Option<&Tex> {
        let key = format!("file|{}", path.display());
        if !self.tex.contains_key(&key) {
            self.tex.insert(key.clone(), Tex::Loading);
            let (tx, ctx, p, k) = (self.tx.clone(), Wake::of(ctx), path.to_path_buf(), key.clone());
            std::thread::spawn(move || {
                let _ = tx.send((k, std::fs::read(&p).map_err(|e| e.to_string()).and_then(|b| decode(&b))));
                ctx.request_repaint();
            });
        }
        self.tex.get(&key)
    }

    /// First page of a local PDF (the preview on the send screen).
    pub fn pdf_first_page(&mut self, ctx: &egui::Context, path: &std::path::Path) -> Option<&Tex> {
        let key = format!("pdf|{}", path.display());
        if !self.tex.contains_key(&key) {
            self.tex.insert(key.clone(), Tex::Loading);
            let (tx, ctx, p, k) = (self.tx.clone(), Wake::of(ctx), path.to_path_buf(), key.clone());
            std::thread::spawn(move || {
                let res = crate::pdf::Doc::open(&p).and_then(|d| d.render(0, 700)).map_err(|e| e.to_string());
                let _ = tx.send((k, res));
                ctx.request_repaint();
            });
        }
        self.tex.get(&key)
    }

    /// A video file's preview frame (from Windows' thumbnail of it).
    pub fn video_thumb(&mut self, ctx: &egui::Context, path: &std::path::Path) -> Option<&Tex> {
        let key = format!("vthumb|{}", path.display());
        if !self.tex.contains_key(&key) {
            self.tex.insert(key.clone(), Tex::Loading);
            let (tx, ctx, p, k) = (self.tx.clone(), Wake::of(ctx), path.to_path_buf(), key.clone());
            std::thread::spawn(move || {
                let res = crate::av::video_info(&p).map_err(|e| e.to_string()).and_then(|v| if v.thumb.is_empty() { Err("no preview".to_string()) } else { decode(&v.thumb) });
                let _ = tx.send((k, res));
                ctx.request_repaint();
            });
        }
        self.tex.get(&key)
    }

    pub fn forget(&mut self, m: &Message) {
        self.tex.remove(&format!("full|{}|{}", m.chat_jid, m.id));
    }
}

/// The pictures of an animated WebP and how long each stays, small enough for a chat.
/// None for an ordinary one.
fn sticker_frames(bytes: &[u8]) -> Option<Vec<(ColorImage, f32)>> {
    use image::AnimationDecoder as _;
    let dec = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    if !dec.has_animation() {
        return None;
    }
    let mut out = Vec::new();
    for f in dec.into_frames().take(120) {
        let Ok(f) = f else { break };
        let (n, d) = f.delay().numer_denom_ms();
        let secs = (n as f32 / d.max(1) as f32 / 1000.0).clamp(0.02, 2.0);
        let img = f.into_buffer();
        let k = (200.0 / img.width().max(img.height()).max(1) as f32).min(1.0);
        let small = image::imageops::thumbnail(&img, ((img.width() as f32 * k) as u32).max(1), ((img.height() as f32 * k) as u32).max(1));
        out.push((ColorImage::from_rgba_unmultiplied([small.width() as usize, small.height() as usize], small.as_raw()), secs));
    }
    (out.len() > 1).then_some(out)
}

fn decode(bytes: &[u8]) -> Result<ColorImage, String> {
    let img = oriented(image::ImageReader::new(std::io::Cursor::new(bytes))).map_err(|e| e.to_string())?;
    let img = if img.width() > MAX_SIDE || img.height() > MAX_SIDE { img.thumbnail(MAX_SIDE, MAX_SIDE) } else { img };
    let rgba = img.to_rgba8();
    Ok(ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()))
}

/// Open a file with its default Windows app (photos, video player, PDF reader...).
pub fn open_with_system(path: &std::path::Path) {
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(not(windows))]
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}

/// What the media part of a message looks like, read from its original protobuf.
#[derive(Default, Clone)]
pub struct MediaInfo {
    pub kind: MediaKind,
    pub thumb: Option<Vec<u8>>,
    pub width: u32,
    pub height: u32,
    pub seconds: u32,
    pub file_name: String,
    pub size: u64,
    pub caption: String,
    pub voice: bool,
    /// A sticker that comes with a sound.
    pub sound: bool,
    /// PDF page count, when the sender's app filled it in.
    pub pages: u32,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    #[default]
    None,
    Image,
    Sticker,
    Video,
    Gif,
    Audio,
    Document,
}

pub fn media_info(m: &Message) -> MediaInfo {
    use whatsapp_rust::waproto::prelude::ProtoMessage as _;
    use whatsapp_rust::waproto::whatsapp as wa;
    use whatsapp_rust::proto_helpers::MessageExt as _;
    let Some(raw) = m.raw.as_deref() else { return MediaInfo::default() };
    let Ok(msg) = wa::Message::decode_from_slice(raw) else { return MediaInfo::default() };
    let b = msg.get_base_message();
    let mut i = MediaInfo { caption: b.get_caption().unwrap_or("").to_string(), ..Default::default() };
    if let Some(x) = b.image_message.as_option() {
        i.kind = MediaKind::Image;
        i.thumb = x.jpeg_thumbnail.clone();
        i.width = x.width.unwrap_or(0);
        i.height = x.height.unwrap_or(0);
        i.size = x.file_length.unwrap_or(0);
    } else if let Some(x) = b.video_message.as_option() {
        i.kind = if x.gif_playback == Some(true) { MediaKind::Gif } else { MediaKind::Video };
        i.thumb = x.jpeg_thumbnail.clone();
        i.width = x.width.unwrap_or(0);
        i.height = x.height.unwrap_or(0);
        i.seconds = x.seconds.unwrap_or(0);
        i.size = x.file_length.unwrap_or(0);
    } else if let Some(x) = b.sticker_message.as_option() {
        i.kind = MediaKind::Sticker;
        i.sound = x.audio.is_some();
        i.thumb = x.png_thumbnail.clone();
        i.width = x.width.unwrap_or(0);
        i.height = x.height.unwrap_or(0);
    } else if let Some(x) = b.audio_message.as_option() {
        i.kind = MediaKind::Audio;
        i.seconds = x.seconds.unwrap_or(0);
        i.voice = x.ptt == Some(true);
        i.size = x.file_length.unwrap_or(0);
    } else if let Some(x) = b.document_message.as_option() {
        i.kind = MediaKind::Document;
        i.thumb = x.jpeg_thumbnail.clone();
        i.pages = x.page_count.unwrap_or(0);
        i.file_name = x.file_name.clone().or_else(|| x.title.clone()).unwrap_or_else(|| "file".into());
        i.size = x.file_length.unwrap_or(0);
    }
    i
}

pub fn human_size(n: u64) -> String {
    match n {
        0 => String::new(),
        n if n < 1024 => format!("{n} B"),
        n if n < 1024 * 1024 => format!("{:.0} KB", n as f64 / 1024.0),
        n => format!("{:.1} MB", n as f64 / 1024.0 / 1024.0),
    }
}

/// Decode an image the right way up (phone photos often carry an EXIF rotation).
fn oriented<R: std::io::BufRead + std::io::Seek>(reader: image::ImageReader<R>) -> image::ImageResult<image::DynamicImage> {
    use image::ImageDecoder as _;
    let mut dec = reader.with_guessed_format()?.into_decoder()?;
    let orientation = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(dec)?;
    img.apply_orientation(orientation);
    Ok(img)
}

pub fn open_oriented(path: &std::path::Path) -> anyhow::Result<image::DynamicImage> {
    Ok(oriented(image::ImageReader::open(path)?)?)
}
