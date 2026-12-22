//! Calls: WhatsApp's own call engine (whatsapp-rust `voip`) with this PC's microphone,
//! speakers, camera and screen. One-to-one and group calls, voice and video, and call links.
//!
//! Sound goes through WASAPI at 16 kHz mono, the format the engine wants, so Windows does the
//! resampling. Pictures are encoded and decoded in `video.rs`.
//!
//! The UI starts calls and answers rings; agents can't (calling is a human thing). The camera
//! opens only for a video call you start or answer, or when you press the camera button.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use whatsapp_rust::Jid;
use whatsapp_rust::voip::{CallEvent, CallHandle, CallLinkMedia, GroupCallUpdate, KeyframeUrgency, TimedVideoFrame, VideoFrame, VideoSource, VideoUpgradeToken, WaitingRoom};
use whatsapp_rust::wacore::types::call::{CallAction, IncomingCall};
use whatsapp_rust::wacore::types::group_call::ScreenShareState;
use whatsapp_rust::wacore::voip_control::CallPhase;

use crate::core::{AppEvent, Core};
use crate::video::{self, Incoming, Outgoing, ScreenTarget, Source};

/// The engine's audio: 16 kHz mono, 60 ms frames.
const RATE: u32 = 16_000;
const FRAME: usize = 960;
/// WhatsApp's limit for one group call, you included.
pub const MAX_PEOPLE: usize = 32;

/// A call someone is making to you, waiting for an answer.
#[derive(Clone)]
pub struct Ringing {
    pub call_id: String,
    /// The chat it belongs to: the group for a group's call, otherwise the caller.
    pub jid: String,
    pub caller: String,
    pub video: bool,
    pub group: bool,
    pub since: Instant,
    /// None only for the offscreen demo.
    offer: Option<IncomingCall>,
}

/// Someone in a group call.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Person {
    pub jid: String,
    pub connected: bool,
    pub muted: bool,
    pub hand: bool,
    pub sharing: bool,
}

/// The call you're in.
pub struct Active {
    /// The chat: a person, a group, or "" for a call link or a few people picked by hand.
    pub jid: String,
    /// More than one other person (a one-to-one call becomes one when somebody is added).
    group: AtomicBool,
    /// The call link this call came from.
    pub link: Option<String>,
    pub outgoing: bool,
    pub started: Instant,
    /// When audio started flowing both ways.
    pub connected: Mutex<Option<Instant>>,
    pub ended: AtomicBool,
    pub muted: AtomicBool,
    /// Somebody's video is (or may be) on: show the big call view.
    pub video: AtomicBool,
    pub hand: AtomicBool,
    pub error: Mutex<Option<String>>,
    /// Everyone's pictures.
    pub incoming: Incoming,
    /// The other side of a one-to-one call asks to turn on video.
    ask: Mutex<Option<VideoUpgradeToken>>,
    pub people: Mutex<Vec<Person>>,
    /// People waiting to be let into a call link you made, or that you're waiting yourself.
    pub waiting: Mutex<Vec<String>>,
    pub in_waiting_room: AtomicBool,
    /// Emoji floating over the call: who, what, when.
    pub reactions: Mutex<Vec<(String, String, Instant)>>,
    out: Mutex<Option<Outgoing>>,
    handle: Mutex<Option<Arc<CallHandle>>>,
    audio: Mutex<Option<Duplex>>,
    /// Set once: pictures for the engine, wherever they come from.
    sink: Mutex<Option<async_channel::Sender<VideoFrame>>>,
}

static RINGING: Mutex<Vec<Ringing>> = Mutex::new(Vec::new());
static ACTIVE: Mutex<Option<Arc<Active>>> = Mutex::new(None);
static UI: OnceLock<egui::Context> = OnceLock::new();

/// The window to repaint when a picture arrives.
pub fn set_ui(ctx: &egui::Context) {
    let _ = UI.set(ctx.clone());
}

/// The call's own window, while it's open.
static WINDOW: Mutex<Option<egui::ViewportId>> = Mutex::new(None);

pub fn set_window(id: Option<egui::ViewportId>) {
    if let Ok(mut w) = WINDOW.lock() {
        *w = id;
    }
}

/// Something in the call changed. With a call window open only that one redraws at once: at
/// video speed the main window would redraw every chat 30 times a second for its small strip,
/// which follows a few times a second by itself.
fn repaint() {
    if let Some(c) = UI.get() {
        let w = WINDOW.lock().ok().and_then(|w| *w);
        c.request_repaint_of(w.unwrap_or(egui::ViewportId::ROOT));
    }
}

pub fn ringing() -> Option<Ringing> {
    RINGING.lock().ok()?.last().cloned()
}

pub fn active() -> Option<Arc<Active>> {
    ACTIVE.lock().ok()?.clone()
}

fn locked<T: Clone>(m: &Mutex<T>) -> Option<T> {
    m.lock().ok().map(|v| v.clone())
}

fn set<T>(m: &Mutex<T>, v: T) {
    if let Ok(mut s) = m.lock() {
        *s = v;
    }
}

/// Call signalling from WhatsApp (wa.rs hands every `IncomingCall` here).
pub fn on_signal(core: &Core, c: &IncomingCall) {
    match &c.action {
        CallAction::Offer { call_id, call_creator, is_video, group_jid, .. } => {
            // Old offers replayed from the offline queue don't ring.
            if c.offline || c.call_ended {
                return;
            }
            // An invitation into the call you're already in is not a second call.
            if active().is_some_and(|a| !a.ended.load(Ordering::Relaxed) && a.call_id().as_deref() == Some(call_id)) {
                return;
            }
            let group = group_jid.is_some() || c.group.is_some();
            let from = if group { call_creator } else { &c.from };
            let caller = core.canon(&from.to_non_ad_string());
            let jid = group_jid.as_ref().map(|g| g.to_non_ad_string()).unwrap_or_else(|| caller.clone());
            // A muted group doesn't ring (it still shows up in Calls), like on the phone.
            if group_jid.is_some() && core.store.get_chat(&jid).ok().flatten().is_some_and(|c| c.is_muted()) {
                return;
            }
            if let Ok(mut r) = RINGING.lock() {
                r.retain(|x| x.call_id != *call_id);
                r.push(Ringing { call_id: call_id.clone(), jid: jid.clone(), caller, video: *is_video, group, since: Instant::now(), offer: Some(c.clone()) });
            }
            core.emit(AppEvent::Call { jid, state: "ringing".into() });
        }
        CallAction::Terminate { .. } | CallAction::Reject { .. } => {
            let id = c.action.call_id().to_string();
            if let Some(r) = take_ringing(&id) {
                core.emit(AppEvent::Call { jid: r.jid, state: "missed".into() });
            }
        }
        _ => {}
    }
}

