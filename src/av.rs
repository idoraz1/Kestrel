//! Sound and video.
//!
//! * Voice notes are Ogg/Opus, the same as WhatsApp's own (encoded and decoded with libopus).
//! * The microphone is read with WASAPI, asking Windows for 48 kHz mono so no resampling is ours.
//! * Playback goes through the media engine built into Windows (`MediaPlayer`): it decodes
//!   H.264/AAC/MP3/WAV with the PC's own codecs, keeps sound and picture in sync, and changes
//!   speed without changing pitch. For video it hands us each frame (frame-server mode), which
//!   we copy into an egui texture.

use std::borrow::Cow;
use std::path::Path;

use anyhow::{Result, anyhow};

/// Sample rate of recorded and decoded voice notes.
pub const RATE: u32 = 48_000;
/// Recorder errors the UI translates.
pub const MIC_BLOCKED: &str = "Kestrel isn't allowed to use the microphone. Turn on Settings → Privacy & security → Microphone → Let desktop apps access your microphone.";
pub const NO_MIC: &str = "No microphone found.";
/// 20 ms Opus frames.
const FRAME: usize = 960;

/// Encode 48 kHz mono PCM as an Ogg/Opus voice note (RFC 7845).
pub fn encode_voice(pcm: &[i16]) -> Result<Vec<u8>> {
    use ogg::writing::PacketWriteEndInfo as End;
    let mut enc = opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip)?;
    enc.set_bitrate(opus::Bitrate::Bits(32_000))?;
    let pre = enc.get_lookahead()?.max(0) as u16;
    let mut out = Vec::new();
    {
        let mut w = ogg::writing::PacketWriter::new(&mut out);
        let serial = 0x4b45_5354;
        let mut head = b"OpusHead".to_vec();
        head.extend_from_slice(&[1, 1]); // version, mono
        head.extend_from_slice(&pre.to_le_bytes());
        head.extend_from_slice(&RATE.to_le_bytes());
        head.extend_from_slice(&0i16.to_le_bytes()); // output gain
        head.push(0); // channel mapping family
        w.write_packet(Cow::Owned(head), serial, End::EndPage, 0)?;
        let vendor = b"Kestrel";
        let mut tags = b"OpusTags".to_vec();
        tags.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
        tags.extend_from_slice(vendor);
        tags.extend_from_slice(&0u32.to_le_bytes());
        w.write_packet(Cow::Owned(tags), serial, End::EndPage, 0)?;
        // Extra frames so the encoder's look-ahead (pre-skip) is flushed and every sample comes back.
        let total = pre as usize + pcm.len();
        let n = total.div_ceil(FRAME).max(1);
        let mut buf = vec![0u8; 4000];
        let mut chunk = vec![0i16; FRAME];
        for i in 0..n {
            let src = &pcm[(i * FRAME).min(pcm.len())..((i + 1) * FRAME).min(pcm.len())];
            chunk.fill(0);
            chunk[..src.len()].copy_from_slice(src);
            let len = enc.encode(&chunk, &mut buf)?;
            // granule = samples decoded so far (pre-skip included), the last one capped at the real end
            let gp = ((i + 1) * FRAME).min(total) as u64;
            let end = if i + 1 == n {
                End::EndStream
            } else if (i + 1) % 50 == 0 {
                End::EndPage
            } else {
                End::NormalPacket
            };
            w.write_packet(Cow::Owned(buf[..len].to_vec()), serial, end, gp)?;
        }
    }
    Ok(out)
}

