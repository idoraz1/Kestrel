//! Pictures for calls and the camera.
//!
//! WhatsApp's call engine carries H.264 but never touches pixels, so this is the pixel half,
//! done with what Windows ships (Media Foundation): open the camera or grab a screen, encode,
//! and decode what the other side sends. Nothing here opens a camera by itself: a camera or a
//! screen is only read between `Outgoing::start` / `Camera::start` and their drop.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};

/// Errors the UI translates.
pub const CAM_BLOCKED: &str = "Kestrel isn't allowed to use the camera. Turn on Settings → Privacy & security → Camera → Let desktop apps access your camera.";
pub const NO_CAM: &str = "No camera found.";
pub const CAM_BUSY: &str = "Another app is using the camera.";

/// Pictures per second we send in a call (WhatsApp's own compatible cadence).
pub const FPS: u32 = 15;
const BITRATE_START: u32 = 700_000;
const BITRATE_MIN: u32 = 150_000;
const BITRATE_MAX: u32 = 1_500_000;

// ------------------------------------------------------------------ pictures

/// One picture as cameras and codecs like it: a full-size Y plane, then U and V
/// interleaved at half size. Rows are tight. Width and height are even.
#[derive(Clone, Default)]
pub struct Nv12 {
    pub w: usize,
    pub h: usize,
    pub data: Vec<u8>,
}

impl Nv12 {
    pub fn new(w: usize, h: usize) -> Nv12 {
        let (w, h) = (w & !1, h & !1);
        let mut data = vec![16; w * h * 3 / 2];
        data[w * h..].fill(128);
        Nv12 { w, h, data }
    }

    /// From tight or padded NV12 rows. `rows` is the height of the buffer's Y plane.
    fn from_buffer(buf: &[u8], stride: usize, rows: usize, w: usize, h: usize) -> Option<Nv12> {
        let (w, h) = (w & !1, h & !1);
        if w == 0 || h == 0 || stride < w || rows < h || buf.len() < stride * rows + stride * (h / 2 - 1) + w {
            return None;
        }
        let mut data = Vec::with_capacity(w * h * 3 / 2);
        for y in 0..h {
            data.extend_from_slice(&buf[y * stride..y * stride + w]);
        }
        let uv = &buf[stride * rows..];
        for y in 0..h / 2 {
            data.extend_from_slice(&uv[y * stride..y * stride + w]);
        }
        Some(Nv12 { w, h, data })
    }