/// The call was answered or declined on another device: stop ringing here.
pub fn on_elsewhere(core: &Core, call_id: &str) {
    if let Some(r) = take_ringing(call_id) {
        core.emit(AppEvent::Call { jid: r.jid, state: "elsewhere".into() });
    }
}

/// Decline the ringing call.
pub async fn decline(core: &Core, call_id: &str) -> Result<()> {
    let Some(r) = take_ringing(call_id) else { return Ok(()) };
    let client = core.wa.client()?;
    let offer = r.offer.as_ref().ok_or_else(|| anyhow!("not a real call"))?;
    client.voip().reject(offer).await.map_err(|e| anyhow!("{e}"))?;
    core.emit(AppEvent::Call { jid: r.jid, state: "declined".into() });
    Ok(())
}

fn take_ringing(call_id: &str) -> Option<Ringing> {
    let mut r = RINGING.lock().ok()?;
    let i = r.iter().position(|x| x.call_id == call_id)?;
    Some(r.remove(i))
}

// ------------------------------------------------------------------ starting

/// Our encoded pictures on their way to the engine.
struct Pictures {
    timed: async_channel::Receiver<TimedVideoFrame>,
}

impl VideoSource for Pictures {
    fn frames(&self) -> async_channel::Receiver<Vec<u8>> {
        // unused: the timed channel carries every picture
        async_channel::bounded(1).1
    }
    fn timed_frames(&self) -> Option<async_channel::Receiver<TimedVideoFrame>> {
        Some(self.timed.clone())
    }
    fn rtp_timestamp_stride(&self) -> u32 {
        90_000 / video::FPS
    }
}

/// Open the camera (or a screen) and hand its pictures to a new engine source.
fn pictures(source: Source) -> Result<(Outgoing, Pictures)> {
    // Two pictures of slack: late video is worse than dropped video.
    let (tx, rx) = async_channel::bounded::<TimedVideoFrame>(2);
    let t0 = Instant::now();
    let mut lost = false;
    let out = Outgoing::start(
        source,
        move |e| {
            if tx.is_closed() {
                return true; // the camera stays open for the preview until the call lets go
            }
            // After a dropped picture only a whole one makes sense again.
            if lost && !e.key {
                return true;
            }
            let at = whatsapp_rust::wacore::time::Instant::now();
            let ts = (e.at.duration_since(t0).as_micros() as u64 * 9 / 100) as u32;
            lost = tx.try_send(TimedVideoFrame::builder().data(e.data).timestamp(ts).captured_at(at).build()).is_err();
            true
        },
        repaint,
    )?;
    Ok((out, Pictures { timed: rx }))
}

/// Video for a call that starts with it: our pictures and where theirs go.
fn video_ends(core: &Arc<Core>, call: &Arc<Active>, camera: bool) -> (Pictures, async_channel::Sender<VideoFrame>) {
    let sink = call.sink(core);
    call.video.store(true, Ordering::Relaxed);
    if !camera || video::cameras().is_empty() {
        // no camera: they still see your photo, and you still see them
        return (Pictures { timed: async_channel::bounded(1).1 }, sink);
    }
    match pictures(Source::Camera(camera_id(core))) {
        Ok((out, src)) => {
            set(&call.out, Some(out));
            (src, sink)
        }
        Err(e) => {
            set(&call.error, Some(e.to_string()));
            (Pictures { timed: async_channel::bounded(1).1 }, sink)
        }
    }
}

fn camera_id(core: &Core) -> Option<String> {
    Some(core.cfg().call_camera).filter(|c| !c.is_empty())
}

/// Answer the ringing call. `camera`: for a video call, start with the camera on.
pub async fn accept(core: Arc<Core>, call_id: &str, camera: bool) -> Result<()> {
    let r = take_ringing(call_id).ok_or_else(|| anyhow!("the call has ended"))?;
    let offer = r.offer.clone().ok_or_else(|| anyhow!("not a real call"))?;
    hang_up_current().await;
    let client = core.wa.client()?;
    let (duplex, mic, speaker) = Duplex::start(&core)?;
    let call = Arc::new(Active::new(&r.jid, r.group, false, Some(duplex)));
    if let Some(g) = &offer.group {
        call.apply_people(&core, g);
    }
    set_active(&call);
    let voip = client.voip();
    let mut b = voip.accept(&offer).audio_opus(mic, speaker);
    if r.video {
        let (src, sink) = video_ends(&core, &call, camera);
        b = b.video(src, sink);
    }
    let started = b.start().await;
    begun(core, call, started, "answer").await
}

fn free_to_call() -> Result<()> {
    if active().is_some_and(|a| !a.ended.load(Ordering::Relaxed)) {
        anyhow::bail!("you're already in a call");
    }
    Ok(())
}

/// Call a person or a whole group.
pub async fn start(core: Arc<Core>, jid: &str, with_video: bool) -> Result<()> {
    free_to_call()?;
    let client = core.wa.client()?;
    let peer: Jid = crate::wa::parse_jid(jid)?;
    let group = jid.ends_with("@g.us");
    let (duplex, mic, speaker) = Duplex::start(&core)?;
    let call = Arc::new(Active::new(jid, group, true, Some(duplex)));
    set_active(&call);
    core.emit(AppEvent::Call { jid: jid.to_string(), state: "calling".into() });
    let voip = client.voip();
    let started = if group {
        let mut b = voip.group_call_by_id(&peer).audio_opus(mic, speaker);
        if with_video {
            let (src, sink) = video_ends(&core, &call, true);
            b = b.video(src, sink);
        }
        b.start().await
    } else {
        let mut b = voip.call(&peer).audio_opus(mic, speaker);
        if with_video {
            let (src, sink) = video_ends(&core, &call, true);
            b = b.video(src, sink);
        }
        b.start().await
    };
    begun(core, call, started, "call").await
}

