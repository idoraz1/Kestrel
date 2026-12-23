//! Kestrel's place in Windows: the unread badge on the taskbar button, and the icon beside the
//! clock that opens it again (and keeps automations and agents running) after the window closes.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, WAIT_ABANDONED, WAIT_EVENT, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, CreateMutexW, INFINITE, ResetEvent, SetEvent, WaitForMultipleObjects, WaitForSingleObject};
use windows::Win32::UI::Shell::{ITaskbarList3, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW, TaskbarList};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

/// What a click on the icon asks the main window for.
pub static SHOW: AtomicBool = AtomicBool::new(false);
pub static QUIT: AtomicBool = AtomicBool::new(false);
static UNREAD: AtomicU32 = AtomicU32::new(0);
/// The hidden window that owns the icon, as a number (0: no icon).
static TRAY: AtomicU64 = AtomicU64::new(0);
static UI: OnceLock<egui::Context> = OnceLock::new();
static TEXTS: OnceLock<[String; 2]> = OnceLock::new();
const TRAY_MSG: u32 = WM_APP + 1;
const SYNC_MSG: u32 = WM_APP + 2;

const RED: [u8; 3] = [0xF1, 0x5C, 0x6D];

/// 3x5 digits, one bit per pixel, for the badge ("+" is number 10).
const DIGITS: [[u8; 5]; 11] = [
    [7, 5, 5, 5, 7], [2, 6, 2, 2, 7], [7, 1, 7, 4, 7], [7, 1, 7, 1, 7], [5, 5, 7, 1, 1], [7, 4, 7, 1, 7],
    [7, 4, 7, 5, 7], [7, 1, 1, 2, 2], [7, 5, 7, 5, 7], [7, 5, 7, 1, 7], [0, 2, 7, 2, 0],
];

/// A red disc with the count ("9+" above nine), as RGBA.
fn badge_pixels(n: usize, count: u32) -> Vec<u8> {
    let mut px = vec![0u8; n * n * 4];
    let glyphs: Vec<usize> = if count > 9 { vec![9, 10] } else { vec![count as usize] };
    let scale = (n / if glyphs.len() > 1 { 9 } else { 7 }).max(1);
    let w = glyphs.len() * 3 * scale + (glyphs.len() - 1) * scale;
    let (x0, y0) = ((n - w) / 2, (n - 5 * scale) / 2);
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 + 0.5 - n as f32 / 2.0, y as f32 + 0.5 - n as f32 / 2.0);
            let cover = (n as f32 / 2.0 - (fx * fx + fy * fy).sqrt() + 0.5).clamp(0.0, 1.0);
            let mut c = RED;
            if x >= x0 && y >= y0 && x < x0 + w && y < y0 + 5 * scale {
                let col = (x - x0) / scale;
                let (g, sub) = (col / 4, col % 4);
                if sub < 3 && glyphs.get(g).is_some_and(|d| DIGITS[*d][(y - y0) / scale] >> (2 - sub) & 1 == 1) {
                    c = [255; 3];
                }
            }
            px[(y * n + x) * 4..(y * n + x) * 4 + 4].copy_from_slice(&[c[0], c[1], c[2], (cover * 255.0) as u8]);
        }
    }
    px
}

/// Kestrel's logo as `n` x `n` RGBA pixels, from the program's own icon file.
pub fn mark(n: usize) -> Vec<u8> {
    static PICS: OnceLock<Vec<image::RgbaImage>> = OnceLock::new();
    let pics = PICS.get_or_init(|| {
        let ico: &[u8] = include_bytes!("../assets/kestrel.ico");
        let word = |at: usize| u32::from_le_bytes([ico[at], ico[at + 1], ico[at + 2], ico[at + 3]]) as usize;
        // every size in the file is a PNG; tools/make_icon.py writes the smallest first
        (0..ico[4] as usize)
            .filter_map(|i| {
                let (len, at) = (word(6 + 16 * i + 8), word(6 + 16 * i + 12));
                image::load_from_memory(&ico[at..at + len]).ok().map(|p| p.to_rgba8())
            })
            .collect()
    });
    let Some(p) = pics.iter().find(|p| p.width() as usize >= n).or(pics.last()) else { return vec![0; n * n * 4] };
    if p.width() as usize == n {
        return p.as_raw().clone();
    }
    image::imageops::resize(p, n as u32, n as u32, image::imageops::FilterType::Lanczos3).into_raw()
}