    /// From BGRA rows (a screen), shrunk to `w`×`h` by averaging, so text stays readable.
    pub fn from_bgra(src: &[u8], stride: usize, sw: usize, sh: usize, w: usize, h: usize) -> Nv12 {
        let mut out = Nv12::new(w, h);
        let (w, h) = (out.w, out.h);
        if sw == 0 || sh == 0 || src.len() < stride * (sh - 1) + sw * 4 {
            return out;
        }
        // one row of averaged pixels at a time
        let mut rgb = vec![[0u8; 3]; w * h];
        for y in 0..h {
            let (y0, y1) = (y * sh / h, ((y + 1) * sh / h).max(y * sh / h + 1));
            for x in 0..w {
                let (x0, x1) = (x * sw / w, ((x + 1) * sw / w).max(x * sw / w + 1));
                let mut sum = [0u32; 3];
                for yy in y0..y1 {
                    for p in src[yy * stride + x0 * 4..yy * stride + x1 * 4].chunks_exact(4) {
                        sum[0] += p[2] as u32;
                        sum[1] += p[1] as u32;
                        sum[2] += p[0] as u32;
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)) as u32;
                rgb[y * w + x] = [(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8];
            }
        }
        let (ys, uvs) = out.data.split_at_mut(w * h);
        for (d, p) in ys.iter_mut().zip(&rgb) {
            *d = ((66 * p[0] as i32 + 129 * p[1] as i32 + 25 * p[2] as i32 + 128 + (16 << 8)) >> 8) as u8;
        }
        for y in 0..h / 2 {
            for x in 0..w / 2 {
                let at = |dx: usize, dy: usize| rgb[(y * 2 + dy) * w + x * 2 + dx];
                let mut s = [0i32; 3];
                for p in [at(0, 0), at(1, 0), at(0, 1), at(1, 1)] {
                    for c in 0..3 {
                        s[c] += p[c] as i32;
                    }
                }
                let [r, g, b] = [s[0] / 4, s[1] / 4, s[2] / 4];
                uvs[y * w + x * 2] = ((-38 * r - 74 * g + 112 * b + 128 + (128 << 8)) >> 8) as u8;
                uvs[y * w + x * 2 + 1] = ((112 * r - 94 * g - 18 * b + 128 + (128 << 8)) >> 8) as u8;
            }
        }
        out
    }

    /// The same picture at another size (bilinear).
    pub fn scaled(&self, w: usize, h: usize) -> Nv12 {
        let mut out = Nv12::new(w, h);
        if (out.w, out.h) == (self.w, self.h) {
            return self.clone();
        }
        if self.w < 2 || self.h < 2 {
            return out;
        }
        let (w, h) = (out.w, out.h);
        let (sy, suv) = self.data.split_at(self.w * self.h);
        let (dy, duv) = out.data.split_at_mut(w * h);
        scale_plane(sy, self.w, self.h, 1, dy, w, h);
        scale_plane(suv, self.w / 2, self.h / 2, 2, duv, w / 2, h / 2);
        out
    }

    /// For the screen: turned by `quarter` clockwise quarter turns, mirrored for a self view.
    pub fn to_image(&self, quarter: u8, mirror: bool) -> egui::ColorImage {
        let (w, h) = (self.w, self.h);
        let (ys, uvs) = self.data.split_at(w * h);
        let (ow, oh) = if quarter % 2 == 1 { (h, w) } else { (w, h) };
        let mut px = vec![egui::Color32::BLACK; ow * oh];
        for y in 0..h {
            let uv = &uvs[(y / 2) * w..(y / 2) * w + w];
            for x in 0..w {
                let c = 298 * (ys[y * w + x] as i32 - 16);
                let (u, v) = (uv[x & !1] as i32 - 128, uv[(x & !1) + 1] as i32 - 128);
                let q = |v: i32| (v >> 8).clamp(0, 255) as u8;
                let col = egui::Color32::from_rgb(q(c + 409 * v + 128), q(c - 100 * u - 208 * v + 128), q(c + 516 * u + 128));
                let (mut ox, oy) = match quarter & 3 {
                    0 => (x, y),
                    1 => (h - 1 - y, x),
                    2 => (w - 1 - x, h - 1 - y),
                    _ => (y, w - 1 - x),
                };
                if mirror {
                    ox = ow - 1 - ox;
                }
                px[oy * ow + ox] = col;
            }
        }
        egui::ColorImage::new([ow, oh], px)
    }
}

fn scale_plane(src: &[u8], sw: usize, sh: usize, ch: usize, dst: &mut [u8], dw: usize, dh: usize) {
    for y in 0..dh {
        let fy = ((y * 2 + 1) * sh * 128 / dh).saturating_sub(128);
        let (y0, ty) = ((fy >> 8).min(sh - 1), (fy & 255) as u32);
        let y1 = (y0 + 1).min(sh - 1);
        for x in 0..dw {
            let fx = ((x * 2 + 1) * sw * 128 / dw).saturating_sub(128);
            let (x0, tx) = ((fx >> 8).min(sw - 1), (fx & 255) as u32);
            let x1 = (x0 + 1).min(sw - 1);
            for c in 0..ch {
                let p = |x: usize, y: usize| src[(y * sw + x) * ch + c] as u32;
                let a = p(x0, y0) * (256 - tx) + p(x1, y0) * tx;
                let b = p(x0, y1) * (256 - tx) + p(x1, y1) * tx;
                dst[(y * dw + x) * ch + c] = ((a * (256 - ty) + b * ty + (1 << 15)) >> 16) as u8;
            }
        }
    }
}

/// The largest even size with the same shape that fits in `mw`×`mh` (never larger than the original).
pub fn fit(w: usize, h: usize, mw: usize, mh: usize) -> (usize, usize) {
    if w == 0 || h == 0 {
        return (2, 2);
    }
    let k = (mw as f64 / w as f64).min(mh as f64 / h as f64).min(1.0);
    let even = |v: f64| ((v.round() as usize) & !1).max(2);
    (even(w as f64 * k), even(h as f64 * k))
}

/// WhatsApp's frame rotation (0..3) as clockwise quarter turns to show it upright:
/// it writes "rotate 90" as 3 and "rotate 270" as 1.
pub fn upright_turns(orientation: u8) -> u8 {
    orientation.wrapping_neg() & 3
}

/// The next bitrate after the other side reported how much it lost (in 256ths).
pub fn next_bitrate(now: u32, fraction_lost: u8) -> u32 {
    match fraction_lost {
        0..=5 => now + now / 20,        // under 2%: creep up
        6..=20 => now,                  // up to 8%: hold
        _ => now - now * (fraction_lost as u32).min(128) / 512, // back off with the loss
    }
    .clamp(BITRATE_MIN, BITRATE_MAX)
}

/// Annex-B units in a buffer: (type, whole unit without its start code).
fn nal_units(au: &[u8]) -> Vec<(u8, &[u8])> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= au.len() {
        if au[i] == 0 && au[i + 1] == 0 && au[i + 2] == 1 {
            starts.push(i);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::new();
    for (n, &s) in starts.iter().enumerate() {
        let mut e = starts.get(n + 1).copied().unwrap_or(au.len());
        while e > s + 3 && au[e - 1] == 0 && n + 1 < starts.len() {
            e -= 1;
        }
        if e > s + 3 {
            out.push((au[s + 3] & 0x1F, &au[s + 3..e]));
        }
    }
    out
}

// ------------------------------------------------------------------ live pictures

/// The newest picture of something moving, for the UI. `seq` changes with every picture.
#[derive(Clone, Default)]
pub struct Live(Arc<LiveInner>);

#[derive(Default)]
struct LiveInner {
    seq: AtomicU64,
    img: Mutex<Option<Arc<egui::ColorImage>>>,
    at: Mutex<Option<Instant>>,
}

impl Live {
    pub fn set(&self, img: egui::ColorImage) {
        if let Ok(mut i) = self.0.img.lock() {
            *i = Some(Arc::new(img));
        }
        if let Ok(mut t) = self.0.at.lock() {
            *t = Some(Instant::now());
        }
        self.0.seq.fetch_add(1, Ordering::Release);
    }

    pub fn clear(&self) {
        if let Ok(mut i) = self.0.img.lock() {
            *i = None;
        }
        self.0.seq.fetch_add(1, Ordering::Release);
    }

    pub fn seq(&self) -> u64 {
        self.0.seq.load(Ordering::Acquire)
    }

    pub fn get(&self) -> Option<Arc<egui::ColorImage>> {
        self.0.img.lock().ok()?.clone()
    }
}

/// Where outgoing pictures come from.
#[derive(Clone, PartialEq, Debug)]
pub enum Source {
    /// A camera's id, or None for the first one.
    Camera(Option<String>),
    Screen(ScreenTarget),
}

/// A monitor or a window to share, by its Windows handle.
#[derive(Clone, PartialEq, Debug)]
pub struct ScreenTarget {
    pub handle: isize,
    pub window: bool,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CameraInfo {
    pub id: String,
    pub name: String,
}

// ------------------------------------------------------------------ outgoing

/// The camera (or a shared screen) being encoded for a call. Dropping it closes the camera.
pub struct Outgoing {
    stop: Arc<AtomicBool>,
    source: Arc<Mutex<(u64, Source)>>,
    force_key: Arc<AtomicBool>,
    bitrate: Arc<AtomicU32>,
    pub preview: Live,
    error: Arc<Mutex<Option<String>>>,
}

/// An encoded picture ready to send: Annex-B H.264 and when it was taken.
pub struct Encoded {
    pub data: Vec<u8>,
    pub at: Instant,
    pub key: bool,
}

impl Outgoing {
    /// Start reading `source`, handing each encoded picture to `send` (which returns false once
    /// nobody wants them any more). `on_picture` runs after each preview, to repaint.
    pub fn start(
        source: Source,
        mut send: impl FnMut(Encoded) -> bool + Send + 'static,
        on_picture: impl Fn() + Send + 'static,
    ) -> Result<Outgoing> {
        let o = Outgoing {
            stop: Default::default(),
            source: Arc::new(Mutex::new((0, source))),
            force_key: Arc::new(AtomicBool::new(true)),
            bitrate: Arc::new(AtomicU32::new(BITRATE_START)),
            preview: Live::default(),
            error: Default::default(),
        };
        let (stop, src, key, rate, live, err) =
            (o.stop.clone(), o.source.clone(), o.force_key.clone(), o.bitrate.clone(), o.preview.clone(), o.error.clone());
        std::thread::Builder::new().name("kestrel-video-out".into()).spawn(move || {
            let mut enc: Option<Encoder> = None;
            while !stop.load(Ordering::Relaxed) {
                let Ok((generation, what)) = src.lock().map(|s| s.clone()) else { break };
                let mirror = matches!(what, Source::Camera(_));
                let mut last = None::<Instant>;
                let went = read_source(&what, &mut |pic: &Nv12| {
                    if stop.load(Ordering::Relaxed) || src.lock().map(|s| s.0 != generation).unwrap_or(true) {
                        return false;
                    }
                    // Keep to the cadence; cameras often run at 30.
                    let now = Instant::now();
                    if last.is_some_and(|t| now.duration_since(t) < Duration::from_millis(1000 / FPS as u64 - 12)) {
                        return true;
                    }
                    last = Some(now);
                    if let Ok(mut e) = err.lock() {
                        *e = None;
                    }
                    let max = if mirror { (640, 480) } else { (1280, 720) };
                    let (w, h) = fit(pic.w, pic.h, max.0, max.1);
                    let pic = pic.scaled(w, h);
                    live.set(pic.to_image(0, mirror));
                    on_picture();
                    if enc.as_ref().is_none_or(|e| (e.w, e.h) != (pic.w, pic.h)) {
                        match Encoder::new(pic.w, pic.h, FPS, rate.load(Ordering::Relaxed)) {
                            Ok(e) => enc = Some(e),
                            Err(e) => {
                                if let Ok(mut slot) = err.lock() {
                                    *slot = Some(format!("Couldn't encode video: {e}"));
                                }
                                return true;
                            }
                        }
                    }
                    let Some(e) = enc.as_mut() else { return true };
                    e.set_bitrate(rate.load(Ordering::Relaxed));
                    let k = key.swap(false, Ordering::Relaxed);
                    match e.encode(&pic, k) {
                        Ok(units) => units.into_iter().all(|(data, key)| send(Encoded { data, at: now, key })),
                        Err(e) => {
                            log::warn!("video encode: {e}");
                            enc = None;
                            key.store(true, Ordering::Relaxed);
                            true
                        }
                    }
                });
                live.clear();
                match went {
                    Ok(true) => {} // told to stop, or to switch
                    Ok(false) => {
                        // the window was closed or the camera unplugged
                        if let Ok(mut e) = err.lock() {
                            *e = Some(if mirror { NO_CAM.into() } else { "The shared window was closed.".into() });
                        }
                    }
                    Err(e) => {
                        log::warn!("video source: {e}");
                        if let Ok(mut slot) = err.lock() {
                            *slot = Some(camera_message(&e, mirror));
                        }
                    }
                }
                on_picture();
                // Wait for a switch or the end instead of retrying in a loop.
                while !stop.load(Ordering::Relaxed) && src.lock().map(|s| s.0 == generation).unwrap_or(false) {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            live.clear();
        })?;
        Ok(o)
    }

    /// Move to another camera, or between camera and screen, without renegotiating the call.
    pub fn switch(&self, to: Source) {
        if let Ok(mut s) = self.source.lock() {
            if s.1 != to {
                *s = (s.0 + 1, to);
            }
        }
        self.need_key();
    }

    pub fn source(&self) -> Option<Source> {
        self.source.lock().ok().map(|s| s.1.clone())
    }

    pub fn sharing_screen(&self) -> bool {
        matches!(self.source(), Some(Source::Screen(_)))
    }

    /// The other side can't show anything until it gets a whole picture.
    pub fn need_key(&self) {
        self.force_key.store(true, Ordering::Relaxed);
    }

    /// The other side reported how much of our video it lost (0..=255 of 256).
    pub fn on_loss(&self, fraction_lost: u8) {
        let now = self.bitrate.load(Ordering::Relaxed);
        self.bitrate.store(next_bitrate(now, fraction_lost), Ordering::Relaxed);
    }

    pub fn error(&self) -> Option<String> {
        self.error.lock().ok()?.clone()
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for Outgoing {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Just the camera's picture, for taking a photo. Dropping it closes the camera.
pub struct Camera {
    stop: Arc<AtomicBool>,
    pub live: Live,
    /// The newest picture at full size, not mirrored.
    full: Arc<Mutex<Option<Nv12>>>,
    error: Arc<Mutex<Option<String>>>,
}

impl Camera {
    pub fn start(id: Option<String>, on_picture: impl Fn() + Send + 'static) -> Result<Camera> {
        let c = Camera { stop: Default::default(), live: Live::default(), full: Default::default(), error: Default::default() };
        let (stop, live, full, err) = (c.stop.clone(), c.live.clone(), c.full.clone(), c.error.clone());
        std::thread::Builder::new().name("kestrel-camera".into()).spawn(move || {
            let r = read_camera(id.as_deref(), (1920, 1080), &mut |pic| {
                let (w, h) = fit(pic.w, pic.h, 960, 720);
                live.set(pic.scaled(w, h).to_image(0, true));
                if let Ok(mut f) = full.lock() {
                    *f = Some(pic.clone());
                }
                on_picture();
                !stop.load(Ordering::Relaxed)
            });
            let msg = match r {
                Ok(true) => None,
                Ok(false) => Some(NO_CAM.to_string()),
                Err(e) => Some(camera_message(&e, true)),
            };
            if let (Some(m), Ok(mut e)) = (msg, err.lock()) {
                *e = Some(m);
            }
            on_picture();
        })?;
        Ok(c)
    }

    /// The picture right now, as a JPEG.
    pub fn snap(&self) -> Result<Vec<u8>> {
        let pic = self.full.lock().ok().and_then(|f| f.clone()).ok_or_else(|| anyhow!("The camera isn't ready yet"))?;
        jpeg(&pic)
    }

    pub fn error(&self) -> Option<String> {
        self.error.lock().ok()?.clone()
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn jpeg(pic: &Nv12) -> Result<Vec<u8>> {
    let img = pic.to_image(0, false);
    let rgb: Vec<u8> = img.pixels().iter().flat_map(|c| [c.r(), c.g(), c.b()]).collect();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90).encode(&rgb, img.width() as u32, img.height() as u32, image::ExtendedColorType::Rgb8)?;
    Ok(out)
}

/// Read a camera or screen until `each` returns false (Ok(true)) or the source ends (Ok(false)).
fn read_source(what: &Source, each: &mut dyn FnMut(&Nv12) -> bool) -> Result<bool> {
    match what {
        Source::Camera(id) => read_camera(id.as_deref(), (1280, 720), each),
        Source::Screen(t) => read_screen(t, each),
    }
}

fn camera_message(e: &anyhow::Error, camera: bool) -> String {
    #[cfg(windows)]
    if camera {
        let code = e.downcast_ref::<windows::core::Error>().map(|w| w.code().0 as u32).unwrap_or(0);
        match code {
            0x8007_0005 => return CAM_BLOCKED.into(),
            // the camera is busy: in use, or its stream can't start
            0xC00D_3704 | 0xC00D_3EA3 | 0x8007_00AA | 0x8007_0020 => return CAM_BUSY.into(),
            _ => {}
        }
    }
    if e.to_string() == NO_CAM {
        return NO_CAM.into();
    }
    if camera { format!("Couldn't use the camera: {e}") } else { format!("Couldn't share the screen: {e}") }
}

// ------------------------------------------------------------------ incoming

/// Decodes the pictures of everyone in a call, one decoder each.
#[derive(Clone, Default)]
pub struct Incoming(Arc<Mutex<Vec<(String, Live)>>>);

impl Incoming {
    /// Who is sending pictures, with their newest one.
    pub fn all(&self) -> Vec<(String, Live)> {
        self.0.lock().map(|v| v.clone()).unwrap_or_default()
    }

    pub fn of(&self, who: &str) -> Live {
        let Ok(mut v) = self.0.lock() else { return Live::default() };
        if let Some((_, l)) = v.iter().find(|(w, _)| w == who) {
            return l.clone();
        }
        let l = Live::default();
        v.push((who.to_string(), l.clone()));
        l
    }

    /// `who` stopped sending: forget their last picture.
    pub fn gone(&self, who: &str) {
        if let Ok(mut v) = self.0.lock() {
            v.retain(|(w, _)| w != who);
        }
    }
}

// ------------------------------------------------------------------ Windows

#[cfg(windows)]
pub use win::{Decoder, Encoder, cameras, screens};
#[cfg(windows)]
use win::{read_camera, read_screen};

#[cfg(windows)]
mod win {
    use std::time::{Duration, Instant};

    use anyhow::{Result, anyhow};
    use windows::Foundation::TypedEventHandler;
    use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
    use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
    use windows::Graphics::DirectX::DirectXPixelFormat;
    use windows::Win32::Foundation::{HMODULE, HWND, LPARAM, RECT};
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::IDXGIDevice;
    use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
    use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GWL_EXSTYLE, GetWindowLongW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_EX_TOOLWINDOW,
    };
    use windows::core::{BOOL, GUID, Interface, PWSTR};

    use super::{CameraInfo, NO_CAM, Nv12, ScreenTarget, fit, nal_units};

    /// COM and Media Foundation, once per thread.
    fn init() -> Result<()> {
        thread_local!(static READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
        READY.with(|r| {
            if !r.get() {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                    MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
                }
                r.set(true);
            }
            Ok(())
        })
    }

    fn pack(hi: u32, lo: u32) -> u64 {
        ((hi as u64) << 32) | lo as u64
    }

    fn unpack(v: u64) -> (u32, u32) {
        ((v >> 32) as u32, v as u32)
    }

    unsafe fn video_type(sub: &GUID, w: usize, h: usize, fps: u32) -> Result<IMFMediaType> {
        unsafe {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, sub)?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, pack(w as u32, h as u32))?;
            t.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1))?;
            t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            Ok(t)
        }
    }

    unsafe fn sample_of(data: &[u8], time: i64, dur: i64) -> Result<IMFSample> {
        unsafe {
            let buf = MFCreateMemoryBuffer(data.len() as u32)?;
            let mut p = std::ptr::null_mut();
            buf.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            buf.Unlock()?;
            buf.SetCurrentLength(data.len() as u32)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&buf)?;
            s.SetSampleTime(time)?;
            s.SetSampleDuration(dur)?;
            Ok(s)
        }
    }

    unsafe fn bytes_of(s: &IMFSample) -> Result<Vec<u8>> {
        unsafe {
            let buf = s.ConvertToContiguousBuffer()?;
            let (mut p, mut len) = (std::ptr::null_mut(), 0u32);
            buf.Lock(&mut p, None, Some(&mut len))?;
            let v = std::slice::from_raw_parts(p, len as usize).to_vec();
            buf.Unlock()?;
            Ok(v)
        }
    }

    /// Ask a codec for its next output. `None` when it wants more input first.
    unsafe fn pull(mft: &IMFTransform) -> windows::core::Result<Option<IMFSample>> {
        unsafe {
            let info = mft.GetOutputStreamInfo(0)?;
            let own = info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32 != 0;
            let sample = if own {
                None
            } else {
                let s = MFCreateSample()?;
                s.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max(1))?)?;
                Some(s)
            };
            let mut out = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: std::mem::ManuallyDrop::new(sample), dwStatus: 0, pEvents: std::mem::ManuallyDrop::new(None) }];
            let mut status = 0;
            let r = mft.ProcessOutput(0, &mut out, &mut status);
            let [mut o] = out;
            let sample = std::mem::ManuallyDrop::take(&mut o.pSample);
            drop(std::mem::ManuallyDrop::take(&mut o.pEvents));
            match r {
                Ok(()) => Ok(sample),
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(None),
                Err(e) => Err(e),
            }
        }
    }

    /// H.264 as WhatsApp sends it: Constrained Baseline, no reordering, parameter sets with
    /// every whole picture.
    pub struct Encoder {
        mft: IMFTransform,
        api: ICodecAPI,
        pub w: usize,
        pub h: usize,
        fps: u32,
        n: i64,
        rate: u32,
        /// SPS and PPS, start codes included.
        head: Vec<u8>,
    }

    impl Encoder {
        pub fn new(w: usize, h: usize, fps: u32, bitrate: u32) -> Result<Encoder> {
            init()?;
            unsafe {
                let mft: IMFTransform = CoCreateInstance(&CLSID_MSH264EncoderMFT, None, CLSCTX_INPROC_SERVER)?;
                let api: ICodecAPI = mft.cast()?;
                api.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true))?;
                // not every Windows build takes each of these; the defaults are workable
                let _ = api.SetValue(&CODECAPI_AVEncCommonRateControlMode, &VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32));
                let _ = api.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &VARIANT::from(bitrate));
                let _ = api.SetValue(&CODECAPI_AVEncMPVDefaultBPictureCount, &VARIANT::from(0u32));
                // a whole picture every 4 s, and whenever the other side asks
                let _ = api.SetValue(&CODECAPI_AVEncMPVGOPSize, &VARIANT::from(fps * 4));
                let out = video_type(&MFVideoFormat_H264, w, h, fps)?;
                out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
                out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_ConstrainedBase.0 as u32)?;
                if mft.SetOutputType(0, &out, 0).is_err() {
                    out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)?;
                    mft.SetOutputType(0, &out, 0)?;
                }
                mft.SetInputType(0, &video_type(&MFVideoFormat_NV12, w, h, fps)?, 0)?;
                mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
                mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
                Ok(Encoder { mft, api, w, h, fps, n: 0, rate: bitrate, head: Vec::new() })
            }
        }

        pub fn set_bitrate(&mut self, bitrate: u32) {
            if self.rate != bitrate {
                self.rate = bitrate;
                unsafe {
                    let _ = self.api.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &VARIANT::from(bitrate));
                }
            }
        }

        /// Encode one picture. Returns complete access units, each with "is a whole picture".
        pub fn encode(&mut self, pic: &Nv12, key: bool) -> Result<Vec<(Vec<u8>, bool)>> {
            if (pic.w, pic.h) != (self.w, self.h) {
                return Err(anyhow!("picture size changed"));
            }
            unsafe {
                if key {
                    let _ = self.api.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32));
                }
                let dur = 10_000_000 / self.fps as i64;
                self.mft.ProcessInput(0, &sample_of(&pic.data, self.n * dur, dur)?, 0)?;
                self.n += 1;
                let mut out = Vec::new();
                while let Some(s) = pull(&self.mft)? {
                    let au = bytes_of(&s)?;
                    if !au.is_empty() {
                        out.push(self.complete(au));
                    }
                }
                Ok(out)
            }
        }

        /// Make sure a whole picture carries its parameter sets.
        fn complete(&mut self, au: Vec<u8>) -> (Vec<u8>, bool) {
            let units = nal_units(&au);
            let key = units.iter().any(|u| u.0 == 5);
            let sets: Vec<&[u8]> = units.iter().filter(|u| u.0 == 7 || u.0 == 8).map(|u| u.1).collect();
            if sets.len() >= 2 {
                self.head.clear();
                for s in sets {
                    self.head.extend_from_slice(&[0, 0, 0, 1]);
                    self.head.extend_from_slice(s);
                }
                return (au, key);
            }
            if key && !self.head.is_empty() {
                let mut v = self.head.clone();
                v.extend_from_slice(&au);
                return (v, key);
            }
            (au, key)
        }
    }

    /// H.264 back to pictures. Sizes may change mid-stream (phones adapt to the network).
    pub struct Decoder {
        mft: IMFTransform,
        /// stride, buffer rows, shown width and height
        shape: Option<(usize, usize, usize, usize)>,
        n: i64,
    }

    impl Decoder {
        pub fn new() -> Result<Decoder> {
            init()?;
            unsafe {
                let mft: IMFTransform = CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)?;
                if let Ok(a) = mft.GetAttributes() {
                    let _ = a.SetUINT32(&MF_LOW_LATENCY, 1);
                }
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
                mft.SetInputType(0, &t, 0)?;
                let mut d = Decoder { mft, shape: None, n: 0 };
                // Some builds only offer an output once they have seen a picture size.
                let _ = d.choose_output();
                d.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
                d.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
                Ok(d)
            }
        }

        unsafe fn choose_output(&mut self) -> Result<()> {
            unsafe {
                for i in 0.. {
                    let t = self.mft.GetOutputAvailableType(0, i)?;
                    if t.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12 {
                        continue;
                    }
                    self.mft.SetOutputType(0, &t, 0)?;
                    let (w, h) = unpack(t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0));
                    let stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).ok().filter(|s| *s >= w && *s < 1 << 16).unwrap_or(w);
                    // The buffer is rounded up to 16 rows; the aperture is what to show.
                    let mut area = MFVideoArea::default();
                    let raw = std::slice::from_raw_parts_mut(&mut area as *mut _ as *mut u8, std::mem::size_of::<MFVideoArea>());
                    let (mut sw, mut sh) = (w, h);
                    if t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, raw, None).is_ok() && area.Area.cx > 0 && area.Area.cy > 0 {
                        (sw, sh) = (sw.min(area.Area.cx as u32), sh.min(area.Area.cy as u32));
                    }
                    self.shape = Some((stride as usize, h as usize, sw as usize, sh as usize));
                    return Ok(());
                }
                Err(anyhow!("no picture format"))
            }
        }

        /// Feed one access unit; returns the pictures that are ready.
        pub fn decode(&mut self, au: &[u8]) -> Result<Vec<Nv12>> {
            unsafe {
                self.n += 1;
                self.mft.ProcessInput(0, &sample_of(au, self.n * 333_333, 333_333)?, 0)?;
                let mut out = Vec::new();
                let mut changes = 0;
                loop {
                    match pull(&self.mft) {
                        Ok(Some(s)) => {
                            let b = bytes_of(&s)?;
                            if let Some((stride, rows, w, h)) = self.shape {
                                out.extend(Nv12::from_buffer(&b, stride, rows, w, h));
                            }
                        }
                        Ok(None) => break,
                        Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE && changes < 4 => {
                            changes += 1;
                            self.choose_output()?;
                        }
                        Err(e) => return Err(e.into()),
                    }
                }
                Ok(out)
            }
        }
    }

    // -------------------------------------------------------------- cameras

    unsafe fn text_of(a: &IMFActivate, key: &GUID) -> String {
        unsafe {
            let (mut p, mut n) = (PWSTR::null(), 0);
            if a.GetAllocatedString(key, &mut p, &mut n).is_err() || p.is_null() {
                return String::new();
            }
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as _));
            s
        }
    }

    unsafe fn devices() -> Result<Vec<IMFActivate>> {
        unsafe {
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 1)?;
            let attrs = attrs.ok_or_else(|| anyhow!("no attributes"))?;
            attrs.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
            let (mut list, mut n) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0u32);
            MFEnumDeviceSources(&attrs, &mut list, &mut n)?;
            let mut v = Vec::new();
            for i in 0..n as usize {
                v.extend((*list.add(i)).take());
            }
            if !list.is_null() {
                CoTaskMemFree(Some(list as _));
            }
            Ok(v)
        }
    }

    /// The cameras plugged in. Listing them does not turn any on.
    pub fn cameras() -> Vec<CameraInfo> {
        let list = || -> Result<Vec<CameraInfo>> {
            init()?;
            unsafe {
                Ok(devices()?
                    .iter()
                    .map(|d| CameraInfo {
                        id: text_of(d, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK),
                        name: text_of(d, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME),
                    })
                    .collect())
            }
        };
        list().unwrap_or_default()
    }

    /// How good a camera mode is for `want`: close in size, 15 to 30 pictures a second.
    pub(super) fn mode_score(w: u32, h: u32, fps: f32, want: (u32, u32)) -> i64 {
        if w == 0 || h == 0 {
            return i64::MIN;
        }
        let (a, b) = ((w * h) as i64, (want.0 * want.1) as i64);
        // too big costs more than too small: it is only thrown away
        let size = if a > b { -(a - b) * 2 } else { a - b };
        let speed = if fps < 14.0 { -4_000_000 } else if fps > 31.0 { -100_000 } else { 0 };
        size + speed
    }

    pub(super) fn read_camera(id: Option<&str>, want: (u32, u32), each: &mut dyn FnMut(&Nv12) -> bool) -> Result<bool> {
        init()?;
        unsafe {
            let all = devices()?;
            let dev = all
                .iter()
                .find(|d| id.is_some_and(|id| text_of(d, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK) == id))
                .or(all.first())
                .ok_or_else(|| anyhow!("{NO_CAM}"))?;
            let source: IMFMediaSource = dev.ActivateObject()?;
            let result = read_frames(&source, want, each);
            let _ = source.Shutdown();
            let _ = dev.ShutdownObject();
            result
        }
    }

    unsafe fn read_frames(source: &IMFMediaSource, want: (u32, u32), each: &mut dyn FnMut(&Nv12) -> bool) -> Result<bool> {
        unsafe {
            const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 1)?;
            if let Some(a) = &attrs {
                // lets the reader turn YUY2 or MJPEG cameras into NV12
                a.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            }
            let reader = MFCreateSourceReaderFromMediaSource(source, attrs.as_ref())?;
            let mut best: Option<(i64, u32, u32, u64)> = None;
            for i in 0..512 {
                let Ok(t) = reader.GetNativeMediaType(VIDEO, i) else { break };
                let (w, h) = unpack(t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0));
                let rate = t.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(0);
                let (n, d) = unpack(rate);
                let s = mode_score(w, h, n as f32 / d.max(1) as f32, want);
                if best.is_none_or(|b| s > b.0) {
                    best = Some((s, w, h, rate));
                }
            }
            let (_, w, h, rate) = best.ok_or_else(|| anyhow!("the camera has no video modes"))?;
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, pack(w, h))?;
            if rate != 0 {
                t.SetUINT64(&MF_MT_FRAME_RATE, rate)?;
            }
            reader.SetCurrentMediaType(VIDEO, None, &t)?;
            let mut shape = shape_of(&reader.GetCurrentMediaType(VIDEO)?);
            let mut quiet = Instant::now();
            loop {
                let (mut flags, mut sample) = (0u32, None);
                reader.ReadSample(VIDEO, 0, None, Some(&mut flags), None, Some(&mut sample))?;
                if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0) as u32 != 0 {
                    return Ok(false);
                }
                if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                    shape = shape_of(&reader.GetCurrentMediaType(VIDEO)?);
                }
                let Some(s) = sample else {
                    if quiet.elapsed() > Duration::from_secs(8) {
                        return Err(anyhow!("it sends no pictures"));
                    }
                    continue;
                };
                quiet = Instant::now();
                let b = bytes_of(&s)?;
                let (stride, rows, w, h) = shape;
                if let Some(pic) = Nv12::from_buffer(&b, stride, rows, w, h) {
                    if !each(&pic) {
                        return Ok(true);
                    }
                }
            }
        }
    }

    unsafe fn shape_of(t: &IMFMediaType) -> (usize, usize, usize, usize) {
        unsafe {
            let (w, h) = unpack(t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0));
            let stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).ok().filter(|s| *s >= w && *s < 1 << 16).unwrap_or(w);
            (stride as usize, h as usize, w as usize, h as usize)
        }
    }

    // -------------------------------------------------------------- screens

    /// Monitors and open windows you could share (names only; nothing is captured).
    pub fn screens() -> Vec<ScreenTarget> {
        let mut out: Vec<ScreenTarget> = Vec::new();
        unsafe extern "system" fn monitor(m: HMONITOR, _: HDC, _: *mut RECT, p: LPARAM) -> BOOL {
            unsafe {
                let out = &mut *(p.0 as *mut Vec<ScreenTarget>);
                let mut i = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                if GetMonitorInfoW(m, &mut i).as_bool() {
                    let r = i.rcMonitor;
                    out.push(ScreenTarget { handle: m.0 as isize, window: false, name: format!("{}×{}", r.right - r.left, r.bottom - r.top) });
                }
            }
            true.into()
        }
        unsafe extern "system" fn window(w: HWND, p: LPARAM) -> BOOL {
            unsafe {
                let out = &mut *(p.0 as *mut Vec<ScreenTarget>);
                let tool = GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
                let mut pid = 0;
                GetWindowThreadProcessId(w, Some(&mut pid));
                if IsWindowVisible(w).as_bool() && !IsIconic(w).as_bool() && !tool && pid != std::process::id() && !cloaked(w) {
                    let mut buf = [0u16; 256];
                    let n = GetWindowTextW(w, &mut buf).max(0) as usize;
                    let name = String::from_utf16_lossy(&buf[..n]);
                    if !name.trim().is_empty() {
                        out.push(ScreenTarget { handle: w.0 as isize, window: true, name });
                    }
                }
            }
            true.into()
        }
        unsafe {
            let p = LPARAM(&mut out as *mut _ as isize);
            let _ = EnumDisplayMonitors(None, None, Some(monitor), p);
            let _ = EnumWindows(Some(window), p);
        }
        out
    }

    /// Store apps keep invisible "cloaked" windows around; they can't be shared.
    unsafe fn cloaked(w: HWND) -> bool {
        use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
        let mut v = 0u32;
        unsafe { DwmGetWindowAttribute(w, DWMWA_CLOAKED, &mut v as *mut _ as _, 4).is_ok() && v != 0 }
    }

    pub(super) fn read_screen(t: &ScreenTarget, each: &mut dyn FnMut(&Nv12) -> bool) -> Result<bool> {
        init()?;
        unsafe {
            if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
                return Err(anyhow!("this version of Windows can't share the screen"));
            }
            let interop: IGraphicsCaptureItemInterop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            let item: GraphicsCaptureItem =
                if t.window { interop.CreateForWindow(HWND(t.handle as _))? } else { interop.CreateForMonitor(HMONITOR(t.handle as _))? };
            let closed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let c = closed.clone();
            item.Closed(&TypedEventHandler::new(move |_, _| {
                c.store(true, std::sync::atomic::Ordering::Relaxed);
                Ok(())
            }))?;
            let (mut dev, mut ctx) = (None, None);
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx))?;
            let dev = dev.ok_or_else(|| anyhow!("no Direct3D device"))?;
            let ctx = ctx.ok_or_else(|| anyhow!("no Direct3D context"))?;
            let rt: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dev.cast::<IDXGIDevice>()?)?.cast()?;
            let mut size = item.Size()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&rt, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size)?;
            let session = pool.CreateCaptureSession(&item)?;
            session.StartCapture()?;
            let mut staging: Option<(ID3D11Texture2D, u32, u32)> = None;
            let mut last: Option<Nv12> = None;
            let result = (|| -> Result<bool> {
                loop {
                    let tick = Instant::now();
                    if closed.load(std::sync::atomic::Ordering::Relaxed) {
                        return Ok(false);
                    }
                    // Nothing new when the screen stands still: the last picture goes again.
                    if let Ok(frame) = pool.TryGetNextFrame() {
                        let now = frame.ContentSize()?;
                        let tex: ID3D11Texture2D = frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()?;
                        let mut d = D3D11_TEXTURE2D_DESC::default();
                        tex.GetDesc(&mut d);
                        if staging.as_ref().is_none_or(|s| (s.1, s.2) != (d.Width, d.Height)) {
                            let desc = D3D11_TEXTURE2D_DESC {
                                Usage: D3D11_USAGE_STAGING,
                                BindFlags: 0,
                                MiscFlags: 0,
                                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                                MipLevels: 1,
                                ArraySize: 1,
                                ..d
                            };
                            let mut s = None;
                            dev.CreateTexture2D(&desc, None, Some(&mut s))?;
                            staging = s.map(|s| (s, d.Width, d.Height));
                        }
                        if let Some((s, tw, th)) = &staging {
                            ctx.CopyResource(s, &tex);
                            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                            ctx.Map(s, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
                            let (w, h) = ((now.Width.max(1) as usize).min(*tw as usize), (now.Height.max(1) as usize).min(*th as usize));
                            let pitch = m.RowPitch as usize;
                            let src = std::slice::from_raw_parts(m.pData as *const u8, pitch * (h - 1) + w * 4);
                            let (ow, oh) = fit(w, h, 1280, 720);
                            last = Some(Nv12::from_bgra(src, pitch, w, h, ow, oh));
                            ctx.Unmap(s, 0);
                        }
                        let _ = frame.Close();
                        if (now.Width, now.Height) != (size.Width, size.Height) && now.Width > 0 && now.Height > 0 {
                            size = now;
                            pool.Recreate(&rt, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size)?;
                        }
                    }
                    if let Some(p) = &last {
                        if !each(p) {
                            return Ok(true);
                        }
                    }
                    std::thread::sleep(Duration::from_millis(1000 / super::FPS as u64).saturating_sub(tick.elapsed()));
                }
            })();
            let _ = session.Close();
            let _ = pool.Close();
            result
        }
    }
}