/// Call several people at once. `group`: the group they were picked from, if any.
pub async fn start_with(core: Arc<Core>, people: &[String], group: Option<&str>, with_video: bool) -> Result<()> {
    if people.len() == 1 && group.is_none() {
        return start(core, &people[0], with_video).await;
    }
    free_to_call()?;
    if people.is_empty() || people.len() >= MAX_PEOPLE {
        anyhow::bail!("a group call takes 2 to {MAX_PEOPLE} people");
    }
    let client = core.wa.client()?;
    let targets: Vec<Jid> = people.iter().map(|p| crate::wa::parse_jid(p)).collect::<Result<_>>()?;
    let (duplex, mic, speaker) = Duplex::start(&core)?;
    let call = Arc::new(Active::new(group.unwrap_or(""), true, true, Some(duplex)));
    set(&call.people, people.iter().map(|p| Person { jid: p.clone(), ..Default::default() }).collect());
    set_active(&call);
    core.emit(AppEvent::Call { jid: group.unwrap_or(&people[0]).to_string(), state: "calling".into() });
    let voip = client.voip();
    let mut b = voip.group_call(&targets).audio_opus(mic, speaker);
    if let Some(g) = group {
        b = b.group(crate::wa::parse_jid(g)?);
    }
    if with_video {
        let (src, sink) = video_ends(&core, &call, true);
        b = b.video(src, sink);
    }
    let started = b.start().await;
    begun(core, call, started, "call").await
}

/// "https://call.whatsapp.com/video/…" → is it a call link, and is it video?
pub fn link_kind(url: &str) -> Option<bool> {
    let rest = url.trim().strip_prefix("https://").or_else(|| url.trim().strip_prefix("http://")).unwrap_or(url.trim());
    let path = rest.strip_prefix("call.whatsapp.com/")?;
    let (kind, token) = path.split_once('/')?;
    let token = token.split(['?', '#', '/']).next().unwrap_or("");
    if token.len() < 6 || !token.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    match kind {
        "video" => Some(true),
        "voice" | "audio" => Some(false),
        _ => None,
    }
}

fn link_media(with_video: bool) -> CallLinkMedia {
    if with_video { CallLinkMedia::Video } else { CallLinkMedia::Audio }
}

/// Make a link anyone can join the call with.
pub async fn create_link(core: &Core, with_video: bool) -> Result<String> {
    let client = core.wa.client()?;
    Ok(client.voip().create_call_link(link_media(with_video)).await.map_err(|e| anyhow!("{e}"))?.url())
}

/// Join a call by its link (waits in the waiting room when the host asks for that).
pub async fn join_link(core: Arc<Core>, url: &str) -> Result<()> {
    let with_video = link_kind(url).ok_or_else(|| anyhow!("that isn't a WhatsApp call link"))?;
    free_to_call()?;
    let client = core.wa.client()?;
    let (duplex, mic, speaker) = Duplex::start(&core)?;
    let mut a = Active::new("", true, true, Some(duplex));
    a.link = Some(url.trim().to_string());
    let call = Arc::new(a);
    call.in_waiting_room.store(true, Ordering::Relaxed);
    set_active(&call);
    let voip = client.voip();
    let mut b = voip.call_link(url.trim(), link_media(with_video)).audio_opus(mic, speaker);
    if with_video {
        let (src, sink) = video_ends(&core, &call, true);
        b = b.video(src, sink);
    }
    // Waiting to be let in can take minutes; hanging up ends the wait.
    let started = tokio::select! {
        r = b.start() => r,
        _ = call.wait_finished() => {
            clear_active(&call);
            return Ok(());
        }
    };
    call.in_waiting_room.store(false, Ordering::Relaxed);
    begun(core, call, started, "join").await
}

/// The engine answered: follow the call, or clean up and say what went wrong.
async fn begun<E: std::fmt::Display>(core: Arc<Core>, call: Arc<Active>, started: Result<CallHandle, E>, what: &str) -> Result<()> {
    match started {
        // you hung up while it was being placed
        Ok(h) if call.ended.load(Ordering::Relaxed) => {
            let _ = h.terminate().await;
            clear_active(&call);
            Ok(())
        }
        Ok(h) => {
            watch(core, call, h);
            Ok(())
        }
        Err(_) if call.ended.load(Ordering::Relaxed) => {
            clear_active(&call);
            Ok(())
        }
        Err(e) => {
            call.finish();
            clear_active(&call);
            Err(anyhow!("couldn't {what}: {e}"))
        }
    }
}

// ------------------------------------------------------------------ in the call

/// End the current call.
pub async fn hang_up_current() {
    let Some(call) = active() else { return };
    let handle = call.handle();
    // The camera and microphone go off first, whatever the network does.
    call.finish();
    if let Some(h) = handle {
        let _ = h.terminate().await;
    } else {
        clear_active(&call);
    }
}

pub async fn set_muted(on: bool) {
    let Some(call) = active() else { return };
    call.muted.store(on, Ordering::Relaxed);
    if let Some(d) = call.audio.lock().ok().and_then(|a| a.as_ref().map(|d| d.muted.clone())) {
        d.store(on, Ordering::Relaxed);
    }
    if let Some(h) = call.handle() {
        let _ = h.set_muted(on).await;
    }
}

/// Turn your camera on or off. In a voice call this asks the other side to switch to video.
pub async fn set_camera(core: Arc<Core>, on: bool) -> Result<()> {
    let call = active().ok_or_else(|| anyhow!("not in a call"))?;
    if on {
        if video::cameras().is_empty() {
            anyhow::bail!("{}", video::NO_CAM);
        }
        send_pictures(&core, &call, Source::Camera(camera_id(&core))).await
    } else {
        stop_pictures(&call).await
    }
}

/// Show a screen or a window instead of the camera.
pub async fn share_screen(core: Arc<Core>, what: ScreenTarget) -> Result<()> {
    let call = active().ok_or_else(|| anyhow!("not in a call"))?;
    send_pictures(&core, &call, Source::Screen(what)).await?;
    if let (true, Some(h)) = (call.is_group(), call.handle()) {
        // tells the others to show it large; a one-to-one call just sees the picture change
        let _ = h.start_screen_share(None).await;
    }
    Ok(())
}

