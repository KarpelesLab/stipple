//! Keys on Wayland: raw key events
//! ([`Event::RawKey`](crate::platform::Event::RawKey)) and client-side key
//! repeat.
//!
//! The compositor reports each key once, as an evdev code, and leaves
//! repeating to the client: `wl_keyboard.repeat_info` gives the rate and
//! delay. While a key that repeats is held, the event loop waits until
//! [`KeyRepeat::deadline`] along with the connection, and each repeat goes
//! through the same path as the press (input method aside: a key the
//! compositor's input method took never reaches the client).

use super::{
    XKB_MOD2, XkbKeymap, evdev_keypad_event, evdev_to_event, keysym_name_to_event, keysym_value,
    wl_modifiers,
};
use crate::platform::ControlFlow;
use crate::platform::compose::ComposeState;
use crate::platform::event::{ButtonState, Event, KeyCode};
use crate::platform::key::{KeyRepeat, SideTracker, keysym_logical, keysym_text};
use crate::platform::{KeyEvent, PhysicalKey};

/// What happened to a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stroke {
    Press,
    Release,
    /// Held long enough to repeat (generated here, not by the compositor).
    Repeat,
}

/// The keyboard's state between messages.
#[derive(Default)]
pub(super) struct Keys {
    /// Dead keys and compose sequences: the client's job on Wayland.
    pub(super) compose: ComposeState,
    pub(super) repeat: KeyRepeat,
    sides: SideTracker,
}

impl Keys {
    /// `wl_keyboard.leave`, or the keyboard went away: nothing is held any
    /// more.
    pub(super) fn reset(&mut self) {
        self.repeat.cancel();
        self.sides.clear();
    }

    /// Key `key` (evdev) went down or up, or repeated, with the modifier
    /// state `mods` (xkb's depressed | latched | locked) and the keyboard's
    /// effective group `group` (the layout it types in, from 0). Delivers
    /// the raw key and then, unless the app took it, the compose result or
    /// the key's own event. Starts or stops the repeat.
    pub(super) fn key(
        &mut self,
        keymap: Option<&XkbKeymap>,
        (mods, group): (u32, u32),
        (key, stroke): (u32, Stroke),
        now: std::time::Instant,
        handler: &mut dyn FnMut(Event) -> ControlFlow,
    ) -> ControlFlow {
        let pressed = stroke != Stroke::Release;
        let repeat = stroke == Stroke::Repeat;
        let modifiers = wl_modifiers(mods, keymap);
        // What the key types in the group, at the level AltGr picks too,
        // and the key itself, at the level Shift and the locks pick.
        let sym = keymap.and_then(|m| m.sym(key + 8, mods, group));
        let ks = sym.and_then(keysym_value);
        let own_ks = keymap
            .and_then(|m| m.logical_sym(key + 8, mods, group))
            .and_then(keysym_value);
        // With Control, Alt or the logo key held, a letter that isn't Latin
        // in the group is the key's Latin letter in another group, so
        // Ctrl+С under Russian copies as Ctrl+C does.
        let latin = keymap
            .filter(|_| modifiers.ctrl || modifiers.alt || modifiers.meta)
            .and_then(|m| m.latin_sym(key + 8, mods, group));
        let logical_ks = latin.and_then(keysym_value).or(own_ks);
        let state = if pressed {
            ButtonState::Pressed
        } else {
            ButtonState::Released
        };
        // A virtual keyboard's codes aren't positions: say so rather than
        // name the wrong key.
        let physical = match keymap {
            Some(m) if !m.evdev_keycodes => PhysicalKey::UNIDENTIFIED,
            _ => PhysicalKey::from_evdev(key),
        };
        let logical = match logical_ks {
            Some(ks) => keysym_logical(ks),
            // No keymap: the layout-independent table's idea of the key.
            None => match no_keymap_event(key, true, mods) {
                Some(Event::Key { code, .. }) => code,
                Some(Event::Text(t)) => t
                    .chars()
                    .next()
                    .map_or(KeyCode::Unidentified(key), KeyCode::Char),
                _ => KeyCode::Unidentified(key),
            },
        };
        if !repeat {
            if pressed {
                self.repeat.press(key, repeats(physical, logical), now);
            } else {
                self.repeat.release(key);
            }
        }
        let shortcut = modifiers.ctrl || modifiers.meta;
        let composed = ks
            .filter(|_| pressed)
            .and_then(|ks| crate::platform::compose::feed_event(&mut self.compose, ks, shortcut));
        if let Some(ime) = composed {
            return handler(Event::Ime(ime));
        }
        let mut raw = KeyEvent::new(state, logical, physical);
        raw.modifiers = modifiers;
        raw.sides = self.sides.update(physical, state, modifiers);
        raw.repeat = repeat;
        raw.scancode = key + 8;
        if pressed {
            let no_keymap = match logical {
                KeyCode::Char(c) => Some(c.to_string()),
                KeyCode::Space => Some(" ".into()),
                _ => None,
            };
            raw.text = ks.map_or_else(|| no_keymap.clone(), keysym_text);
            raw.text_ignoring_modifiers = own_ks.map_or(no_keymap, keysym_text);
        }
        let (used, flow) = crate::platform::key::deliver_raw(raw, &mut *handler);
        if used || flow == ControlFlow::Exit {
            return flow;
        }
        let ev = match latin.or(sym) {
            Some(sym) => keysym_name_to_event(sym, pressed, modifiers),
            None => no_keymap_event(key, pressed, mods),
        };
        match ev {
            Some(ev) => handler(ev),
            None => ControlFlow::Wait,
        }
    }
}