#[cfg(not(windows))]
mod other {
    use super::*;
    pub struct Encoder {
        pub w: usize,
        pub h: usize,
    }
    impl Encoder {
        pub fn new(_: usize, _: usize, _: u32, _: u32) -> Result<Encoder> {
            anyhow::bail!("video needs Windows")
        }
        pub fn set_bitrate(&mut self, _: u32) {}
        pub fn encode(&mut self, _: &Nv12, _: bool) -> Result<Vec<(Vec<u8>, bool)>> {
            anyhow::bail!("video needs Windows")
        }
    }
    pub struct Decoder;
    impl Decoder {
        pub fn new() -> Result<Decoder> {
            anyhow::bail!("video needs Windows")
        }
        pub fn decode(&mut self, _: &[u8]) -> Result<Vec<Nv12>> {
            anyhow::bail!("video needs Windows")
        }
    }
    pub fn cameras() -> Vec<CameraInfo> {
        Vec::new()
    }
    pub fn screens() -> Vec<ScreenTarget> {
        Vec::new()
    }
    pub(super) fn read_camera(_: Option<&str>, _: (u32, u32), _: &mut dyn FnMut(&Nv12) -> bool) -> Result<bool> {
        anyhow::bail!("{NO_CAM}")
    }
    pub(super) fn read_screen(_: &ScreenTarget, _: &mut dyn FnMut(&Nv12) -> bool) -> Result<bool> {
        anyhow::bail!("sharing needs Windows")
    }
}
#[cfg(not(windows))]
pub use other::{Decoder, Encoder, cameras, screens};
#[cfg(not(windows))]
use other::{read_camera, read_screen};