/// Stop sharing. `camera`: go back to the camera instead of nothing.
pub async fn stop_sharing(core: Arc<Core>, camera: bool) -> Result<()> {
    let call = active().ok_or_else(|| anyhow!("not in a call"))?;
    if let (true, Some(h)) = (call.is_group(), call.handle()) {
        let _ = h.stop_screen_share().await;
    }
    if camera && !video::cameras().is_empty() {
        send_pictures(&core, &call, Source::Camera(camera_id(&core))).await
    } else {
        stop_pictures(&call).await
    }
}

/// Use another camera from now on.
pub fn switch_camera(id: &str) {
    if let Some(o) = active().as_ref().and_then(|c| c.out.lock().ok()).as_deref().and_then(|o| o.as_ref()) {
        if !o.sharing_screen() {
            o.switch(Source::Camera(Some(id.to_string()).filter(|s| !s.is_empty())));
        }
    }
}

async fn send_pictures(core: &Arc<Core>, call: &Arc<Active>, source: Source) -> Result<()> {
    // Already sending: swap the picture without a new handshake.
    if let Some(o) = call.out.lock().map_err(|_| anyhow!("call state"))?.as_ref() {
        o.switch(source);
        return Ok(());
    }
    let h = call.handle().ok_or_else(|| anyhow!("the call isn't connected yet"))?;
    let sink = call.sink(core);
    let (out, src) = pictures(source)?;
    set(&call.out, Some(out));
    let ask = call.ask.lock().ok().and_then(|mut a| a.take());
    let theirs = h.video_states().is_some_and(|(_, peer)| !peer.is_inactive_for_call_mode());
    let r = match ask {
        Some(token) => h.accept_video(token, src, sink).await,
        None if theirs || call.is_group() => h.resume_video(src, sink).await,
        None => h.start_video(src, sink).await,
    };
    if let Err(e) = r {
        set(&call.out, None);
        return Err(anyhow!("couldn't turn on video: {e}"));
    }
    call.video.store(true, Ordering::Relaxed);
    Ok(())
}

async fn stop_pictures(call: &Arc<Active>) -> Result<()> {
    // The camera light goes off now, not after the network agrees.
    set(&call.out, None);
    if let Some(h) = call.handle() {
        h.stop_video().await.map_err(|e| anyhow!("{e}"))?;
    }
    call.settle_mode();
    Ok(())
}

/// Not now: keep talking without video.
pub fn ignore_video_request() {
    if let Some(c) = active() {
        set(&c.ask, None);
    }
}

pub async fn raise_hand(up: bool) -> Result<()> {
    let call = active().ok_or_else(|| anyhow!("not in a call"))?;
    let h = call.handle().ok_or_else(|| anyhow!("the call isn't connected yet"))?;
    h.set_hand_raised(up).await.map_err(|e| anyhow!("{e}"))?;
    call.hand.store(up, Ordering::Relaxed);
    Ok(())
}

pub fn react(emoji: &str) -> Result<()> {
    let call = active().ok_or_else(|| anyhow!("not in a call"))?;
    let h = call.handle().ok_or_else(|| anyhow!("the call isn't connected yet"))?;
    h.send_reaction(emoji).map_err(|e| anyhow!("{e}"))?;
    call.react(String::new(), emoji);
    Ok(())
}

/// Ring one more person into the call (a one-to-one call becomes a group call).
pub async fn add_person(jid: &str) -> Result<()> {
    let call = active().ok_or_else(|| anyhow!("not in a call"))?;
    let h = call.handle().ok_or_else(|| anyhow!("the call isn't connected yet"))?;
    let who = crate::wa::parse_jid(jid)?;
    let known = locked(&call.people).unwrap_or_default().iter().any(|p| p.jid == jid);
    if known { h.ring_participant(&who).await } else { h.invite_participant(&who).await }.map_err(|e| anyhow!("{e}"))
}

/// Let someone in from the waiting room, or turn them away.
pub async fn answer_waiting(jid: &str, admit: bool) -> Result<()> {
    let call = active().ok_or_else(|| anyhow!("not in a call"))?;
    let h = call.handle().ok_or_else(|| anyhow!("the call isn't connected yet"))?;
    let who = crate::wa::parse_jid(jid)?;
    if admit { h.admit_waiting_user(&who).await } else { h.deny_waiting_user(&who).await }.map_err(|e| anyhow!("{e}"))?;
    if let Ok(mut w) = call.waiting.lock() {
        w.retain(|x| x != jid);
    }
    Ok(())
}

fn set_active(call: &Arc<Active>) {
    if let Ok(mut a) = ACTIVE.lock() {
        *a = Some(call.clone());
    }
}

fn clear_active(call: &Arc<Active>) {
    if let Ok(mut a) = ACTIVE.lock() {
        if a.as_ref().is_some_and(|x| Arc::ptr_eq(x, call)) {
            *a = None;
        }
    }
    repaint();
}