/// The logo for the tray, with a red dot when something is unread.
fn tray_pixels(n: usize, unread: bool) -> Vec<u8> {
    let mut px = mark(n);
    if unread {
        let f = n as f32;
        for y in 0..n {
            for x in 0..n {
                let (dx, dy) = (x as f32 + 0.5 - f * 0.74, y as f32 + 0.5 - f * 0.74);
                let on = (f * 0.26 + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
                let p = &mut px[(y * n + x) * 4..(y * n + x) * 4 + 4];
                for (a, b) in p.iter_mut().zip([RED[0], RED[1], RED[2], 255]) {
                    *a = (*a as f32 + (b as f32 - *a as f32) * on).round() as u8;
                }
            }
        }
    }
    px
}

/// The logo for Kestrel's windows.
pub fn window_icon() -> std::sync::Arc<egui::IconData> {
    static ICON: OnceLock<std::sync::Arc<egui::IconData>> = OnceLock::new();
    ICON.get_or_init(|| std::sync::Arc::new(egui::IconData { rgba: mark(64), width: 64, height: 64 })).clone()
}

/// A Windows icon from RGBA pixels. The caller destroys it.
fn icon(n: usize, rgba: &[u8]) -> Option<HICON> {
    // the colour part wants BGRA; the mask is ignored when there's an alpha channel
    let bgra: Vec<u8> = rgba.chunks(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
    let mask = vec![0u8; n.div_ceil(16) * 2 * n];
    // SAFETY: both buffers are as large as an n x n icon of 32 bits and 1 bit per pixel needs.
    unsafe { CreateIcon(None, n as i32, n as i32, 1, 32, mask.as_ptr(), bgra.as_ptr()).ok() }
}

/// The number on the taskbar button. Call it from the window's own thread, when it changes.
pub fn set_badge(hwnd: isize, count: u32, text: &str) {
    thread_local! {
        static BAR: Option<ITaskbarList3> = {
            // SAFETY: plain COM creation on the window's thread; winit has initialised COM there,
            // and a second initialisation only counts up.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER).ok().filter(|b| b.HrInit().is_ok())
            }
        };
    }
    BAR.with(|bar| {
        let Some(bar) = bar else { return };
        let ic = if count > 0 { icon(20, &badge_pixels(20, count)) } else { None };
        // SAFETY: the handle is the caller's live window; Windows copies the icon.
        unsafe {
            let _ = bar.SetOverlayIcon(HWND(hwnd as _), ic.unwrap_or_default(), &HSTRING::from(text));
            if let Some(i) = ic {
                let _ = DestroyIcon(i);
            }
        }
    });
}

/// Show (or take away) the icon beside the clock. `texts`: "Open Kestrel" and "Quit".
pub fn tray(on: bool, texts: [&str; 2]) {
    let _ = TEXTS.set(texts.map(str::to_string));
    let now = TRAY.load(Ordering::Relaxed);
    if on && now == 0 {
        // claimed at once, so a second call doesn't start another
        TRAY.store(1, Ordering::Relaxed);
        std::thread::spawn(tray_thread);
    } else if !on && now > 1 {
        TRAY.store(0, Ordering::Relaxed);
        // SAFETY: posting to a window that may already be gone only fails.
        unsafe {
            let _ = PostMessageW(Some(HWND(now as usize as _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

/// Windows' own setting: how many lines one notch of the mouse wheel moves (3 unless changed).
pub fn wheel_lines() -> f32 {
    let mut n = 3u32;
    // SAFETY: SPI_GETWHEELSCROLLLINES writes one u32.
    let ok = unsafe { SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, Some((&raw mut n).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    // u32::MAX stands for "one screen at a time"
    if ok.is_err() || n == 0 { 3.0 } else { n.min(12) as f32 }
}

/// The unread count changed: the icon gets or loses its dot.
pub fn set_unread(count: u32) {
    let h = TRAY.load(Ordering::Relaxed);
    if UNREAD.swap(count, Ordering::Relaxed) != count && h > 1 {
        // SAFETY: as above.
        unsafe {
            let _ = PostMessageW(Some(HWND(h as usize as _)), SYNC_MSG, WPARAM(0), LPARAM(0));
        }
    }
}

/// The window that gets woken when something is asked of it.
pub fn window(ctx: &egui::Context) {
    UI.get_or_init(|| ctx.clone());
}

fn ask(what: &AtomicBool) {
    what.store(true, Ordering::Relaxed);
    if let Some(c) = UI.get() {
        c.request_repaint_of(egui::ViewportId::ROOT);
    }
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    let n = UNREAD.load(Ordering::Relaxed);
    let mut d = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP, uCallbackMessage: TRAY_MSG, ..Default::default() };
    let tip = if n > 0 { format!("Kestrel ({n})") } else { "Kestrel".to_string() };
    for (a, b) in d.szTip.iter_mut().zip(tip.encode_utf16().chain([0])) {
        *a = b;
    }
    d.hIcon = icon(32, &tray_pixels(32, n > 0)).unwrap_or_default();
    d
}

fn put(hwnd: HWND, what: windows::Win32::UI::Shell::NOTIFY_ICON_MESSAGE) {
    let d = data(hwnd);
    // SAFETY: `d` is filled in and outlives the call; Windows copies the icon.
    unsafe {
        let _ = Shell_NotifyIconW(what, &d);
        let _ = DestroyIcon(d.hIcon);
    }
}

fn tray_thread() {
    // SAFETY: an ordinary hidden window with its own message loop on this thread.
    unsafe {
        let Ok(inst) = GetModuleHandleW(None) else { return };
        let class = w!("KestrelTray");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(tray_proc), hInstance: inst.into(), lpszClassName: class, ..Default::default() });
        let Ok(hwnd) = CreateWindowExW(WINDOW_EX_STYLE(0), class, w!("Kestrel"), WS_OVERLAPPED, 0, 0, 0, 0, None, None, Some(inst.into()), None) else {
            TRAY.store(0, Ordering::Relaxed);
            return;
        };
        TRAY.store(hwnd.0 as usize as u64, Ordering::Relaxed);
        put(hwnd, NIM_ADD);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        SYNC_MSG => put(hwnd, NIM_MODIFY),
        TRAY_MSG => match lp.0 as u32 {
            WM_LBUTTONUP => ask(&SHOW),
            // SAFETY: a menu made, shown and destroyed here, on the window's own thread.
            WM_RBUTTONUP => unsafe {
                let (Ok(menu), Some(t)) = (CreatePopupMenu(), TEXTS.get()) else { return LRESULT(0) };
                for (i, s) in t.iter().enumerate() {
                    let s = HSTRING::from(s.as_str());
                    let _ = AppendMenuW(menu, MF_STRING, i + 1, PCWSTR(s.as_ptr()));
                }
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                // without this the menu stays open when you click elsewhere
                let _ = SetForegroundWindow(hwnd);
                let pick = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, p.x, p.y, None, hwnd, None);
                let _ = DestroyMenu(menu);
                match pick.0 {
                    1 => ask(&SHOW),
                    2 => ask(&QUIT),
                    _ => {}
                }
            },
            _ => {}
        },
        WM_CLOSE => {
            put(hwnd, NIM_DELETE);
            // SAFETY: our own window, on its own thread.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
        // SAFETY: ends this thread's message loop.
        WM_DESTROY => unsafe { PostQuitMessage(0) },
        // SAFETY: everything else goes to Windows' default handling, unchanged.
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

/// What happens when Kestrel is opened and one may already be running on the same data folder.
/// Two would share one WhatsApp connection and keep cutting each other off.
#[derive(Debug, PartialEq)]
pub enum Start {
    /// There's no other: go on.
    First,
    /// Another one is open, and its window has come forward.
    Open,
    /// Another one is running, but has no window (`--headless`) or doesn't answer.
    Silent,
}

/// Set while closing: a start that comes now waits for this one to be gone, and then goes on.
static LEAVING: AtomicBool = AtomicBool::new(false);

/// `window`: this one has a window, which the next start brings forward.
pub fn only_one(data_dir: &std::path::Path, window: bool) -> Start {
    let dir = std::fs::canonicalize(data_dir).unwrap_or(data_dir.to_path_buf());
    // FNV-1a: names of Windows' objects can't hold a path
    let key = dir.to_string_lossy().to_lowercase().bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    // if Windows won't make the objects, better two Kestrels than none
    start_as(&format!("{key:016x}"), window, 6000, || ask(&SHOW)).unwrap_or(Start::First)
}

fn start_as(key: &str, window: bool, wait_ms: u32, come_forward: impl Fn() + Send + 'static) -> windows::core::Result<Start> {
    let name = |what: &str| HSTRING::from(format!("Local\\Kestrel-{what}-{key}"));
    let mine = |w: WAIT_EVENT| w == WAIT_OBJECT_0 || w == WAIT_ABANDONED;
    // SAFETY: plain kernel objects. They stay open until the process ends, which is also what
    // gives them up when Kestrel crashes.
    unsafe {
        let one = CreateMutexW(None, false, &name("one"))?;
        let show = CreateEventW(None, false, false, &name("show"))?;
        let seen = CreateEventW(None, false, false, &name("seen"))?;
        if !mine(WaitForSingleObject(one, 0)) {
            if window {
                let _ = ResetEvent(seen);
                // you opened this one, so it may let the other one's window come to the front
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                let _ = SetEvent(show);
            }
            let w = WaitForMultipleObjects(&[one, seen], false, wait_ms);
            if w.0 == WAIT_OBJECT_0.0 + 1 {
                return Ok(Start::Open);
            }
            if !mine(w) {
                return Ok(Start::Silent);
            }
            // the other one was just closing
            let _ = ResetEvent(show);
        }
        if window {
            let (show, seen) = (show.0 as usize, seen.0 as usize);
            std::thread::spawn(move || {
                while WaitForSingleObject(HANDLE(show as _), INFINITE) == WAIT_OBJECT_0 && !LEAVING.load(Ordering::Relaxed) {
                    come_forward();
                    let _ = SetEvent(HANDLE(seen as _));
                }
            });
        }
    }
    Ok(Start::First)
}

/// A plain Windows message, for when there's no window of our own to say it in.
pub fn say(text: &str) {
    // SAFETY: both texts outlive the call, which returns when the message is closed.
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), w!("Kestrel"), MB_OK | MB_ICONINFORMATION);
    }
}

/// Before the app exits: Windows would keep showing the icon until the mouse passes over it.
pub fn leave() {
    LEAVING.store(true, Ordering::Relaxed);
    let h = TRAY.swap(0, Ordering::Relaxed);
    if h > 1 {
        put(HWND(h as usize as _), NIM_DELETE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_start_brings_the_first_forward() {
        use std::sync::{Arc, mpsc};
        let key = format!("test-{}", std::process::id());
        let start = |key: &str, window: bool, wait: u32, shown: &Arc<AtomicU32>| {
            let (key, shown) = (key.to_string(), shown.clone());
            start_as(&key, window, wait, move || {
                shown.fetch_add(1, Ordering::Relaxed);
            })
            .unwrap()
        };
        let shown = Arc::new(AtomicU32::new(0));
        // each start on its own thread: Windows counts who holds it by thread
        let (ready, is_ready) = mpsc::channel();
        let (close, closing) = mpsc::channel::<()>();
        let (k, s) = (key.clone(), shown.clone());
        let first = std::thread::spawn(move || {
            ready.send(start(&k, true, 0, &s)).unwrap();
            let _ = closing.recv();
        });
        assert_eq!(is_ready.recv().unwrap(), Start::First);
        assert_eq!(start(&key, true, 5000, &shown), Start::Open);
        assert_eq!(start(&key, true, 5000, &shown), Start::Open);
        assert_eq!(shown.load(Ordering::Relaxed), 2, "both asked the first one to come forward");
        // without a window of its own it only looks
        assert_eq!(start(&key, false, 50, &shown), Start::Silent);
        assert_eq!(shown.load(Ordering::Relaxed), 2);
        // another data folder is another Kestrel
        assert_eq!(start(&format!("{key}-b"), false, 0, &shown), Start::First);
        // the first one ends: the next start goes on
        drop(close);
        first.join().unwrap();
        assert_eq!(start(&key, false, 5000, &shown), Start::First);
    }

    #[test]
    fn badges_are_a_round_disc_with_a_number() {
        for count in [1, 7, 10, 250] {
            let px = badge_pixels(20, count);
            let at = |x: usize, y: usize| &px[(y * 20 + x) * 4..(y * 20 + x) * 4 + 4];
            assert_eq!(at(0, 0)[3], 0, "the corners are see-through");
            assert_eq!(at(10, 1)[..3], RED);
            assert!(px.chunks(4).filter(|p| p[..3] == [255, 255, 255]).count() > 10, "{count} is written on it");
        }
        // above nine it says "9+", so 10 and 250 look the same
        assert_eq!(badge_pixels(20, 10), badge_pixels(20, 250));
        assert_ne!(tray_pixels(32, true), tray_pixels(32, false));
        // the logo: see-through corners, a white receiver in the middle, sizes that aren't in the file too
        for n in [16, 32, 51, 256, 300] {
            let px = mark(n);
            assert_eq!(px.len(), n * n * 4);
            assert_eq!(px[3], 0, "corner at {n}");
            assert!(px.chunks(4).any(|p| p.iter().all(|c| *c > 240)), "receiver at {n}");
        }
    }
}