#[cfg(test)]
mod tests {
    use super::*;

    /// A moving test card: colour bars with a white square sliding across.
    fn card(w: usize, h: usize, t: usize) -> Nv12 {
        let bars = [[200u8, 40, 40], [40, 180, 60], [50, 70, 210], [220, 200, 40]];
        let mut px = vec![0u8; w * h * 4];
        let sx = (t * 8) % (w - 40);
        for y in 0..h {
            for x in 0..w {
                let c = if (sx..sx + 40).contains(&x) && (20..60).contains(&y) { [255; 3] } else { bars[x * 4 / w] };
                px[(y * w + x) * 4..][..4].copy_from_slice(&[c[2], c[1], c[0], 255]);
            }
        }
        Nv12::from_bgra(&px, w * 4, w, h, w, h)
    }

    fn close(a: egui::Color32, b: [u8; 3], by: i32) -> bool {
        (a.r() as i32 - b[0] as i32).abs() <= by && (a.g() as i32 - b[1] as i32).abs() <= by && (a.b() as i32 - b[2] as i32).abs() <= by
    }

    #[test]
    fn colours_survive_the_trip_to_nv12_and_back() {
        let img = card(320, 240, 0).to_image(0, false);
        assert!(close(img[(10, 200)], [200, 40, 40], 4), "{:?}", img[(10, 200)]);
        assert!(close(img[(200, 200)], [50, 70, 210], 4), "{:?}", img[(200, 200)]);
        assert!(close(img[(20, 40)], [255, 255, 255], 4), "{:?}", img[(20, 40)]);
        // half the size: the bars stay where they were
        let half = card(320, 240, 0).scaled(160, 120).to_image(0, false);
        assert_eq!(half.resolution(), [160, 120]);
        assert!(close(half[(150, 100)], [220, 200, 40], 4), "{:?}", half[(150, 100)]);
    }