/// Key `key` (evdev) as the layout-independent tables have it, for when no
/// keymap came, with the modifier state `mods`: the keypad by Num Lock
/// (taken to be Mod2), the rest by the evdev table.
fn no_keymap_event(key: u32, pressed: bool, mods: u32) -> Option<Event> {
    let modifiers = wl_modifiers(mods, None);
    evdev_keypad_event(key, pressed, modifiers, mods & XKB_MOD2 != 0)
        .or_else(|| evdev_to_event(key, pressed, modifiers))
}

/// Whether holding a key repeats it: not the modifiers and locks.
fn repeats(physical: PhysicalKey, logical: KeyCode) -> bool {
    !physical.is_modifier()
        && !matches!(
            logical,
            KeyCode::Shift
                | KeyCode::Control
                | KeyCode::Alt
                | KeyCode::Meta
                | KeyCode::AltGraph
                | KeyCode::CapsLock
                | KeyCode::NumLock
                | KeyCode::ScrollLock
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn run(
        keys: &mut Keys,
        key: u32,
        pressed: bool,
        repeat: bool,
        take_raw: bool,
        t: Instant,
    ) -> Vec<Event> {
        let mut out = Vec::new();
        let stroke = match (pressed, repeat) {
            (_, true) => Stroke::Repeat,
            (true, false) => Stroke::Press,
            (false, false) => Stroke::Release,
        };
        keys.key(None, (0, 0), (key, stroke), t, &mut |e| {
            if take_raw && matches!(e, Event::RawKey(_)) {
                crate::platform::consume_key();
            }
            out.push(e);
            ControlFlow::Wait
        });
        out
    }

    #[test]
    fn keys_go_out_raw_then_translated() {
        let mut keys = Keys::default();
        let t0 = Instant::now();
        let out = run(&mut keys, 30, true, false, false, t0); // KEY_A
        assert_eq!(out.len(), 2);
        let Event::RawKey(raw) = &out[0] else {
            panic!("raw first: {out:?}")
        };
        assert_eq!(raw.logical, KeyCode::Char('a'));
        assert_eq!(raw.physical.name(), Some("KeyA"));
        assert_eq!(raw.text.as_deref(), Some("a"));
        assert!(!raw.repeat);
        assert_eq!(out[1], Event::Text("a".into()));
        // Taken raw: nothing else.
        let out = run(&mut keys, 59, true, false, true, t0); // F1
        assert_eq!(out.len(), 1);
        assert!(matches!(&out[0], Event::RawKey(k) if k.logical == KeyCode::F1));
    }

    #[test]
    fn a_held_key_repeats_until_released() {
        let mut keys = Keys::default();
        keys.repeat.set_info(20, 200);
        let t0 = Instant::now();
        run(&mut keys, 14, true, false, false, t0); // Backspace
        assert_eq!(
            keys.repeat.deadline(),
            Some(t0 + Duration::from_millis(200))
        );
        let at = t0 + Duration::from_millis(200);
        let key = keys.repeat.due(at).expect("due");
        let out = run(&mut keys, key, true, true, false, at);
        assert!(matches!(&out[0], Event::RawKey(k) if k.repeat && k.logical == KeyCode::Backspace));
        assert!(matches!(
            &out[1],
            Event::Key {
                code: KeyCode::Backspace,
                ..
            }
        ));
        // The next one a rate interval later.
        assert_eq!(keys.repeat.deadline(), Some(at + Duration::from_millis(50)));
        // A modifier pressed meanwhile doesn't stop it; releasing the key does.
        run(&mut keys, 42, true, false, false, at); // Left Shift
        assert!(keys.repeat.deadline().is_some());
        run(&mut keys, 14, false, false, false, at);
        assert_eq!(keys.repeat.deadline(), None);
        // Leaving the surface stops it too.
        run(&mut keys, 30, true, false, false, at);
        assert!(keys.repeat.deadline().is_some());
        keys.reset();
        assert_eq!(keys.repeat.deadline(), None);
    }

    /// The keymap `wtype -k Tab -k F5 -M ctrl -k d -m ctrl -k Tab -P b`
    /// uploads: its own keycodes, in the order the keys are first typed, and
    /// keysyms by value.
    const WTYPE_KEYMAP: &str = "\
xkb_keymap {
xkb_keycodes \"(unnamed)\" {
minimum = 8;
maximum = 13;
<K1> = 9;
<K2> = 10;
<K3> = 11;
<K4> = 12;
};
xkb_types \"(unnamed)\" { include \"complete\" };
xkb_compatibility \"(unnamed)\" { include \"complete\" };
xkb_symbols \"(unnamed)\" {
key <K1> {[0xff09]};
key <K2> {[0xffc2]};
key <K3> {[0x64]};
key <K4> {[0x62]};
};
};";

    #[test]
    fn a_virtual_keyboard_types_every_key_with_unknown_positions() {
        let map = super::super::parse_xkb(WTYPE_KEYMAP);
        assert!(!map.evdev_keycodes);
        let mut keys = Keys::default();
        let t0 = Instant::now();
        let ctrl = super::super::XKB_CONTROL;
        let mut raw = Vec::new();
        let strokes = [
            (1, 0),    // Tab
            (2, 0),    // F5
            (3, ctrl), // Ctrl+d
            (1, 0),    // Tab
            (4, 0),    // b
        ];
        for (key, mods) in strokes {
            for stroke in [Stroke::Press, Stroke::Release] {
                keys.key(Some(&map), (mods, 0), (key, stroke), t0, &mut |e| {
                    if let Event::RawKey(k) = e {
                        raw.push(k);
                    }
                    ControlFlow::Wait
                });
            }
        }
        let pressed: Vec<_> = raw
            .iter()
            .filter(|k| k.is_press())
            .map(|k| (k.logical, k.modifiers.ctrl))
            .collect();
        assert_eq!(
            pressed,
            [
                (KeyCode::Tab, false),
                (KeyCode::F5, false),
                (KeyCode::Char('d'), true),
                (KeyCode::Tab, false),
                (KeyCode::Char('b'), false),
            ]
        );
        assert_eq!(raw.len(), 10);
        // wtype's key 1 isn't Escape, and its key 4 isn't the 3 key.
        assert!(raw.iter().all(|k| k.physical == PhysicalKey::UNIDENTIFIED));
        assert_eq!(raw[0].scancode, 9);
    }

    /// AltGr+Q and AltGr+E in a German keymap: the raw key is Q or E (its
    /// level without AltGr, as `text_ignoring_modifiers` is), its text @ or
    /// €, which the field then gets; Shift+AltGr+Q gives Ω.
    #[test]
    fn altgr_types_the_third_level() {
        let map = super::super::parse_xkb(super::super::tests::GERMAN_KEYMAP);
        let alt_gr = 1 << 7;
        let shift = super::super::XKB_SHIFT;
        let mut keys = Keys::default();
        let t0 = Instant::now();
        let mut press = |key: u32, mods: u32| {
            let mut out = Vec::new();
            keys.key(Some(&map), (mods, 0), (key, Stroke::Press), t0, &mut |e| {
                out.push(e);
                ControlFlow::Wait
            });
            keys.key(
                Some(&map),
                (mods, 0),
                (key, Stroke::Release),
                t0,
                &mut |_| ControlFlow::Wait,
            );
            out
        };
        // KEY_Q (16), KEY_E (18).
        for (key, mods, logical, text) in [
            (16, alt_gr, 'q', "@"),
            (18, alt_gr, 'e', "\u{20ac}"),
            (16, alt_gr | shift, 'Q', "\u{3a9}"),
            (16, 0, 'q', "q"),
        ] {
            let out = press(key, mods);
            let Some(Event::RawKey(raw)) = out.first() else {
                panic!("raw first: {out:?}")
            };
            assert_eq!(raw.logical, KeyCode::Char(logical), "{text}");
            assert_eq!(raw.text.as_deref(), Some(text));
            assert_eq!(
                raw.text_ignoring_modifiers.as_deref(),
                Some(logical.to_string().as_str())
            );
            assert!(!raw.modifiers.alt, "AltGr isn't Alt");
            assert_eq!(out.get(1), Some(&Event::Text(text.into())));
        }
    }

    /// Q in a `us,ru` keymap with the Russian group current: the raw key's
    /// logical key and text are the group's й (Й with Shift), its physical
    /// key stays KeyQ, and the field gets й; back in the first group, q.
    /// With Ctrl it's the shortcut Ctrl+Q, by the key's Latin letter.
    #[test]
    fn the_current_group_types_its_layout() {
        let map = super::super::parse_xkb(super::super::tests::US_RU_KEYMAP);
        let shift = super::super::XKB_SHIFT;
        let mut keys = Keys::default();
        let t0 = Instant::now();
        // KEY_Q (16).
        for (mods, group, logical, text) in [
            (0, 1, '\u{439}', "\u{439}"),
            (shift, 1, '\u{419}', "\u{419}"),
            (0, 0, 'q', "q"),
        ] {
            let mut out = Vec::new();
            keys.key(
                Some(&map),
                (mods, group),
                (16, Stroke::Press),
                t0,
                &mut |e| {
                    out.push(e);
                    ControlFlow::Wait
                },
            );
            keys.key(
                Some(&map),
                (mods, group),
                (16, Stroke::Release),
                t0,
                &mut |_| ControlFlow::Wait,
            );
            let Some(Event::RawKey(raw)) = out.first() else {
                panic!("raw first: {out:?}")
            };
            assert_eq!(raw.logical, KeyCode::Char(logical), "{text}");
            assert_eq!(raw.physical.name(), Some("KeyQ"));
            assert_eq!(raw.text.as_deref(), Some(text));
            assert_eq!(raw.text_ignoring_modifiers.as_deref(), Some(text));
            assert_eq!(out.get(1), Some(&Event::Text(text.into())));
        }
        // Ctrl+Q in Russian is the shortcut Ctrl+Q, though it types й.
        let ctrl = super::super::XKB_CONTROL;
        let mut out = Vec::new();
        keys.key(Some(&map), (ctrl, 1), (16, Stroke::Press), t0, &mut |e| {
            out.push(e);
            ControlFlow::Wait
        });
        let Some(Event::RawKey(raw)) = out.first() else {
            panic!("raw first: {out:?}")
        };
        assert_eq!(raw.logical, KeyCode::Char('q'));
        assert!(raw.modifiers.ctrl);
        assert_eq!(raw.text.as_deref(), Some("\u{439}"));
        assert_eq!(raw.text_ignoring_modifiers.as_deref(), Some("\u{439}"));
        assert!(matches!(
            out.get(1),
            Some(Event::Key {
                code: KeyCode::Char('q'),
                modifiers,
                ..
            }) if modifiers.ctrl
        ));
    }
}
