//! Dev only: a scripted mouse and keyboard for the offscreen screenshots (`KESTREL_SHOT`), so
//! hover states and menus can be looked at. The events go straight into this app's own input;
//! the real mouse and keyboard are never touched. Release builds don't use it.
//!
//! `KESTREL_INPUT` is a list of steps, `frame:what`, separated by `;`
//! `20:300,200` moves the mouse there, `22:click` and `22:rclick` press where it is,
//! `down` and `up` press and let go (for dragging), `25:text:hello` types, `27:key:Enter` presses
//! a key (`27:key:Shift+ArrowLeft` with Shift) and `30:wheel:-3` turns the wheel. `20:min` minimises
//! the window and then lets a message arrive, to see that it still notifies.

use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, ViewportId};
use std::sync::Mutex;

struct Script {
    steps: Vec<(u64, String)>,
    frame: u64,
    at: Pos2,
}

static SCRIPT: Mutex<Option<Script>> = Mutex::new(None);

/// True when the script asks for the window to be minimised.
pub(super) fn feed(raw: &mut RawInput, own_window: bool) -> bool {
    let Ok(list) = std::env::var("KESTREL_INPUT") else { return false };
    if std::env::var_os("KESTREL_SHOT").is_none() || (raw.viewport_id == ViewportId::ROOT) == own_window {
        return false;
    }
    let mut minimise = false;
    let Ok(mut s) = SCRIPT.lock() else { return false };
    let s = s.get_or_insert_with(|| Script {
        steps: list.split(';').filter_map(|x| x.split_once(':')).filter_map(|(f, w)| Some((f.trim().parse().ok()?, w.to_string()))).collect(),
        frame: 0,
        at: Pos2::new(-10.0, -10.0),
    });
    s.frame += 1;
    // only the script moves this mouse
    raw.events.retain(|e| !matches!(e, Event::PointerMoved(_) | Event::PointerButton { .. } | Event::PointerGone | Event::MouseMoved(_)));
    raw.focused = true;
    for (_, what) in s.steps.iter().filter(|(f, _)| *f == s.frame) {
        let press = |button, pressed| Event::PointerButton { pos: s.at, button, pressed, modifiers: Modifiers::NONE };
        if let Some(t) = what.strip_prefix("text:") {
            raw.events.push(Event::Text(t.to_string()));
        } else if let Some(k) = what.strip_prefix("key:") {
            let (modifiers, k) = match k.split_once('+') {
                Some(("Shift", k)) => (Modifiers::SHIFT, k),
                Some(("Ctrl", k)) => (Modifiers::COMMAND | Modifiers::CTRL, k),
                _ => (Modifiers::NONE, k),
            };
            if let Some(key) = Key::from_name(k) {
                for pressed in [true, false] {
                    raw.events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
                }
            }
        } else if let Some(dy) = what.strip_prefix("wheel:") {
            raw.events.push(Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::Vec2::new(0.0, dy.trim().parse().unwrap_or(0.0)),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            });
        } else if what == "min" {
            minimise = true;
        } else if what == "down" || what == "up" {
            raw.events.push(press(PointerButton::Primary, what == "down"));
        } else if what == "click" || what == "rclick" || what == "sclick" {
            // (sclick: with Shift held)
            raw.events.push(Event::ModifiersChanged(if what == "sclick" { Modifiers::SHIFT } else { Modifiers::NONE }));
            let b = if what == "rclick" { PointerButton::Secondary } else { PointerButton::Primary };
            raw.events.push(press(b, true));
            raw.events.push(press(b, false));
        } else if let Some((x, y)) = what.split_once(',') {
            s.at = Pos2::new(x.trim().parse().unwrap_or(0.0), y.trim().parse().unwrap_or(0.0));
            raw.events.push(Event::PointerMoved(s.at));
        }
    }
    minimise
}
