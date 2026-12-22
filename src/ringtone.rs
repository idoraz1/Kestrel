//! Ringtones for incoming calls. Kestrel makes its own tones (small WAV
//! files written once into the data folder) and Windows plays them in a loop
//! while a call rings. No sound files are bundled or downloaded.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// (setting value, name shown in Settings). "off" rings silently.
pub const TONES: [(&str, &str); 5] = [("classic", "Classic"), ("chime", "Chime"), ("pulse", "Pulse"), ("soft", "Soft"), ("off", "Silent")];

const RATE: u32 = 22_050;

/// What is playing now: the tone's name, looping or not.
static PLAYING: Mutex<Option<(String, bool)>> = Mutex::new(None);

/// One cycle of a tone, sound then silence, as 16-bit mono samples.
pub fn samples(tone: &str) -> Vec<i16> {
    let n = |secs: f32| (secs * RATE as f32) as usize;
    let mut out: Vec<f32> = Vec::new();
    let tau = std::f32::consts::TAU;
    match tone {
        // An old phone's bell: two close tones warbling 20 times a second, twice.
        "classic" => {
            for _ in 0..2 {
                for i in 0..n(0.4) {
                    let t = i as f32 / RATE as f32;
                    let warble = if (t * 20.0).fract() < 0.5 { 1.0 } else { 0.55 };
                    out.push(((tau * 440.0 * t).sin() + (tau * 480.0 * t).sin()) * 0.5 * warble);
                }
                out.extend(std::iter::repeat_n(0.0, n(0.2)));
            }
            out.extend(std::iter::repeat_n(0.0, n(1.6)));
        }
        // Three rising bell notes.
        "chime" => {
            for f in [1046.5_f32, 1318.5, 1568.0] {
                for i in 0..n(0.32) {
                    let t = i as f32 / RATE as f32;
                    out.push(((tau * f * t).sin() + 0.3 * (tau * 2.0 * f * t).sin()) * (-t * 7.0).exp() * 0.8);
                }
            }
            out.extend(std::iter::repeat_n(0.0, n(1.4)));
        }
        // Four quick soft beeps.
        "pulse" => {
            for _ in 0..4 {
                for i in 0..n(0.09) {
                    let t = i as f32 / RATE as f32;
                    out.push((tau * 880.0 * t).sin() * (1.0 - t / 0.09).max(0.0) * 0.8);
                }
                out.extend(std::iter::repeat_n(0.0, n(0.08)));
            }
            out.extend(std::iter::repeat_n(0.0, n(1.3)));
        }
        // A gentle swell.
        "soft" => {
            for i in 0..n(1.0) {
                let t = i as f32 / RATE as f32;
                let env = (std::f32::consts::PI * t).sin();
                out.push(((tau * 660.0 * t).sin() * 0.7 + (tau * 990.0 * t).sin() * 0.2) * env * 0.7);
            }
            out.extend(std::iter::repeat_n(0.0, n(1.4)));
        }
        _ => {}
    }
    // short fades so the loop never clicks
    let fade = n(0.004).min(out.len() / 2);
    for i in 0..fade {
        let k = i as f32 / fade as f32;
        out[i] *= k;
        let j = out.len() - 1 - i;
        out[j] *= k;
    }
    out.iter().map(|s| (s.clamp(-1.0, 1.0) * i16::MAX as f32 * 0.6) as i16).collect()
}

/// A 16-bit mono PCM WAV file.
pub fn wav(samples: &[i16]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // mono
    b.extend_from_slice(&RATE.to_le_bytes());
    b.extend_from_slice(&(RATE * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&s.to_le_bytes());
    }
    b
}

/// The tone's file in the data folder, written the first time it's needed.
fn file(dir: &Path, tone: &str) -> Option<PathBuf> {
    if !TONES.iter().any(|(t, _)| *t == tone) || tone == "off" {
        return None;
    }
    let path = dir.join("ringtones").join(format!("{tone}.wav"));
    if !path.exists() {
        std::fs::create_dir_all(path.parent()?).ok()?;
        std::fs::write(&path, wav(&samples(tone))).ok()?;
    }
    Some(path)
}

/// Ring (looping) while `on`, with `tone`; called every frame, so it only
/// acts when something changes. A preview (`play_once`) isn't cut off.
pub fn ring(on: bool, tone: &str, dir: &Path) {
    if silent() {
        return;
    }
    let Ok(mut playing) = PLAYING.lock() else { return };
    let want = on.then(|| (tone.to_string(), true));
    match (&*playing, &want) {
        (Some((t, true)), Some((w, true))) if t == w => return,
        (Some((_, false)), None) | (None, None) => return,
        _ => {}
    }
    if want.is_none() {
        stop();
    } else if let Some(p) = file(dir, tone) {
        play(&p, true);
    }
    *playing = want;
}

/// Plays a tone once (the Settings preview).
pub fn play_once(tone: &str, dir: &Path) {
    if silent() {
        return;
    }
    if let Some(p) = file(dir, tone) {
        play(&p, false);
        if let Ok(mut playing) = PLAYING.lock() {
            *playing = Some((tone.to_string(), false));
        }
    }
}

/// Offscreen screenshot runs never make a sound.
fn silent() -> bool {
    std::env::var_os("KESTREL_SHOT").is_some()
}

#[cfg(windows)]
fn play(path: &Path, looping: bool) {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_LOOP, SND_NODEFAULT};
    let wide: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
    let mut flags = SND_ASYNC | SND_FILENAME | SND_NODEFAULT;
    if looping {
        flags |= SND_LOOP;
    }
    // SAFETY: `wide` is a NUL-terminated path that lives through the call;
    // with SND_ASYNC Windows copies what it needs before returning.
    unsafe {
        let _ = PlaySoundW(windows::core::PCWSTR(wide.as_ptr()), None, flags);
    }
}

#[cfg(windows)]
fn stop() {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_FLAGS};
    // SAFETY: a null sound stops whatever this process is playing.
    unsafe {
        let _ = PlaySoundW(windows::core::PCWSTR::null(), None, SND_FLAGS(0));
    }
}

#[cfg(not(windows))]
fn play(_: &Path, _: bool) {}
#[cfg(not(windows))]
fn stop() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tone_makes_a_valid_wav() {
        for (t, _) in TONES {
            let s = samples(t);
            if t == "off" {
                assert!(s.is_empty());
                continue;
            }
            assert!(s.len() > RATE as usize, "{t} is too short");
            assert!(s.iter().any(|v| v.unsigned_abs() > 3000), "{t} is silent");
            let w = wav(&s);
            assert_eq!(&w[0..4], b"RIFF");
            assert_eq!(u32::from_le_bytes(w[4..8].try_into().unwrap()) as usize, w.len() - 8);
            assert_eq!(u32::from_le_bytes(w[40..44].try_into().unwrap()) as usize, s.len() * 2);
        }
    }
}