/// Decode an Ogg/Opus voice note to 48 kHz mono PCM.
pub fn decode_voice(bytes: &[u8]) -> Result<Vec<i16>> {
    let mut r = ogg::reading::PacketReader::new(std::io::Cursor::new(bytes));
    let mut dec: Option<(opus::Decoder, usize)> = None;
    let mut pre = 0usize;
    let mut last_gp = 0u64;
    let mut out = Vec::new();
    let mut buf = vec![0i16; 5760 * 2];
    let mut idx = 0;
    while let Some(p) = r.read_packet().map_err(|e| anyhow!("not a voice note: {e}"))? {
        if idx == 0 {
            if !p.data.starts_with(b"OpusHead") || p.data.len() < 19 {
                return Err(anyhow!("not an Opus voice note"));
            }
            let ch = p.data[9].clamp(1, 2) as usize;
            pre = u16::from_le_bytes([p.data[10], p.data[11]]) as usize;
            let chans = if ch == 2 { opus::Channels::Stereo } else { opus::Channels::Mono };
            dec = Some((opus::Decoder::new(RATE, chans)?, ch));
        } else if idx >= 2 {
            let (d, ch) = dec.as_mut().ok_or_else(|| anyhow!("no header"))?;
            // A damaged packet becomes a short silence instead of failing the whole note.
            let n = d.decode(&p.data, &mut buf, false).unwrap_or(0);
            for f in 0..n {
                out.push(if *ch == 2 { ((buf[f * 2] as i32 + buf[f * 2 + 1] as i32) / 2) as i16 } else { buf[f] });
            }
            if p.absgp_page() > 0 && p.absgp_page() != u64::MAX {
                last_gp = p.absgp_page();
            }
        }
        idx += 1;
    }
    out.drain(..pre.min(out.len()));
    // The last page's granule position says exactly where the sound ends.
    let exact = last_gp.saturating_sub(pre as u64) as usize;
    if exact > 0 && exact < out.len() {
        out.truncate(exact);
    }
    Ok(out)
}

/// WhatsApp's waveform: 64 bars from 0 to 100.
pub fn waveform(pcm: &[i16]) -> Vec<u8> {
    const BARS: usize = 64;
    if pcm.is_empty() {
        return vec![0; BARS];
    }
    let per = pcm.len().div_ceil(BARS).max(1);
    let rms: Vec<f32> = (0..BARS)
        .map(|b| {
            let s = &pcm[(b * per).min(pcm.len())..((b + 1) * per).min(pcm.len())];
            if s.is_empty() {
                0.0
            } else {
                (s.iter().map(|&x| (x as f32).powi(2)).sum::<f32>() / s.len() as f32).sqrt()
            }
        })
        .collect();
    let max = rms.iter().cloned().fold(1.0f32, f32::max);
    rms.iter().map(|v| ((v / max).sqrt() * 100.0).round().min(100.0) as u8).collect()
}

/// 16-bit mono WAV file bytes.
pub fn wav(pcm: &[i16], rate: u32) -> Vec<u8> {
    let data = (pcm.len() * 2) as u32;
    let mut v = Vec::with_capacity(44 + data as usize);
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + data).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes()); // PCM
    v.extend_from_slice(&1u16.to_le_bytes()); // mono
    v.extend_from_slice(&rate.to_le_bytes());
    v.extend_from_slice(&(rate * 2).to_le_bytes());
    v.extend_from_slice(&2u16.to_le_bytes());
    v.extend_from_slice(&16u16.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&data.to_le_bytes());
    for s in pcm {
        v.extend_from_slice(&s.to_le_bytes());
    }
    v
}

/// A downloaded voice note made playable: decoded once to a WAV next to Kestrel's cache.
/// Returns the WAV path, its length in seconds and its waveform.
pub fn voice_to_wav(ogg: &Path, cache_dir: &Path) -> Result<(std::path::PathBuf, f32, Vec<u8>)> {
    let pcm = decode_voice(&std::fs::read(ogg)?)?;
    std::fs::create_dir_all(cache_dir)?;
    let stem = ogg.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "voice".into());
    let out = cache_dir.join(format!("{stem}.wav"));
    if !out.exists() {
        std::fs::write(&out, wav(&pcm, RATE))?;
    }
    Ok((out, pcm.len() as f32 / RATE as f32, waveform(&pcm)))
}

pub fn is_ogg(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ogg") || e.eq_ignore_ascii_case("opus") || e.eq_ignore_ascii_case("oga"))
}

/// Size, length and a preview picture of a video, for sending it like WhatsApp does.
#[derive(Default, Clone)]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    pub seconds: u32,
    /// Small JPEG preview.
    pub thumb: Vec<u8>,
}

#[cfg(windows)]
pub use win::{Player, Recorder, video_info};

#[cfg(windows)]
mod win {
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use anyhow::{Result, anyhow};
    use windows::Foundation::{TimeSpan, TypedEventHandler};
    use windows::Graphics::DirectX::Direct3D11::IDirect3DSurface;
    use windows::Media::Core::MediaSource;
    use windows::Media::Playback::{MediaPlaybackState, MediaPlayer, MediaPlayerFailedEventArgs};
    use windows::Storage::StorageFile;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::Win32::Graphics::Dxgi::IDXGISurface;
    use windows::core::{HSTRING, IInspectable, Interface, Ref};