/// Follow the call until it ends: note when media connects, log it, clean up.
fn watch(core: Arc<Core>, call: Arc<Active>, handle: CallHandle) {
    let handle = Arc::new(handle);
    set(&call.handle, Some(handle.clone()));
    if let Some(mut events) = handle.take_events() {
        let (core, call) = (core.clone(), call.clone());
        core.clone().rt.spawn(async move {
            while let Ok(ev) = events.recv().await {
                call.on_event(&core, ev);
                repaint();
            }
        });
    }
    let (c2, h2, core2) = (call.clone(), handle.clone(), core.clone());
    core.rt.spawn(async move {
        loop {
            if c2.ended.load(Ordering::Relaxed) {
                break;
            }
            // A group call has no single "connected": it counts once somebody else is in.
            let talking = if c2.is_group() {
                locked(&c2.people).unwrap_or_default().iter().any(|p| p.connected)
            } else {
                h2.media_connected() || h2.phase() == Some(CallPhase::Active)
            };
            if talking {
                if let Ok(mut t) = c2.connected.lock() {
                    if t.is_none() {
                        *t = Some(Instant::now());
                        core2.emit(AppEvent::Call { jid: c2.jid.clone(), state: "connected".into() });
                        // A video call without a camera: say so, so they see your photo
                        // instead of waiting for a picture.
                        if c2.video.load(Ordering::Relaxed) && c2.out.lock().is_ok_and(|o| o.is_none()) {
                            let h = h2.clone();
                            core2.rt.spawn(async move {
                                let _ = h.stop_video().await;
                            });
                        }
                    }
                }
            }
            if matches!(h2.phase(), Some(CallPhase::Ended) | None) && c2.started.elapsed() > Duration::from_secs(2) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let video = c2.video.load(Ordering::Relaxed);
        c2.finish();
        let secs = locked(&c2.connected).flatten().map(|t| t.elapsed().as_secs()).unwrap_or(0);
        // A few people called by hand are logged under the first of them.
        let jid = if c2.jid.is_empty() { locked(&c2.people).unwrap_or_default().first().map(|p| p.jid.clone()).unwrap_or_default() } else { c2.jid.clone() };
        if !jid.is_empty() {
            let log = crate::store::Call {
                id: h2.call_id().to_string(),
                jid,
                name: String::new(),
                ts: chrono::Utc::now().timestamp() - secs as i64,
                missed: false,
                video,
                from_me: c2.outgoing,
                secs: secs as i64,
            };
            let _ = core2.store.add_call(&log);
        }
        core2.emit(AppEvent::Call { jid: c2.jid.clone(), state: "ended".into() });
        core2.emit(AppEvent::ChatsChanged);
        // keep the ended call on screen for a moment, then forget it
        tokio::time::sleep(Duration::from_secs(2)).await;
        clear_active(&c2);
    });
    let c3 = call.clone();
    core.rt.spawn(async move {
        handle.wait_ended().await;
        c3.finish();
    });
}

/// Decode everyone's pictures on one thread; ask for a whole picture whenever one breaks.
fn decode_loop(core: Arc<Core>, call: std::sync::Weak<Active>, rx: async_channel::Receiver<VideoFrame>) {
    let mut decoders: std::collections::HashMap<String, (Option<video::Decoder>, u8)> = Default::default();
    while let Ok(f) = rx.recv_blocking() {
        let Some(call) = call.upgrade() else { break };
        if call.ended.load(Ordering::Relaxed) {
            break;
        }
        let who = match &f.sender {
            Some(j) => core.canon(&j.to_non_ad_string()),
            None => call.jid.clone(),
        };
        let slot = decoders.entry(who.clone()).or_insert((None, 0));
        if slot.0.is_none() {
            // A decoder can only start on a whole picture.
            if !f.keyframe {
                call.want_key(KeyframeUrgency::Coalesced);
                continue;
            }
            match video::Decoder::new() {
                Ok(d) => slot.0 = Some(d),
                Err(e) => {
                    set(&call.error, Some(format!("Couldn't show video: {e}")));
                    break;
                }
            }
        }
        let Some(d) = slot.0.as_mut() else { continue };
        match d.decode(&f.data) {
            Ok(pics) => {
                if let Some(p) = pics.last() {
                    call.incoming.of(&who).set(p.to_image(video::upright_turns(f.orientation), false));
                    repaint();
                }
            }
            Err(e) => {
                log::debug!("video decode: {e}");
                slot.0 = None;
                call.want_key(KeyframeUrgency::Immediate);
            }
        }
    }
}

impl Active {
    fn new(jid: &str, group: bool, outgoing: bool, audio: Option<Duplex>) -> Active {
        Active {
            jid: jid.to_string(),
            group: AtomicBool::new(group),
            link: None,
            outgoing,
            started: Instant::now(),
            connected: Mutex::new(None),
            ended: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            video: AtomicBool::new(false),
            hand: AtomicBool::new(false),
            error: Mutex::new(None),
            incoming: Incoming::default(),
            ask: Mutex::new(None),
            people: Mutex::new(Vec::new()),
            waiting: Mutex::new(Vec::new()),
            in_waiting_room: AtomicBool::new(false),
            reactions: Mutex::new(Vec::new()),
            out: Mutex::new(None),
            handle: Mutex::new(None),
            audio: Mutex::new(audio),
            sink: Mutex::new(None),
        }
    }

    fn handle(&self) -> Option<Arc<CallHandle>> {
        locked(&self.handle).flatten()
    }

    pub fn is_group(&self) -> bool {
        self.group.load(Ordering::Relaxed)
    }

    pub fn call_id(&self) -> Option<String> {
        self.handle().map(|h| h.call_id().to_string())
    }

    fn want_key(&self, how: KeyframeUrgency) {
        if let Some(h) = self.handle() {
            h.request_peer_keyframe(how);
        }
    }

    /// Where the engine puts received pictures; starts the decoder the first time.
    fn sink(self: &Arc<Self>, core: &Arc<Core>) -> async_channel::Sender<VideoFrame> {
        let Ok(mut s) = self.sink.lock() else { return async_channel::bounded(1).0 };
        if let Some(tx) = s.as_ref() {
            return tx.clone();
        }
        let (tx, rx) = async_channel::bounded::<VideoFrame>(64);
        let (core, me) = (core.clone(), Arc::downgrade(self));
        let _ = std::thread::Builder::new().name("kestrel-video-in".into()).spawn(move || decode_loop(core, me, rx));
        *s = Some(tx.clone());
        tx
    }

    /// Video is over once nobody sends any.
    fn settle_mode(&self) {
        let mine = self.out.lock().is_ok_and(|o| o.is_some());
        let theirs = self.handle().and_then(|h| h.video_states()).is_some_and(|(_, p)| !p.is_inactive_for_call_mode());
        if !self.is_group() && !mine && !theirs {
            self.video.store(false, Ordering::Relaxed);
        }
    }

    fn on_event(self: &Arc<Self>, core: &Arc<Core>, ev: CallEvent) {
        use whatsapp_rust::voip::VideoState as V;
        let name = |j: &Jid| core.canon(&j.to_non_ad_string());
        match ev {
            CallEvent::VideoKeyframeNeeded => {
                if let Some(o) = self.out.lock().ok().as_deref().and_then(|o| o.as_ref()) {
                    o.need_key();
                }
            }
            CallEvent::RtcpReceived { reports_video: true, report_blocks, .. } => {
                let worst = report_blocks.iter().map(|b| b.fraction_lost).max().unwrap_or(0);
                if let Some(o) = self.out.lock().ok().as_deref().and_then(|o| o.as_ref()) {
                    o.on_loss(worst);
                }
            }
            CallEvent::PeerVideoStateChanged { source, state, upgrade_token, .. } => match state {
                s if s.is_upgrade_request() && upgrade_token.is_some() => set(&self.ask, upgrade_token),
                V::Enabled | V::UpgradeAccept | V::UpgradeRequest | V::UpgradeRequestV2 => self.video.store(true, Ordering::Relaxed),
                s if s.is_inactive_for_call_mode() => {
                    set(&self.ask, None);
                    self.incoming.gone(&if self.is_group() { name(&source) } else { self.jid.clone() });
                    if matches!(s, V::UpgradeReject | V::UpgradeRejectByTimeout) {
                        set(&self.out, None);
                        set(&self.error, Some("They didn't turn on video.".into()));
                    }
                    self.settle_mode();
                }
                _ => {}
            },
            CallEvent::GroupUpdated(u) => self.apply_people(core, &u),
            CallEvent::WaitingRoomUpdated(r) => self.apply_waiting(core, &r),
            CallEvent::HandRaised { participant, raised } => self.person(name(&participant), |p| p.hand = raised),
            CallEvent::ScreenShareChanged { participant, screen_share } => {
                self.person(name(&participant), |p| p.sharing = screen_share.state == ScreenShareState::Started)
            }
            CallEvent::PeerMuteChanged { participant, muted } => self.person(name(&participant), |p| p.muted = muted),
            CallEvent::Reaction { participant, emoji: Some(e), removed: false, .. } => self.react(name(&participant), &e),
            CallEvent::MediaSetupFailed(e) => set(&self.error, Some(format!("Couldn't connect the call: {e}"))),
            CallEvent::RelayAllocateFailed(_) | CallEvent::RelayAllocateTimedOut | CallEvent::RelayReconnectTimedOut => {
                set(&self.error, Some("The connection to WhatsApp's call server was lost.".into()))
            }
            _ => {}
        }
    }

    fn react(&self, who: String, emoji: &str) {
        if let Ok(mut r) = self.reactions.lock() {
            r.retain(|x| x.2.elapsed() < Duration::from_secs(5));
            r.push((who, emoji.to_string(), Instant::now()));
        }
    }

    fn person(&self, jid: String, change: impl FnOnce(&mut Person)) {
        if let Ok(mut v) = self.people.lock() {
            let i = v.iter().position(|p| p.jid == jid).unwrap_or_else(|| {
                v.push(Person { jid, connected: true, ..Default::default() });
                v.len() - 1
            });
            change(&mut v[i]);
        }
    }

    /// WhatsApp's own list of who is in the call replaces ours; what we know about them stays.
    fn apply_people(&self, core: &Core, u: &GroupCallUpdate) {
        self.group.store(true, Ordering::Relaxed);
        if u.media == "video" {
            self.video.store(true, Ordering::Relaxed);
        }
        let me: Vec<String> =
            core.wa.client().map(|c| [c.pn(), c.lid()].into_iter().flatten().map(|j| core.canon(&j.to_non_ad_string())).collect()).unwrap_or_default();
        let list: Vec<(String, bool)> = u
            .participants
            .iter()
            .map(|p| (core.canon(&p.pn.as_ref().unwrap_or(&p.jid).to_non_ad_string()), p.is_connected()))
            .filter(|(j, _)| !me.contains(j))
            .collect();
        if let Ok(mut v) = self.people.lock() {
            *v = merge_people(&v, &list);
        }
        for (j, on) in &list {
            if !on {
                self.incoming.gone(j);
            }
        }
    }

    fn apply_waiting(&self, core: &Core, r: &WaitingRoom) {
        if r.is_admin {
            let list = r.users.iter().map(|u| core.canon(&u.pn.as_ref().unwrap_or(&u.jid).to_non_ad_string())).collect();
            set(&self.waiting, list);
        }
    }

    /// The other side of this voice call wants video.
    pub fn asks_video(&self) -> bool {
        self.ask.lock().is_ok_and(|a| a.is_some())
    }

    /// Your camera or screen: the picture as you see it, and whether it is a shared screen.
    pub fn mine(&self) -> Option<(video::Live, bool)> {
        let real = self.out.lock().ok()?.as_ref().map(|o| (o.preview.clone(), o.sharing_screen()));
        real.or_else(|| self.incoming.all().into_iter().find(|(w, _)| w == "me").map(|(_, l)| (l, false)))
    }

    async fn wait_finished(&self) {
        while !self.ended.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }

    /// Stop the microphone, speakers, camera and screen.
    fn finish(&self) {
        self.ended.store(true, Ordering::Relaxed);
        set(&self.out, None);
        set(&self.sink, None);
        if let Some(d) = self.audio.lock().ok().and_then(|mut a| a.take()) {
            if let Some(e) = d.error() {
                set(&self.error, Some(e));
            }
            d.stop();
        }
        repaint();
    }

    /// "Calling…", "Ringing…", "Connecting…" or the call's length.
    pub fn status(&self) -> String {
        if self.ended.load(Ordering::Relaxed) {
            return "Call ended".into();
        }
        if let Some(t) = locked(&self.connected).flatten() {
            let s = t.elapsed().as_secs();
            return if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) };
        }
        if self.in_waiting_room.load(Ordering::Relaxed) {
            return "Waiting to be let in…".into();
        }
        match self.handle().and_then(|h| h.phase()) {
            Some(CallPhase::Ringing) => "Ringing…".into(),
            Some(CallPhase::Connecting) | Some(CallPhase::Active) if !self.is_group() => "Connecting…".into(),
            _ if self.outgoing && self.link.is_none() => "Calling…".into(),
            _ => "Connecting…".into(),
        }
    }

    /// What's wrong right now, if anything (microphone, camera, connection).
    pub fn problem(&self) -> Option<String> {
        let cam = self.out.lock().ok().and_then(|o| o.as_ref().and_then(|o| o.error()));
        cam.or_else(|| locked(&self.error).flatten()).or_else(|| self.audio.lock().ok()?.as_ref()?.error())
    }

    pub fn clear_problem(&self) {
        set(&self.error, None);
    }
}