    #[test]
    fn pictures_turn_upright() {
        // red bar on the left
        let c = card(320, 240, 0);
        let cw = c.to_image(1, false); // clockwise: left becomes top
        assert_eq!(cw.resolution(), [240, 320]);
        assert!(close(cw[(120, 5)], [200, 40, 40], 4));
        let ccw = c.to_image(3, false); // left becomes bottom
        assert!(close(ccw[(120, 314)], [200, 40, 40], 4));
        let mirrored = c.to_image(0, true);
        assert!(close(mirrored[(314, 200)], [200, 40, 40], 4));
        // WhatsApp writes "turn 90 clockwise" as 3
        assert_eq!([0, 1, 2, 3].map(upright_turns), [0, 3, 2, 1]);
    }

    #[test]
    fn sizes_fit_and_bitrate_follows_the_network() {
        assert_eq!(fit(1920, 1080, 640, 480), (640, 360));
        assert_eq!(fit(1080, 1920, 640, 480), (270, 480));
        assert_eq!(fit(320, 240, 640, 480), (320, 240));
        assert!(next_bitrate(700_000, 0) > 700_000);
        assert_eq!(next_bitrate(700_000, 12), 700_000);
        assert!(next_bitrate(700_000, 60) < 700_000);
        assert_eq!((0..200).fold(700_000, |b, _| next_bitrate(b, 255)), BITRATE_MIN);
        assert_eq!((0..200).fold(700_000, |b, _| next_bitrate(b, 0)), BITRATE_MAX);
    }

