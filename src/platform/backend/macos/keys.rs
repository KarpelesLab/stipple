//! Raw key events on macOS: a [`KeyEvent`] for every key-down, key-up and
//! modifier change (`NSEventTypeFlagsChanged`, where a modifier key alone
//! goes down or up), and for the media keys, which come as
//! `NSEventTypeSystemDefined` events ([`media_key`]).
//!
//! `keyCode` gives the physical key, the device-dependent bits of
//! `modifierFlags` the left/right modifiers, `isARepeat` the repeat flag,
//! `characters` the text and `charactersIgnoringModifiers` the text with
//! only Shift applied. With an Option key held that acts as Meta (see
//! [`OptionAsMeta`](crate::platform::OptionAsMeta)), the text is the latter:
//! Option+B gives `b`, not `∫`.

use super::{CTX, Id, event_string, msg_bool, msg_u16, msg_u64, sel};
use crate::platform::event::ButtonState;
use crate::platform::input;
use crate::platform::key::{KeyEvent, PhysicalKey, key_text};
use crate::platform::native::objc::{self, msg};

/// `NSEventTypeFlagsChanged`.
pub(super) const NS_FLAGS_CHANGED: u64 = 12;
/// `NSEventTypeSystemDefined`.
pub(super) const NS_SYSTEM_DEFINED: u64 = 14;
const NS_KEY_DOWN: u64 = 10;
const NS_KEY_UP: u64 = 11;

/// The raw key event for a key-down, key-up or flags-changed `NSEvent` of
/// type `etype`; `None` for other events, and for a flags change that isn't
/// a modifier key's.
///
/// # Safety
/// `ev` must be a live `NSEvent` of type `etype`.
pub(super) unsafe fn raw_event(etype: u64, ev: Id) -> Option<KeyEvent> {
    let kc = unsafe { msg_u16(ev, sel("keyCode")) };
    let flags = unsafe { msg_u64(ev, sel("modifierFlags")) };
    let state = match etype {
        NS_KEY_DOWN => ButtonState::Pressed,
        NS_KEY_UP => ButtonState::Released,
        NS_FLAGS_CHANGED => input::mac_flags_changed(kc, flags)?,
        _ => return None,
    };
    let modifiers = input::mac_modifiers(flags);
    let sides = input::mac_sides(flags);
    let physical = PhysicalKey::from_mac_keycode(kc);
    // A flags-changed event has no characters (asking raises) and no repeat.
    let is_key = etype != NS_FLAGS_CHANGED;
    let ignoring = if is_key {
        unsafe { event_string(ev, "charactersIgnoringModifiers") }
    } else {
        None
    };
    let logical = input::raw_logical(
        input::mac_keycode(kc),
        physical,
        ignoring.as_deref(),
        u32::from(kc),
    );
    let mut key = KeyEvent::new(state, logical, physical);
    key.modifiers = modifiers;
    key.sides = sides;
    key.scancode = u32::from(kc);
    if is_key && state == ButtonState::Pressed {
        key.repeat = unsafe { msg_bool(ev, sel("isARepeat")) };
        let meta = option_is_meta(&key);
        key.text_ignoring_modifiers = ignoring.as_deref().and_then(key_text);
        key.text = if modifiers.ctrl || modifiers.meta || meta {
            key.text_ignoring_modifiers.clone()
        } else {
            unsafe { event_string(ev, "characters") }
                .as_deref()
                .and_then(key_text)
        };
    }
    Some(key)
}

/// Whether `key` is held with an Option key acting as Meta, so it skips the
/// input method.
pub(super) fn option_is_meta(key: &KeyEvent) -> bool {
    key.modifiers.alt && CTX.with(|c| c.borrow().option_as_meta).applies(key.sides)
}