fn merge_people(old: &[Person], now: &[(String, bool)]) -> Vec<Person> {
    now.iter()
        .map(|(jid, on)| {
            let mut p = old.iter().find(|p| p.jid == *jid).cloned().unwrap_or_else(|| Person { jid: jid.clone(), ..Default::default() });
            p.connected = *on;
            if !on {
                (p.hand, p.sharing, p.muted) = (false, false, false);
            }
            p
        })
        .collect()
}

/// Dev only: a call ringing from `jid` (no engine, no audio).
pub fn demo_ring(jid: &str, video: bool) {
    if let Ok(mut r) = RINGING.lock() {
        let group = jid.ends_with("@g.us");
        r.push(Ringing { call_id: "demo".into(), jid: jid.to_string(), caller: jid.to_string(), video, group, since: Instant::now(), offer: None });
    }
}

/// Dev only: 42 seconds into a call with `jid` (no engine, no audio, no camera). `video` shows
/// drawn test pictures; `people` makes it a group call.
pub fn demo_active(jid: &str, video: bool, people: &[&str]) {
    let a = Active::new(jid, !people.is_empty(), true, None);
    set(&a.connected, Instant::now().checked_sub(Duration::from_secs(42)));
    a.video.store(video, Ordering::Relaxed);
    let card = |w: usize, h: usize, base: [u8; 3]| {
        let px = (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
                let head = (x - 0.5).powi(2) + ((y - 0.42) * 0.8).powi(2) < 0.02;
                let body = y > 0.62 && (x - 0.5).abs() < 0.12 + (y - 0.62) * 0.7;
                let k = if head || body { 0.35 } else { 0.75 + 0.25 * (1.0 - y) };
                egui::Color32::from_rgb((base[0] as f32 * k) as u8, (base[1] as f32 * k) as u8, (base[2] as f32 * k) as u8)
            })
            .collect();
        egui::ColorImage::new([w, h], px)
    };
    if !people.is_empty() {
        let v = people.iter().enumerate().map(|(i, p)| Person { jid: p.to_string(), connected: i + 1 < people.len().max(2), muted: i == 1, hand: i == 0, sharing: false }).collect();
        set(&a.people, v);
    }
    if video {
        if people.is_empty() {
            a.incoming.of(jid).set(card(480, 640, [120, 160, 190]));
        } else {
            a.incoming.of(people[0]).set(card(640, 480, [180, 150, 110]));
        }
        a.incoming.of("me").set(card(640, 360, [110, 170, 140]));
    }
    a.react(people.first().unwrap_or(&jid).to_string(), "👍");
    set_active(&Arc::new(a));
}

