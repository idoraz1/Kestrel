//! Are you there? "Away" rules and flows ask this.
//!
//! On a PC it's the time since the last key or mouse movement. A server has no keyboard: there
//! it's the time since your PC's Kestrel, or the web page, last said that you're using it.

/// "Away" means not there for this long.
pub const AWAY_SECS: u64 = 600;

pub fn away() -> bool {
    idle_secs() >= AWAY_SECS
}

/// Seconds since the last keyboard or mouse input anywhere on the PC.
#[cfg(all(windows, feature = "desktop"))]
pub fn idle_secs() -> u64 {
    #[repr(C)]
    struct LastInputInfo {
        cb_size: u32,
        dw_time: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetLastInputInfo(plii: *mut LastInputInfo) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetTickCount() -> u32;
    }
    let mut info = LastInputInfo { cb_size: std::mem::size_of::<LastInputInfo>() as u32, dw_time: 0 };
    // SAFETY: plain Win32 calls with a correctly sized struct.
    unsafe {
        if GetLastInputInfo(&mut info) == 0 {
            return 0;
        }
        (GetTickCount().wrapping_sub(info.dw_time) / 1000) as u64
    }
}

#[cfg(not(all(windows, feature = "desktop")))]
pub fn idle_secs() -> u64 {
    SEEN.lock().unwrap_or_else(|p| p.into_inner()).map(|t| t.elapsed().as_secs()).unwrap_or(u64::MAX)
}

static SEEN: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// You were just seen, `ago` seconds back: on your PC, or on the web page.
pub fn seen(ago: u64) {
    let Some(at) = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(ago)) else { return };
    let mut s = SEEN.lock().unwrap_or_else(|p| p.into_inner());
    if s.is_none_or(|t| at > t) {
        *s = Some(at);
    }
}