/// The raw key event for a media key (Play/Pause, Next, Previous, and the
/// Fast and Rewind keys as next and previous): an `NSEventTypeSystemDefined`
/// event of subtype 8 (see [`input::mac_media_key`]). AppKit hands those to
/// the active app only. `None` for other system-defined events, and while
/// the app has a media session: macOS then hands the keys to it, through
/// Now Playing, as commands.
///
/// # Safety
/// `ev` must be a live `NSEvent` of type [`NS_SYSTEM_DEFINED`] (`subtype`
/// and `data1` raise on most other types).
pub(super) unsafe fn media_key(ev: Id) -> Option<KeyEvent> {
    let subtype = unsafe { msg!(ev, "subtype", () -> i16) };
    if subtype != input::MAC_AUX_CONTROL_BUTTONS {
        return None;
    }
    let data1 = unsafe { msg!(ev, "data1", () -> i64) };
    let mut key = input::mac_media_key(subtype, data1)?;
    if self_test_on() {
        let to = if crate::platform::media::session_live() {
            "the session"
        } else {
            "the app"
        };
        println!(
            "Cocoa media key: {:?} {:?} repeat={} to {to}",
            key.logical, key.state, key.repeat
        );
    }
    if crate::platform::media::session_live() {
        return None;
    }
    key.modifiers = input::mac_modifiers(unsafe { msg_u64(ev, sel("modifierFlags")) });
    Some(key)
}

/// Whether the media keys' self-test runs (`STIPPLE_COCOA_MEDIA_KEYS`).
fn self_test_on() -> bool {
    std::env::var_os("STIPPLE_COCOA_MEDIA_KEYS").is_some()
}

/// The media keys' self-test: with `STIPPLE_COCOA_MEDIA_KEYS` set to
/// seconds (`1,4`), a Play/Pause press and release goes into the app's own
/// event queue (`-[NSApplication postEvent:atStart:]`, nothing outside the
/// app sees it) that many seconds after the loop starts, as the keyboard's
/// `NSEventTypeSystemDefined` events, and [`media_key`] prints where each
/// went (`Cocoa media key: MediaPlayPause Pressed repeat=false to the
/// app`): to the app as keys, or, while it has a media session, to the
/// session.
pub(super) fn self_test() {
    let Ok(when) = std::env::var("STIPPLE_COCOA_MEDIA_KEYS") else {
        return;
    };
    let delays: Vec<f64> = when
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .filter(|s: &f64| s.is_finite() && *s >= 0.0)
        .collect();
    std::thread::spawn(move || {
        let start = std::time::Instant::now();
        for at in delays {
            let at = std::time::Duration::from_secs_f64(at);
            std::thread::sleep(at.saturating_sub(start.elapsed()));
            // NX_KEYTYPE_PLAY, down then up.
            for flags in [0x0a00_i64, 0x0b00] {
                post_system_defined((16 << 16) | flags, flags as u64);
            }
        }
    });
}

/// Post an `NSEventTypeSystemDefined` event of subtype 8 with `data1` to the
/// app's own queue. Safe from any thread (as `postEvent:atStart:` is).
fn post_system_defined(data1: i64, flags: u64) {
    let kind = NS_SYSTEM_DEFINED;
    let at = super::CgPoint { x: 0.0, y: 0.0 };
    let time = 0.0_f64;
    let window = 0_i64;
    let context: Id = std::ptr::null_mut();
    let subtype = input::MAC_AUX_CONTROL_BUTTONS;
    let data2 = -1_i64;
    unsafe {
        let event = msg!(
            objc::class("NSEvent"),
            "otherEventWithType:location:modifierFlags:timestamp:windowNumber:context:subtype:data1:data2:",
            (
                kind: u64,
                at: super::CgPoint,
                flags: u64,
                time: f64,
                window: i64,
                context: Id,
                subtype: i16,
                data1: i64,
                data2: i64
            ) -> Id
        );
        if event.is_null() {
            println!("Cocoa media key: could not make an event");
            return;
        }
        let app = msg!(objc::class("NSApplication"), "sharedApplication", () -> Id);
        let first = false;
        msg!(app, "postEvent:atStart:", (event: Id, first: bool) -> ());
    }
}