// ------------------------------------------------------------------ audio

/// Microphones (true) or speakers (false) plugged in, as (id, name).
pub fn audio_devices(mics: bool) -> Vec<(String, String)> {
    audio::devices(mics)
}

/// Microphone and speakers for one call, each on its own thread.
struct Duplex {
    stop: Arc<AtomicBool>,
    muted: Arc<AtomicBool>,
    error: Arc<Mutex<Option<String>>>,
}

impl Duplex {
    /// Opens the microphone and speakers picked in Settings → Video & voice (or Windows' own).
    fn start(core: &Core) -> Result<(Duplex, async_channel::Receiver<Vec<i16>>, async_channel::Sender<Vec<i16>>)> {
        let cfg = core.cfg();
        let (mic_id, spk_id) = (cfg.call_mic, cfg.call_speaker);
        let stop = Arc::new(AtomicBool::new(false));
        let muted = Arc::new(AtomicBool::new(false));
        let error = Arc::new(Mutex::new(None));
        // ~1 s of slack each way; VoIP drops rather than queues.
        let (mic_tx, mic_rx) = async_channel::bounded::<Vec<i16>>(16);
        let (spk_tx, spk_rx) = async_channel::bounded::<Vec<i16>>(16);
        let (s, m, e) = (stop.clone(), muted.clone(), error.clone());
        std::thread::Builder::new().name("kestrel-call-mic".into()).spawn(move || {
            if let Err(err) = audio::capture(&mic_id, &s, &m, &mic_tx) {
                *e.lock().unwrap() = Some(mic_message(&err));
            }
        })?;
        let (s, e) = (stop.clone(), error.clone());
        std::thread::Builder::new().name("kestrel-call-speaker".into()).spawn(move || {
            if let Err(err) = audio::render(&spk_id, &s, &spk_rx) {
                *e.lock().unwrap() = Some(format!("Couldn't use the speakers: {err}"));
            }
        })?;
        Ok((Duplex { stop, muted, error }, mic_rx, spk_tx))
    }

    fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    fn error(&self) -> Option<String> {
        self.error.lock().ok()?.clone()
    }
}

impl Drop for Duplex {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn mic_message(e: &anyhow::Error) -> String {
    #[cfg(windows)]
    {
        let code = e.downcast_ref::<windows::core::Error>().map(|w| w.code().0 as u32).unwrap_or(0);
        match code {
            0x8007_0005 => return crate::av::MIC_BLOCKED.to_string(),
            0x8007_0490 | 0x8889_0004 => return crate::av::NO_MIC.to_string(),
            _ => {}
        }
    }
    format!("Couldn't use the microphone: {e}")
}

#[cfg(windows)]
mod audio {
    use super::*;
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
    use windows::core::Interface;

    fn format() -> WAVEFORMATEX {
        WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * 2,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        }
    }