    use super::VideoInfo;

    fn init() {
        unsafe {
            let _ = windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED);
        }
    }

    fn storage_file(path: &Path) -> Result<StorageFile> {
        let abs = std::path::absolute(path)?;
        Ok(StorageFile::GetFileFromPathAsync(&HSTRING::from(abs.as_os_str()))?.join()?)
    }

    /// A file playing through Windows' media engine.
    pub struct Player {
        mp: MediaPlayer,
        frame: Arc<Mutex<Option<egui::ColorImage>>>,
        ended: Arc<AtomicBool>,
        /// Clockwise rotation the video asks for (phones film sideways and say so).
        pub rotation: u32,
    }

    impl Player {
        /// Open a file and wait until it can play. Blocks: call it off the UI thread.
        /// `video`: deliver frames at most `max_w` pixels wide.
        pub fn open(path: &Path, video: bool, max_w: u32, ctx: crate::wake::Wake) -> Result<Player> {
            init();
            let mp = MediaPlayer::new()?;
            // Not a system "now playing" app (no media keys or volume-flyout entry).
            let _ = mp.CommandManager().and_then(|c| c.SetIsEnabled(false));
            mp.SetAutoPlay(false)?;
            let (tx, rx) = std::sync::mpsc::channel::<std::result::Result<(), String>>();
            let ok = tx.clone();
            mp.MediaOpened(&TypedEventHandler::<MediaPlayer, IInspectable>::new(move |_, _| {
                let _ = ok.send(Ok(()));
                Ok(())
            }))?;
            mp.MediaFailed(&TypedEventHandler::<MediaPlayer, MediaPlayerFailedEventArgs>::new(move |_, args: Ref<MediaPlayerFailedEventArgs>| {
                let msg = args.as_ref().and_then(|a| a.ErrorMessage().ok()).map(|m| m.to_string()).unwrap_or_default();
                let _ = tx.send(Err(msg));
                Ok(())
            }))?;
            let ended = Arc::new(AtomicBool::new(false));
            {
                let (ended, ctx) = (ended.clone(), ctx.clone());
                mp.MediaEnded(&TypedEventHandler::<MediaPlayer, IInspectable>::new(move |_, _| {
                    ended.store(true, Ordering::Relaxed);
                    ctx.request_repaint();
                    Ok(())
                }))?;
            }
            let frame = Arc::new(Mutex::new(None));
            if video {
                mp.SetIsVideoFrameServerEnabled(true)?;
                let slot = frame.clone();
                let gpu: Mutex<Option<Gpu>> = Mutex::new(None);
                let ctx = ctx.clone();
                mp.VideoFrameAvailable(&TypedEventHandler::<MediaPlayer, IInspectable>::new(move |sender: Ref<MediaPlayer>, _| {
                    if let Some(mp) = sender.as_ref() {
                        match grab(mp, &gpu, max_w) {
                            Ok(img) => {
                                *slot.lock().unwrap() = Some(img);
                                ctx.request_repaint();
                            }
                            Err(e) => log::debug!("video frame: {e}"),
                        }
                    }
                    Ok(())
                }))?;
            }
            let file = storage_file(path)?;
            let rotation = if video {
                file.Properties()
                    .and_then(|p| p.GetVideoPropertiesAsync())
                    .and_then(|op| op.join())
                    .and_then(|v| v.Orientation())
                    .map(|o| o.0.rem_euclid(360) as u32)
                    .unwrap_or(0)
            } else {
                0
            };
            mp.SetSource(&MediaSource::CreateFromStorageFile(&file)?)?;
            match rx.recv_timeout(Duration::from_secs(20)) {
                Ok(Ok(())) => {}
                Ok(Err(e)) if !e.trim().is_empty() => return Err(anyhow!("{}", e.trim())),
                Ok(Err(_)) => return Err(anyhow!("Windows can't play this file")),
                Err(_) => return Err(anyhow!("Timed out opening the file")),
            }
            Ok(Player { mp, frame, ended, rotation })
        }

        fn session(&self) -> Option<windows::Media::Playback::MediaPlaybackSession> {
            self.mp.PlaybackSession().ok()
        }

        pub fn play(&self) {
            if self.ended.swap(false, Ordering::Relaxed) {
                self.seek(0.0);
            }
            let _ = self.mp.Play();
        }

        pub fn pause(&self) {
            let _ = self.mp.Pause();
        }

        pub fn playing(&self) -> bool {
            self.session()
                .and_then(|s| s.PlaybackState().ok())
                .is_some_and(|s| s == MediaPlaybackState::Playing || s == MediaPlaybackState::Buffering || s == MediaPlaybackState::Opening)
        }

        /// Seconds from the start.
        pub fn position(&self) -> f64 {
            if self.ended() {
                return self.duration();
            }
            self.session().and_then(|s| s.Position().ok()).map_or(0.0, |t| t.Duration as f64 / 1e7)
        }

        pub fn duration(&self) -> f64 {
            self.session().and_then(|s| s.NaturalDuration().ok()).map_or(0.0, |t| t.Duration as f64 / 1e7)
        }

        pub fn seek(&self, secs: f64) {
            if let Some(s) = self.session() {
                let _ = s.SetPosition(TimeSpan { Duration: (secs.max(0.0) * 1e7) as i64 });
            }
            self.ended.store(false, Ordering::Relaxed);
        }

        /// 1.0 = normal; 1.5 and 2.0 keep the voice's pitch.
        pub fn set_rate(&self, rate: f64) {
            if let Some(s) = self.session() {
                let _ = s.SetPlaybackRate(rate);
            }
        }

        pub fn set_muted(&self, on: bool) {
            let _ = self.mp.SetIsMuted(on);
        }

        pub fn muted(&self) -> bool {
            self.mp.IsMuted().unwrap_or(false)
        }

        pub fn set_volume(&self, v: f64) {
            let _ = self.mp.SetVolume(v.clamp(0.0, 1.0));
        }

        pub fn volume(&self) -> f64 {
            self.mp.Volume().unwrap_or(1.0)
        }

        pub fn set_looping(&self, on: bool) {
            let _ = self.mp.SetIsLoopingEnabled(on);
        }

        /// Played to the end (and stopped there).
        pub fn ended(&self) -> bool {
            self.ended.load(Ordering::Relaxed)
        }

        /// The newest video frame, if one arrived since the last call.
        pub fn take_frame(&self) -> Option<egui::ColorImage> {
            self.frame.lock().ok()?.take()
        }
    }

    impl Drop for Player {
        fn drop(&mut self) {
            let _ = self.mp.Pause();
            let _ = self.mp.Close();
        }
    }

    /// The GPU texture Windows draws each video frame into, plus a CPU copy to read it back.
    struct Gpu {
        _dev: ID3D11Device,
        ctx: ID3D11DeviceContext,
        tex: ID3D11Texture2D,
        staging: ID3D11Texture2D,
        surface: IDirect3DSurface,
        w: u32,
        h: u32,
    }
    // Only ever used from the player's frame callback, behind a mutex.
    unsafe impl Send for Gpu {}

    fn make_gpu(w: u32, h: u32) -> Result<Gpu> {
        unsafe {
            let (mut dev, mut ctx) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )?;
            let dev = dev.ok_or_else(|| anyhow!("no Direct3D device"))?;
            let ctx = ctx.ok_or_else(|| anyhow!("no Direct3D context"))?;
            if let Ok(mt) = dev.cast::<ID3D11Multithread>() {
                let _ = mt.SetMultithreadProtected(true);
            }
            let mut desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut tex = None;
            dev.CreateTexture2D(&desc, None, Some(&mut tex))?;
            let tex = tex.ok_or_else(|| anyhow!("no texture"))?;
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut staging = None;
            dev.CreateTexture2D(&desc, None, Some(&mut staging))?;
            let staging = staging.ok_or_else(|| anyhow!("no staging texture"))?;
            let dxgi: IDXGISurface = tex.cast()?;
            let surface: IDirect3DSurface = windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11SurfaceFromDXGISurface(&dxgi)?.cast()?;
            Ok(Gpu { _dev: dev, ctx, tex, staging, surface, w, h })
        }
    }

    fn grab(mp: &MediaPlayer, gpu: &Mutex<Option<Gpu>>, max_w: u32) -> Result<egui::ColorImage> {
        let s = mp.PlaybackSession()?;
        let (vw, vh) = (s.NaturalVideoWidth()?, s.NaturalVideoHeight()?);
        if vw == 0 || vh == 0 {
            return Err(anyhow!("no video size yet"));
        }
        // Windows scales into our (smaller) texture on the GPU for free.
        let scale = (max_w as f32 / vw as f32).min(1.0);
        let w = ((vw as f32 * scale) as u32).max(2) & !1;
        let h = ((vh as f32 * scale) as u32).max(2) & !1;
        let mut guard = gpu.lock().map_err(|_| anyhow!("poisoned"))?;
        if guard.as_ref().is_none_or(|g| g.w != w || g.h != h) {
            *guard = Some(make_gpu(w, h)?);
        }
        let g = guard.as_ref().ok_or_else(|| anyhow!("no gpu"))?;
        mp.CopyFrameToVideoSurface(&g.surface)?;
        unsafe {
            g.ctx.CopyResource(&g.staging, &g.tex);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            g.ctx.Map(&g.staging, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let row = w as usize * 4;
            let mut px = vec![0u8; row * h as usize];
            for y in 0..h as usize {
                let src = std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), row);
                for (d, s) in px[y * row..(y + 1) * row].chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                    d[0] = s[2];
                    d[1] = s[1];
                    d[2] = s[0];
                    d[3] = 255;
                }
            }
            g.ctx.Unmap(&g.staging, 0);
            Ok(egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px))
        }
    }

    /// Size, length and preview of a video file (Windows' own file properties and thumbnail).
    pub fn video_info(path: &Path) -> Result<VideoInfo> {
        use windows::Storage::FileProperties::{ThumbnailMode, ThumbnailOptions};
        use windows::Storage::Streams::DataReader;
        init();
        let file = storage_file(path)?;
        let props = file.Properties()?.GetVideoPropertiesAsync()?.join()?;
        let (mut w, mut h) = (props.Width()?, props.Height()?);
        let rot = props.Orientation().map(|o| o.0.rem_euclid(360)).unwrap_or(0);
        if rot == 90 || rot == 270 {
            std::mem::swap(&mut w, &mut h);
        }
        let seconds = (props.Duration()?.Duration / 10_000_000).max(0) as u32;
        let mut thumb = Vec::new();
        if let Ok(t) = file.GetThumbnailAsync(ThumbnailMode::SingleItem, 320, ThumbnailOptions::ResizeThumbnail).and_then(|op| op.join()) {
            let size = t.Size().unwrap_or(0) as u32;
            if size > 0 {
                let reader = DataReader::CreateDataReader(&t.GetInputStreamAt(0)?)?;
                reader.LoadAsync(size)?.join()?;
                let mut buf = vec![0u8; size as usize];
                reader.ReadBytes(&mut buf)?;
                if let Ok(img) = image::load_from_memory(&buf) {
                    let img = img.thumbnail(320, 320);
                    if w == 0 || h == 0 {
                        (w, h) = (img.width(), img.height());
                    }
                    let _ = img.to_rgb8().write_to(&mut std::io::Cursor::new(&mut thumb), image::ImageFormat::Jpeg);
                }
            }
        }
        Ok(VideoInfo { width: w, height: h, seconds, thumb })
    }

    /// Records the default microphone as 48 kHz mono on its own thread.
    pub struct Recorder {
        stop: Arc<AtomicBool>,
        paused: Arc<AtomicBool>,
        samples: Arc<Mutex<Vec<i16>>>,
        /// Loudness of each 100 ms, 0..1, for the live waveform.
        levels: Arc<Mutex<Vec<f32>>>,
        error: Arc<Mutex<Option<String>>>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Recorder {
        pub fn start(ctx: crate::wake::Wake) -> Recorder {
            let stop = Arc::new(AtomicBool::new(false));
            let paused = Arc::new(AtomicBool::new(false));
            let samples = Arc::new(Mutex::new(Vec::with_capacity(48_000 * 30)));
            let levels = Arc::new(Mutex::new(Vec::new()));
            let error = Arc::new(Mutex::new(None));
            let (s, p, sm, lv, er) = (stop.clone(), paused.clone(), samples.clone(), levels.clone(), error.clone());
            let thread = std::thread::Builder::new()
                .name("kestrel-mic".into())
                .spawn(move || {
                    if let Err(e) = capture(&s, &p, &sm, &lv, &ctx) {
                        let code = e.downcast_ref::<windows::core::Error>().map(|w| w.code().0 as u32).unwrap_or(0);
                        let msg = match code {
                            0x8007_0005 => super::MIC_BLOCKED.to_string(),
                            0x8007_0490 | 0x8889_0004 => super::NO_MIC.to_string(),
                            _ => format!("Couldn't use the microphone: {e}"),
                        };
                        *er.lock().unwrap() = Some(msg);
                        ctx.request_repaint();
                    }
                })
                .ok();
            Recorder { stop, paused, samples, levels, error, thread }
        }

        /// A recorder that never opens the microphone (offscreen UI checks).
        pub fn demo() -> Recorder {
            let levels: Vec<f32> = (0..140).map(|i| ((i as f32 * 0.37).sin().abs() * 0.75 + 0.08) * if i % 23 < 4 { 0.2 } else { 1.0 }).collect();
            Recorder {
                stop: Arc::new(AtomicBool::new(true)),
                paused: Arc::new(AtomicBool::new(false)),
                samples: Arc::new(Mutex::new(vec![0; super::RATE as usize * 14])),
                levels: Arc::new(Mutex::new(levels)),
                error: Arc::new(Mutex::new(None)),
                thread: None,
            }
        }

        pub fn set_paused(&self, on: bool) {
            self.paused.store(on, Ordering::Relaxed);
        }

        pub fn paused(&self) -> bool {
            self.paused.load(Ordering::Relaxed)
        }

        pub fn seconds(&self) -> f32 {
            self.samples.lock().map_or(0, |s| s.len()) as f32 / super::RATE as f32
        }

        pub fn levels(&self) -> Vec<f32> {
            self.levels.lock().map(|l| l.clone()).unwrap_or_default()
        }

        pub fn error(&self) -> Option<String> {
            self.error.lock().ok()?.clone()
        }

        /// Stop and hand back everything recorded.
        pub fn finish(mut self) -> Vec<i16> {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
            std::mem::take(&mut *self.samples.lock().unwrap())
        }
    }

    impl Drop for Recorder {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    fn capture(stop: &AtomicBool, paused: &AtomicBool, samples: &Mutex<Vec<i16>>, levels: &Mutex<Vec<f32>>, ctx: &crate::wake::Wake) -> Result<()> {
        use windows::Win32::Media::Audio::*;
        use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let dev = en.GetDefaultAudioEndpoint(eCapture, eConsole)?;
            let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
            let fmt = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: 1,
                nSamplesPerSec: super::RATE,
                nAvgBytesPerSec: super::RATE * 2,
                nBlockAlign: 2,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            // Windows converts whatever the microphone gives into 48 kHz mono 16-bit for us.
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                2_000_000,
                0,
                &fmt,
                None,
            )?;
            let cap: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            let mut block: Vec<i16> = Vec::with_capacity(4800);
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(10));
                loop {
                    let n = cap.GetNextPacketSize()?;
                    if n == 0 {
                        break;
                    }
                    let (mut data, mut frames, mut flags) = (std::ptr::null_mut::<u8>(), 0u32, 0u32);
                    cap.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                    if !paused.load(Ordering::Relaxed) {
                        let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                        let chunk: Vec<i16> = if silent || data.is_null() {
                            vec![0; frames as usize]
                        } else {
                            std::slice::from_raw_parts(data as *const i16, frames as usize).to_vec()
                        };
                        block.extend_from_slice(&chunk);
                        samples.lock().unwrap().extend_from_slice(&chunk);
                        while block.len() >= 4800 {
                            let peak = block[..4800].iter().map(|s| (*s as i32).unsigned_abs()).max().unwrap_or(0) as f32 / 32768.0;
                            levels.lock().unwrap().push(peak.sqrt().min(1.0));
                            block.drain(..4800);
                            ctx.request_repaint();
                        }
                    }
                    cap.ReleaseBuffer(frames)?;
                }
            }
            let _ = client.Stop();
        }
        Ok(())
    }
}

