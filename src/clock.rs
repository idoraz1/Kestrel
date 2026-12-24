//! What time it is where you are. On your PC Windows knows. A server is somewhere else, so there
//! it's the time zone your PC (or the server's TZ setting) told it: opening hours, "today" and
//! the times in notes are yours, not the data centre's.

use chrono::{DateTime, FixedOffset, Utc};

pub fn now() -> DateTime<FixedOffset> {
    here(Utc::now())
}

#[cfg(feature = "desktop")]
pub fn here(t: DateTime<Utc>) -> DateTime<FixedOffset> {
    t.with_timezone(&chrono::Local).fixed_offset()
}

/// This PC's time zone, like "Asia/Jerusalem".
#[cfg(feature = "desktop")]
pub fn zone() -> String {
    iana_time_zone::get_timezone().unwrap_or_default()
}

#[cfg(not(feature = "desktop"))]
static ZONE: std::sync::RwLock<Option<chrono_tz::Tz>> = std::sync::RwLock::new(None);

#[cfg(not(feature = "desktop"))]
pub fn here(t: DateTime<Utc>) -> DateTime<FixedOffset> {
    match *ZONE.read().unwrap_or_else(|p| p.into_inner()) {
        Some(z) => t.with_timezone(&z).fixed_offset(),
        None => t.with_timezone(&chrono::Local).fixed_offset(),
    }
}

#[cfg(not(feature = "desktop"))]
pub fn zone() -> String {
    ZONE.read().unwrap_or_else(|p| p.into_inner()).map(|z| z.name().to_string()).unwrap_or_default()
}

/// A server goes by this time zone from now on. False when there's no such zone.
#[cfg(not(feature = "desktop"))]
pub fn set_zone(name: &str) -> bool {
    let Ok(z) = name.parse::<chrono_tz::Tz>() else { return false };
    *ZONE.write().unwrap_or_else(|p| p.into_inner()) = Some(z);
    true
}

#[cfg(feature = "desktop")]
pub fn set_zone(_: &str) -> bool {
    false
}
