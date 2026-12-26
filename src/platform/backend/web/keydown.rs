//! What a `keydown` does on the web, apart from the page: the text it types
//! and whether the page should `preventDefault`. Plain Rust, tested on the
//! host too.

use crate::platform::event::{KeyCode, Modifiers};

/// What [`key`](super::key) makes of a `keydown`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct KeyDown {
    /// The text the key types, delivered after the key.
    pub(crate) text: Option<String>,
    /// Whether the page should `preventDefault`: keys Stipple handles, but
    /// not the browser's own shortcuts (F5, Ctrl+R and so on), and not
    /// Ctrl/Cmd+C and X, whose `copy` and `cut` events carry the clipboard.
    pub(crate) prevent: bool,
}

/// What a `keydown` of `code` with `modifiers` does, in a browser on an
/// Apple host (`apple`: a Mac, iPhone or iPad) or another. `None` for
/// Ctrl/Cmd+V, which the `paste` event that follows delivers, with the
/// text; but on an Apple host Ctrl+V is Cocoa's page down, no paste, and
/// the app's.
pub(crate) fn key_down(code: KeyCode, modifiers: Modifiers, apple: bool) -> Option<KeyDown> {
    let command = modifiers.ctrl || modifiers.meta;
    let shortcut = match code {
        KeyCode::Char(c) if command => Some(c.to_ascii_lowercase()),
        _ => None,
    };
    // Cocoa's Control bindings, which an Apple host's text editing follows
    // (Ctrl+A and E to the line's ends, K deletes to its end, V a page
    // down…).
    let cocoa = apple && modifiers.ctrl && !(modifiers.meta || modifiers.alt);
    if shortcut == Some('v') && !cocoa {
        return None;
    }
    // AltGr arrives as Ctrl+Alt on Windows, and types text. A Mac has no
    // AltGr: Control+Option and a letter is a shortcut there.
    let altgr = modifiers.ctrl && modifiers.alt && !apple;
    let text = match code {
        KeyCode::Char(c) if !command || altgr => Some(c.to_string()),
        KeyCode::Space if !command => Some(" ".to_string()),
        _ => None,
    };
    let prevent = match shortcut {
        // Text the app types (AltGr's) mustn't type into the page's
        // textarea as well, whose `input` event would type it again.
        _ if text.is_some() => true,
        // Select all and undo (with Shift, redo) are Stipple's. Ctrl+Y is
        // redo off Apple hosts; on a Mac it isn't (Cmd+Y opens Chrome's
        // history), so it stays the browser's. On a Mac, Control and a
        // letter Cocoa binds edits the app's text, not the textarea's.
        Some(c) => {
            matches!(c, 'a' | 'z')
                || (c == 'y' && !apple)
                || (cocoa && matches!(c, 'b' | 'd' | 'e' | 'f' | 'h' | 'k' | 'n' | 'p' | 'v'))
        }
        None => !matches!(
            code,
            KeyCode::F1
                | KeyCode::F2
                | KeyCode::F3
                | KeyCode::F4
                | KeyCode::F5
                | KeyCode::F6
                | KeyCode::F7
                | KeyCode::F8
                | KeyCode::F9
                | KeyCode::F10
                | KeyCode::F11
                | KeyCode::F12
        ),
    };
    Some(KeyDown { text, prevent })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn down(c: char, m: Modifiers, apple: bool) -> Option<KeyDown> {
        key_down(KeyCode::Char(c), m, apple)
    }

    fn kept(text: Option<&str>) -> Option<KeyDown> {
        Some(KeyDown {
            text: text.map(str::to_string),
            prevent: true,
        })
    }

    fn left(text: Option<&str>) -> Option<KeyDown> {
        Some(KeyDown {
            text: text.map(str::to_string),
            prevent: false,
        })
    }

    #[test]
    fn the_command_keys_on_either_host() {
        let (ctrl, cmd) = (Modifiers::CTRL, Modifiers::META);
        for apple in [false, true] {
            for m in [ctrl, cmd] {
                // Select all and undo are the app's; copy and cut go on to
                // the browser's copy and cut events; paste comes with its
                // paste event.
                assert_eq!(down('a', m, apple), kept(None));
                assert_eq!(down('z', m, apple), kept(None));
                assert_eq!(down('Z', m | Modifiers::SHIFT, apple), kept(None));
                assert_eq!(down('c', m, apple), left(None));
                assert_eq!(down('x', m, apple), left(None));
                // (A Mac's Ctrl+V is no paste: see below.)
                if !(apple && m == ctrl) {
                    assert_eq!(down('v', m, apple), None);
                }
                // A menu shortcut doesn't type, and the browser keeps its own
                // (a new tab, a reload).
                assert_eq!(down('t', m, apple), left(None));
            }
        }
        // Ctrl+Y redoes off Apple hosts; on a Mac it isn't redo, and Cmd+Y is
        // the browser's history.
        assert_eq!(down('y', ctrl, false), kept(None));
        assert_eq!(down('y', ctrl, true), left(None));
        assert_eq!(down('y', cmd, true), left(None));
    }

    #[test]
    fn cocoas_control_keys_are_the_apps_on_apple_hosts_only() {
        let ctrl = Modifiers::CTRL;
        for c in ['a', 'b', 'd', 'e', 'f', 'h', 'k', 'n', 'p', 'v'] {
            assert_eq!(down(c, ctrl, true), kept(None), "Ctrl+{c} on a Mac");
            assert_eq!(
                down(c.to_ascii_uppercase(), ctrl | Modifiers::SHIFT, true),
                kept(None)
            );
        }
        // Elsewhere the browser's (find, a new window, print, history…),
        // as Cmd and those letters are on a Mac.
        for c in ['b', 'd', 'e', 'f', 'h', 'k', 'n', 'p'] {
            assert_eq!(down(c, ctrl, false), left(None), "Ctrl+{c} off a Mac");
            assert_eq!(down(c, Modifiers::META, true), left(None), "Cmd+{c}");
        }
        // Control and a letter Cocoa doesn't bind stays the browser's.
        assert_eq!(down('t', ctrl, true), left(None));
        // Ctrl+V pages down on a Mac, and no paste event follows it there
        // (Cmd+V pastes); elsewhere the paste event delivers it.
        assert_eq!(down('v', ctrl, false), None);
        assert_eq!(down('V', ctrl | Modifiers::SHIFT, false), None);
        assert_eq!(down('v', Modifiers::META, true), None);
        assert_eq!(down('v', ctrl | Modifiers::ALT, true), None);
    }

    #[test]
    fn altgr_types_off_apple_hosts_only() {
        let ctrl_alt = Modifiers::CTRL | Modifiers::ALT;
        assert_eq!(down('@', ctrl_alt, false), kept(Some("@")));
        assert_eq!(down('x', ctrl_alt, true), left(None));
        // Option types its character on a Mac; Alt and a letter types too.
        assert_eq!(
            down('\u{2248}', Modifiers::ALT, true),
            kept(Some("\u{2248}"))
        );
        assert_eq!(down('x', Modifiers::NONE, true), kept(Some("x")));
    }

    #[test]
    fn named_keys_are_the_apps_but_function_keys() {
        for apple in [false, true] {
            for m in [Modifiers::NONE, Modifiers::META, Modifiers::ALT] {
                assert_eq!(key_down(KeyCode::ArrowLeft, m, apple), kept(None));
            }
            // PageUp and PageDown page the app's text and lists, not the
            // page around it.
            for m in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::ALT] {
                assert_eq!(key_down(KeyCode::PageUp, m, apple), kept(None));
                assert_eq!(key_down(KeyCode::PageDown, m, apple), kept(None));
            }
            assert_eq!(key_down(KeyCode::F5, Modifiers::NONE, apple), left(None));
            assert_eq!(
                key_down(KeyCode::Space, Modifiers::NONE, apple),
                kept(Some(" "))
            );
        }
    }
}