#[cfg(not(windows))]
pub use other::{Player, Recorder, video_info};

#[cfg(not(windows))]
mod other {
    use std::path::Path;

    use anyhow::{Result, anyhow};

    pub struct Player {
        pub rotation: u32,
    }
    impl Player {
        pub fn open(_: &Path, _: bool, _: u32, _: crate::wake::Wake) -> Result<Player> {
            Err(anyhow!("playback needs Windows"))
        }
        pub fn play(&self) {}
        pub fn pause(&self) {}
        pub fn playing(&self) -> bool {
            false
        }
        pub fn position(&self) -> f64 {
            0.0
        }
        pub fn duration(&self) -> f64 {
            0.0
        }
        pub fn seek(&self, _: f64) {}
        pub fn set_rate(&self, _: f64) {}
        pub fn set_muted(&self, _: bool) {}
        pub fn muted(&self) -> bool {
            false
        }
        pub fn set_volume(&self, _: f64) {}
        pub fn volume(&self) -> f64 {
            1.0
        }
        pub fn set_looping(&self, _: bool) {}
        pub fn ended(&self) -> bool {
            false
        }
        pub fn take_frame(&self) -> Option<egui::ColorImage> {
            None
        }
    }

    pub struct Recorder;
    impl Recorder {
        pub fn start(_: crate::wake::Wake) -> Recorder {
            Recorder
        }
        pub fn demo() -> Recorder {
            Recorder
        }
        pub fn set_paused(&self, _: bool) {}
        pub fn paused(&self) -> bool {
            false
        }
        pub fn seconds(&self) -> f32 {
            0.0
        }
        pub fn levels(&self) -> Vec<f32> {
            Vec::new()
        }
        pub fn error(&self) -> Option<String> {
            Some("Recording needs Windows".into())
        }
        pub fn finish(self) -> Vec<i16> {
            Vec::new()
        }
    }