    /// Microphones (or speakers) plugged in, as (id, name).
    pub fn devices(mics: bool) -> Vec<(String, String)> {
        use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
        use windows::Win32::System::Com::{CoTaskMemFree, STGM_READ};
        let list = || -> Result<Vec<(String, String)>> {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                let all = en.EnumAudioEndpoints(if mics { eCapture } else { eRender }, DEVICE_STATE_ACTIVE)?;
                let mut out = Vec::new();
                for i in 0..all.GetCount()? {
                    let d = all.Item(i)?;
                    let p = d.GetId()?;
                    let id = p.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(p.0 as _));
                    let name = d.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName)?.to_string();
                    out.push((id, name));
                }
                Ok(out)
            }
        };
        // egui's thread belongs to another COM apartment: ask from a thread of our own
        std::thread::scope(|s| s.spawn(|| list().unwrap_or_default()).join().unwrap_or_default())
    }

    /// Open the default communications device for `flow`, 16 kHz mono, marked as a
    /// call so Windows applies its voice processing (echo cancellation where the
    /// device offers it).
    unsafe fn open(flow: EDataFlow, id: &str) -> Result<IAudioClient> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            // The picked device, if it's still plugged in.
            let picked = if id.is_empty() { None } else { en.GetDevice(&windows::core::HSTRING::from(id)).ok().filter(|d| d.GetState().is_ok_and(|s| s == DEVICE_STATE_ACTIVE)) };
            let dev = match picked {
                Some(d) => d,
                None => en.GetDefaultAudioEndpoint(flow, eCommunications).or_else(|_| en.GetDefaultAudioEndpoint(flow, eConsole))?,
            };
            let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
            if let Ok(c2) = client.cast::<IAudioClient2>() {
                let props = AudioClientProperties {
                    cbSize: std::mem::size_of::<AudioClientProperties>() as u32,
                    bIsOffload: false.into(),
                    eCategory: AudioCategory_Communications,
                    Options: AUDCLNT_STREAMOPTIONS_NONE,
                };
                let _ = c2.SetClientProperties(&props);
            }
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                1_000_000, // 100 ms
                0,
                &format(),
                None,
            )?;
            Ok(client)
        }
    }

    pub fn capture(id: &str, stop: &AtomicBool, muted: &AtomicBool, tx: &async_channel::Sender<Vec<i16>>) -> Result<()> {
        unsafe {
            let client = open(eCapture, id)?;
            let cap: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            let mut block: Vec<i16> = Vec::with_capacity(FRAME * 2);
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(10));
                loop {
                    let n = cap.GetNextPacketSize()?;
                    if n == 0 {
                        break;
                    }
                    let (mut data, mut frames, mut flags) = (std::ptr::null_mut::<u8>(), 0u32, 0u32);
                    cap.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                    let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() || muted.load(Ordering::Relaxed);
                    if silent {
                        block.extend(std::iter::repeat_n(0i16, frames as usize));
                    } else {
                        block.extend_from_slice(std::slice::from_raw_parts(data as *const i16, frames as usize));
                    }
                    cap.ReleaseBuffer(frames)?;
                    while block.len() >= FRAME {
                        let f: Vec<i16> = block.drain(..FRAME).collect();
                        if tx.is_closed() {
                            let _ = client.Stop();
                            return Ok(());
                        }
                        let _ = tx.try_send(f);
                    }
                }
            }
            let _ = client.Stop();
        }
        Ok(())
    }

    pub fn render(id: &str, stop: &AtomicBool, rx: &async_channel::Receiver<Vec<i16>>) -> Result<()> {
        unsafe {
            let client = open(eRender, id)?;
            let out: IAudioRenderClient = client.GetService()?;
            let size = client.GetBufferSize()?;
            // start with a little silence so the first packets don't underrun
            let buf = out.GetBuffer(size)?;
            std::ptr::write_bytes(buf, 0, size as usize * 2);
            out.ReleaseBuffer(size, 0)?;
            client.Start()?;
            let mut queue: VecDeque<i16> = VecDeque::with_capacity(RATE as usize);
            // Keep at most ~250 ms queued: late audio is worse than lost audio in a call.
            let max_queue = RATE as usize / 4;
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(10));
                while let Ok(f) = rx.try_recv() {
                    queue.extend(f);
                }
                if rx.is_closed() && queue.is_empty() {
                    break;
                }
                while queue.len() > max_queue {
                    queue.pop_front();
                }
                let padding = client.GetCurrentPadding()?;
                let free = size.saturating_sub(padding) as usize;
                if free == 0 {
                    continue;
                }
                let buf = out.GetBuffer(free as u32)? as *mut i16;
                let dst = std::slice::from_raw_parts_mut(buf, free);
                for s in dst.iter_mut() {
                    *s = queue.pop_front().unwrap_or(0);
                }
                out.ReleaseBuffer(free as u32, 0)?;
            }
            let _ = client.Stop();
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod audio {
    use super::*;
    pub fn devices(_: bool) -> Vec<(String, String)> {
        Vec::new()
    }
    pub fn capture(_: &str, _: &AtomicBool, _: &AtomicBool, _: &async_channel::Sender<Vec<i16>>) -> Result<()> {
        anyhow::bail!("calls need Windows audio")
    }
    pub fn render(_: &str, _: &AtomicBool, _: &async_channel::Receiver<Vec<i16>>) -> Result<()> {
        anyhow::bail!("calls need Windows audio")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn call_links_are_recognised() {
        assert_eq!(link_kind("https://call.whatsapp.com/video/AbCdEf123456"), Some(true));
        assert_eq!(link_kind(" https://call.whatsapp.com/voice/AbC-dEf_123456?x=1 "), Some(false));
        assert_eq!(link_kind("call.whatsapp.com/video/AbCdEf123456"), Some(true));
        assert_eq!(link_kind("https://chat.whatsapp.com/AbCdEf123456"), None);
        assert_eq!(link_kind("https://call.whatsapp.com/video/"), None);
        assert_eq!(link_kind("https://call.whatsapp.com.evil.example/video/AbCdEf123456"), None);
    }

    #[test]
    fn whatsapps_own_list_decides_who_is_in_the_call() {
        let old = vec![
            Person { jid: "a".into(), connected: true, hand: true, muted: true, ..Default::default() },
            Person { jid: "gone".into(), connected: true, ..Default::default() },
        ];
        let now = merge_people(&old, &[("a".into(), true), ("b".into(), false)]);
        assert_eq!(now.len(), 2);
        assert!(now[0].hand && now[0].muted && now[0].connected);
        assert!(!now[1].connected);
        // someone who left comes back with a clean slate
        let left = merge_people(&now, &[("a".into(), false)]);
        assert!(!left[0].hand && !left[0].muted && !left[0].connected);
    }
}