    #[cfg(windows)]
    #[test]
    fn a_call_worth_of_video_encodes_and_decodes() {
        let mut enc = Encoder::new(640, 360, FPS, 700_000).unwrap();
        let mut dec = Decoder::new().unwrap();
        let (mut sent, mut shown, mut keys, mut bytes) = (0, 0, Vec::new(), 0);
        let mut last = None;
        for t in 0..45 {
            // someone's decoder lost sync at 20 and asked for a whole picture
            for (au, key) in enc.encode(&card(640, 360, t), t == 0 || t == 20).unwrap() {
                let kinds: Vec<u8> = nal_units(&au).iter().map(|u| u.0).collect();
                assert!(au.starts_with(&[0, 0, 0, 1]) || au.starts_with(&[0, 0, 1]), "start code");
                if key {
                    assert!(kinds.contains(&7) && kinds.contains(&8), "a whole picture carries SPS and PPS: {kinds:?}");
                    let sps = nal_units(&au).iter().find(|u| u.0 == 7).unwrap().1.to_vec();
                    assert_eq!(sps[1], 66, "baseline profile, like WhatsApp");
                    keys.push(sent);
                }
                sent += 1;
                bytes += au.len();
                for p in dec.decode(&au).unwrap() {
                    assert_eq!((p.w, p.h), (640, 360), "the shown size, not the padded one");
                    shown += 1;
                    last = Some(p);
                }
            }
        }
        assert!(sent >= 43, "one unit per picture, no backlog: {sent}");
        assert!(shown >= sent - 2, "decoded {shown} of {sent}");
        assert_eq!(keys[0], 0);
        assert!(keys.contains(&20), "the asked-for whole picture: {keys:?}");
        assert!(bytes < 45 * 700_000 / 8 / FPS as usize * 2, "near the bitrate: {bytes}");
        let img = last.unwrap().to_image(0, false);
        assert!(close(img[(20, 300)], [200, 40, 40], 14), "{:?}", img[(20, 300)]);
        assert!(close(img[(600, 300)], [220, 200, 40], 14), "{:?}", img[(600, 300)]);
    }

    #[cfg(windows)]
    #[test]
    fn the_decoder_follows_a_size_change() {
        let mut dec = Decoder::new().unwrap();
        let mut sizes = Vec::new();
        for (w, h) in [(320, 240), (640, 480), (360, 640)] {
            let mut enc = Encoder::new(w, h, FPS, 500_000).unwrap();
            for t in 0..12 {
                for (au, _) in enc.encode(&card(w, h, t), t == 0).unwrap() {
                    sizes.extend(dec.decode(&au).unwrap().iter().map(|p| (p.w, p.h)));
                }
            }
        }
        sizes.dedup();
        assert_eq!(sizes, [(320, 240), (640, 480), (360, 640)]);
    }

    #[cfg(windows)]
    #[test]
    fn camera_modes_prefer_the_size_we_send() {
        use super::win::mode_score as s;
        let want = (1280, 720);
        assert!(s(1280, 720, 30.0, want) > s(1920, 1080, 30.0, want));
        assert!(s(1280, 720, 30.0, want) > s(640, 480, 30.0, want));
        assert!(s(640, 480, 30.0, want) > s(1280, 720, 5.0, want), "smooth beats sharp");
        // listing cameras must not fail (and doesn't turn one on)
        let _ = cameras();
    }
}