    pub fn video_info(_: &Path) -> Result<super::VideoInfo> {
        Err(anyhow!("needs Windows"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Makes the demo voice message, and video previews, for offscreen UI checks:
    /// `KESTREL_DEMO_MEDIA=<dir> cargo test -- --ignored demo_files`.
    #[test]
    #[ignore]
    fn demo_files() {
        let Some(dir) = std::env::var_os("KESTREL_DEMO_MEDIA").map(std::path::PathBuf::from) else { return };
        let n = RATE as usize * 9;
        let pcm: Vec<i16> = (0..n)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let syllable = (t * 3.3 * std::f32::consts::PI).sin().abs() * if t % 2.4 < 1.9 { 1.0 } else { 0.03 };
                let f = 150.0 + 45.0 * (t * 1.7).sin();
                let ph = t * f * std::f32::consts::TAU;
                ((ph.sin() * 0.6 + (2.0 * ph).sin() * 0.25 + (3.0 * ph).sin() * 0.1) * syllable * 11_000.0) as i16
            })
            .collect();
        std::fs::write(dir.join("voice.ogg"), encode_voice(&pcm).unwrap()).unwrap();
        std::fs::write(dir.join("voice.wave"), waveform(&pcm)).unwrap();
        for name in ["clip.mp4", "loop.mp4"] {
            let p = dir.join(name);
            if p.exists() {
                let v = video_info(&p).unwrap();
                std::fs::write(dir.join(format!("{name}.thumb.jpg")), &v.thumb).unwrap();
                std::fs::write(dir.join(format!("{name}.info")), format!("{} {} {}", v.width, v.height, v.seconds)).unwrap();
            }
        }
    }

    #[test]
    fn voice_round_trip() {
        let n = RATE as usize * 2;
        let pcm: Vec<i16> = (0..n).map(|i| ((i as f32 / RATE as f32 * 440.0 * std::f32::consts::TAU).sin() * 12_000.0) as i16).collect();
        let ogg = encode_voice(&pcm).unwrap();
        assert!(ogg.starts_with(b"OggS"));
        let back = decode_voice(&ogg).unwrap();
        assert_eq!(back.len(), pcm.len());
        let (mut num, mut a2, mut b2) = (0f64, 0f64, 0f64);
        for i in 960..back.len() {
            num += pcm[i] as f64 * back[i] as f64;
            a2 += (pcm[i] as f64).powi(2);
            b2 += (back[i] as f64).powi(2);
        }
        assert!(num / (a2.sqrt() * b2.sqrt()) > 0.9);
        let wf = waveform(&back);
        assert_eq!(wf.len(), 64);
        assert!(wf.iter().all(|&v| v <= 100) && wf.iter().any(|&v| v > 80));
        assert!(wav(&back, RATE).starts_with(b"RIFF"));
    }
}
