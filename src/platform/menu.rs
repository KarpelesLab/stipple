//! Platform-neutral menus: keyboard shortcuts and the menu bar description a
//! backend turns into a native one (an `NSMenu` on macOS, an `HMENU` on
//! Windows).
//!
//! The app declares its menus with `stipple::core::Menu`; the `App` converts
//! them into a [`NativeMenuBar`] (labels, shortcuts and states, with a numeric
//! id per item) and hands it to
//! [`Window::set_menu_bar`](crate::platform::Window::set_menu_bar). When the
//! user picks an item, the backend reports its id as
//! [`Event::MenuCommand`](crate::platform::Event::MenuCommand).

use crate::platform::event::{KeyCode, Modifiers, apple_keys};

/// A keyboard shortcut (an accelerator), such as Ctrl+S on Windows and Linux
/// and ⌘S on macOS.
///
/// [`command`](Shortcut::command) is the platform's command modifier: Command
/// on macOS, Ctrl elsewhere, so one declaration fits every platform. On the
/// web it's the browser's host that counts: Command on a Mac, iPhone or iPad.
///
/// ```
/// use stipple::core::Shortcut;
/// use stipple::platform::{KeyCode, Modifiers};
/// let save = Shortcut::cmd('s');
/// let ctrl = Modifiers::CTRL;
/// assert!(save.matches_for(KeyCode::Char('s'), ctrl, false));
/// assert_eq!(save.label_for(false), "Ctrl+S");
/// assert_eq!(save.label_for(true), "\u{2318}S");
/// let redo = Shortcut::cmd('z').shift();
/// assert_eq!(redo.label_for(false), "Ctrl+Shift+Z");
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Shortcut {
    /// The key. Letters are stored lower-case and match either case.
    pub key: KeyCode,
    /// The command modifier: Command (⌘) on macOS and iOS (and on the web
    /// on an Apple host), Ctrl elsewhere.
    pub command: bool,
    pub shift: bool,
    /// Alt (Option ⌥ on macOS).
    pub alt: bool,
    /// The Control key itself. On macOS and iOS (and on the web on an Apple
    /// host) that's ⌃, distinct from ⌘; elsewhere it's the same key as
    /// [`command`](Shortcut::command).
    pub ctrl: bool,
}

impl Shortcut {
    /// A key with no modifiers (F5, Delete…).
    pub fn key(key: KeyCode) -> Self {
        let key = match key {
            KeyCode::Char(c) => KeyCode::Char(c.to_ascii_lowercase()),
            other => other,
        };
        Self {
            key,
            command: false,
            shift: false,
            alt: false,
            ctrl: false,
        }
    }

    /// The command modifier plus a character: Ctrl+`c`, or ⌘`c` on macOS
    /// and iOS.
    pub fn cmd(c: char) -> Self {
        Self {
            command: true,
            ..Self::key(KeyCode::Char(c))
        }
    }

    /// The command modifier plus a named key.
    pub fn cmd_key(key: KeyCode) -> Self {
        Self {
            command: true,
            ..Self::key(key)
        }
    }

    /// Also hold Shift.
    pub fn shift(mut self) -> Self {
        self.shift = true;
        self
    }

    /// Also hold Alt (Option on macOS).
    pub fn alt(mut self) -> Self {
        self.alt = true;
        self
    }

    /// Also hold Control (⌃ on macOS; the same as `command` elsewhere).
    pub fn ctrl(mut self) -> Self {
        self.ctrl = true;
        self
    }

    /// Whether pressing `key` with `modifiers` triggers this shortcut, under
    /// the conventions of the platform the app runs on: Apple's on macOS and
    /// iOS, and on the web in a browser on a Mac, iPhone or iPad.
    pub fn matches(&self, key: KeyCode, modifiers: Modifiers) -> bool {
        self.matches_for(key, modifiers, apple_keys())
    }

    /// [`matches`](Shortcut::matches) with the platform explicit: on macOS
    /// (`mac`) `command` is the Command key (reported as `meta`) and `ctrl` the
    /// Control key; elsewhere both mean Ctrl and the logo key must be up.
    pub fn matches_for(&self, key: KeyCode, modifiers: Modifiers, mac: bool) -> bool {
        let same_key = match (self.key, key) {
            (KeyCode::Char(a), KeyCode::Char(b)) => a.eq_ignore_ascii_case(&b),
            (a, b) => a == b,
        };
        let (command, ctrl) = if mac {
            (modifiers.meta, modifiers.ctrl)
        } else {
            let ctrl = modifiers.ctrl && !modifiers.meta;
            (ctrl, ctrl)
        };
        let wants_ctrl = if mac {
            self.ctrl
        } else {
            self.command || self.ctrl
        };
        let wants_command = if mac {
            self.command
        } else {
            self.command || self.ctrl
        };
        same_key
            && command == wants_command
            && ctrl == wants_ctrl
            && modifiers.shift == self.shift
            && modifiers.alt == self.alt
    }

    /// How the shortcut reads in a menu where the app runs: `Ctrl+Shift+S`,
    /// or `⇧⌘S` on macOS, iOS and on the web in a browser on a Mac, iPhone
    /// or iPad.
    pub fn label(&self) -> String {
        self.label_for(apple_keys())
    }

    /// [`label`](Shortcut::label) with the platform explicit.
    pub fn label_for(&self, mac: bool) -> String {
        let mut out = String::new();
        if mac {
            // Apple's order: Control, Option, Shift, Command.
            if self.ctrl {
                out.push('\u{2303}');
            }
            if self.alt {
                out.push('\u{2325}');
            }
            if self.shift {
                out.push('\u{21E7}');
            }
            if self.command {
                out.push('\u{2318}');
            }
            out.push_str(&key_name(self.key, true));
        } else {
            if self.command || self.ctrl {
                out.push_str("Ctrl+");
            }
            if self.alt {
                out.push_str("Alt+");
            }
            if self.shift {
                out.push_str("Shift+");
            }
            out.push_str(&key_name(self.key, false));
        }
        out
    }
}

/// A key's name in a shortcut label.
fn key_name(key: KeyCode, mac: bool) -> String {
    let named = |pc: &str, apple: &str| if mac { apple } else { pc }.to_string();
    match key {
        KeyCode::Char(' ') | KeyCode::Space => named("Space", "Space"),
        KeyCode::Char(c) => c.to_uppercase().collect(),
        KeyCode::Enter => named("Enter", "\u{21A9}"),
        KeyCode::Escape => named("Esc", "\u{238B}"),
        KeyCode::Backspace => named("Backspace", "\u{232B}"),
        KeyCode::Delete => named("Del", "\u{2326}"),
        KeyCode::Tab => named("Tab", "\u{21E5}"),
        KeyCode::Insert => named("Ins", "Ins"),
        KeyCode::Home => named("Home", "\u{2196}"),
        KeyCode::End => named("End", "\u{2198}"),
        KeyCode::PageUp => named("PgUp", "\u{21DE}"),
        KeyCode::PageDown => named("PgDn", "\u{21DF}"),
        KeyCode::ArrowLeft => named("Left", "\u{2190}"),
        KeyCode::ArrowRight => named("Right", "\u{2192}"),
        KeyCode::ArrowUp => named("Up", "\u{2191}"),
        KeyCode::ArrowDown => named("Down", "\u{2193}"),
        KeyCode::F1 => "F1".into(),
        KeyCode::F2 => "F2".into(),
        KeyCode::F3 => "F3".into(),
        KeyCode::F4 => "F4".into(),
        KeyCode::F5 => "F5".into(),
        KeyCode::F6 => "F6".into(),
        KeyCode::F7 => "F7".into(),
        KeyCode::F8 => "F8".into(),
        KeyCode::F9 => "F9".into(),
        KeyCode::F10 => "F10".into(),
        KeyCode::F11 => "F11".into(),
        KeyCode::F12 => "F12".into(),
        KeyCode::Alt => named("Alt", "\u{2325}"),
        KeyCode::ContextMenu => "Menu".into(),
        KeyCode::Shift => named("Shift", "\u{21e7}"),
        KeyCode::Control => named("Ctrl", "\u{2303}"),
        KeyCode::Meta => named("Super", "\u{2318}"),
        KeyCode::AltGraph => "AltGr".into(),
        KeyCode::CapsLock => "CapsLock".into(),
        KeyCode::NumLock => "NumLock".into(),
        KeyCode::ScrollLock => "ScrollLock".into(),
        KeyCode::PrintScreen => "PrintScreen".into(),
        KeyCode::Pause => "Pause".into(),
        KeyCode::Clear => named("Clear", "\u{2327}"),
        KeyCode::MediaPlayPause => named("Play/Pause", "\u{23EF}"),
        KeyCode::MediaPlay => named("Play", "\u{25B6}"),
        KeyCode::MediaPause => named("Pause", "\u{23F8}"),
        KeyCode::MediaStop => named("Stop", "\u{23F9}"),
        KeyCode::MediaTrackNext => named("Next Track", "\u{23ED}"),
        KeyCode::MediaTrackPrevious => named("Previous Track", "\u{23EE}"),
        KeyCode::Unidentified(_) => "?".into(),
    }
}

/// Split a menu label into the text to show and its mnemonic: the character
/// after a single `&` (`"&File"` shows "File" with mnemonic `f`; `&&` is a
/// literal `&`). The mnemonic is lower-case.
///
/// ```
/// use stipple::platform::mnemonic;
/// assert_eq!(mnemonic("&File"), ("File".to_string(), Some('f')));
/// assert_eq!(mnemonic("Save &As…"), ("Save As…".to_string(), Some('a')));
/// assert_eq!(mnemonic("Fish && Chips"), ("Fish & Chips".to_string(), None));
/// ```
pub fn mnemonic(label: &str) -> (String, Option<char>) {
    let (text, at) = mnemonic_at(label);
    let key = at.and_then(|i| text[i..].chars().next()?.to_lowercase().next());
    (text, key)
}

/// [`mnemonic`], with where the mnemonic sits: the byte range of its
/// character in the text to show, for underlining it.
///
/// ```
/// use stipple::platform::mnemonic_at;
/// assert_eq!(mnemonic_at("Save &As…"), ("Save As…".to_string(), Some(5)));
/// assert_eq!(mnemonic_at("A && B"), ("A & B".to_string(), None));
/// ```
pub fn mnemonic_at(label: &str) -> (String, Option<usize>) {
    let mut text = String::with_capacity(label.len());
    let mut at = None;
    let mut chars = label.chars();
    while let Some(c) = chars.next() {
        if c != '&' {
            text.push(c);
            continue;
        }
        match chars.next() {
            Some('&') => text.push('&'),
            Some(next) => {
                if at.is_none() {
                    at = Some(text.len());
                }
                text.push(next);
            }
            None => {}
        }
    }
    (text, at)
}

/// The byte range `[start, end)` of the mnemonic character [`mnemonic_at`]
/// found, for [`Element::underline`](crate::core::Element::underline).
pub fn mnemonic_range(text: &str, at: Option<usize>) -> Option<(usize, usize)> {
    let i = at?;
    let c = text.get(i..)?.chars().next()?;
    Some((i, i + c.len_utf8()))
}

/// One entry of a [`NativeMenu`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum NativeMenuItem {
    /// A command. `label` may carry a `&` mnemonic (see [`mnemonic`]).
    Action {
        /// Reported back as [`Event::MenuCommand`](crate::platform::Event::MenuCommand).
        /// Ids start at 1 and stay below `0x8000`.
        id: u32,
        /// The text, with an optional `&` mnemonic.
        label: String,
        /// The keyboard shortcut shown beside it.
        shortcut: Option<Shortcut>,
        /// Whether it can be picked.
        enabled: bool,
        /// `Some` for a checkable item, with its state.
        checked: Option<bool>,
    },
    /// A divider line.
    Separator,
    /// A nested menu.
    Submenu(NativeMenu),
}

/// A menu: a title and its items.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct NativeMenu {
    /// The title, which may carry a `&` mnemonic.
    pub label: String,
    /// The entries, top to bottom.
    pub items: Vec<NativeMenuItem>,
    /// The part it plays in macOS's menu bar, if any.
    pub role: Option<MenuRole>,
}

/// The part a menu plays in macOS's menu bar, which fills it with the
/// system's own items (see [`Menu::role`](crate::core::Menu::role)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MenuRole {
    /// The Window menu: macOS lists the app's windows in it, after the
    /// Minimize, Zoom and Bring All to Front items Stipple adds around the
    /// app's own. Elsewhere, a menu like any other.
    Window,
    /// The Services menu, which macOS fills with the services that apply to
    /// what's selected. Declared as a menu of the bar, it goes in the
    /// application menu, where Mac apps have it; anywhere else, it stays
    /// where it is. It has no place off macOS, where it is left out.
    Services,
    /// The Help menu: macOS adds a search field that finds the app's menu
    /// items. Elsewhere, a menu like any other.
    Help,
}

/// A whole menu bar, as the app hands it to the platform (from a
/// [`MenuBar`](crate::core::MenuBar)).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct NativeMenuBar {
    /// The application's name, for the standard items macOS adds (About,
    /// Hide, Quit).
    pub app_name: String,
    /// The menus, left to right.
    pub menus: Vec<NativeMenu>,
}

/// What came of showing a native context menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// Only the Windows and macOS backends have native popups to pick from.
#[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
pub(crate) enum MenuPopup {
    /// The platform has no native popup menus: draw one instead.
    Unsupported,
    /// The menu closed without a pick.
    Dismissed,
    /// The command with this id (as in [`NativeMenuItem::Action`]) was picked.
    Picked(u32),
}

/// The first id of a tray menu's commands (see [`NativeTray`]). Menu bar ids
/// stay below it, so one [`Event::MenuCommand`](crate::platform::Event::MenuCommand)
/// stream serves both.
pub const TRAY_ID_BASE: u32 = 0x8000;

/// The first id of the Dock menu's commands (macOS; see
/// [`App::dock_menu`](crate::App::dock_menu)): above the tray's, so one
/// [`Event::MenuCommand`](crate::platform::Event::MenuCommand) stream serves
/// all three.
pub const DOCK_ID_BASE: u32 = 0xC000;

/// A tray icon (a status item on macOS, a notification-area icon on Windows, a
/// `StatusNotifierItem` on Linux), as the app hands it to the platform (from a
/// [`Tray`](crate::core::Tray)).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct NativeTray {
    /// Shown on hover (and as the item's title where a host has no icon).
    pub tooltip: String,
    /// The icon, straight RGBA. `None` shows a plain placeholder.
    pub icon: Option<crate::render::Pixmap>,
    /// The menu shown on a right-click (on macOS, any click). Command ids
    /// start at [`TRAY_ID_BASE`] (and stay below [`DOCK_ID_BASE`]);
    /// shortcuts are ignored.
    pub menu: Vec<NativeMenuItem>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mods(shift: bool, ctrl: bool, alt: bool, meta: bool) -> Modifiers {
        Modifiers {
            shift,
            ctrl,
            alt,
            meta,
        }
    }

    #[test]
    fn command_is_ctrl_off_mac_and_cmd_on_mac() {
        let s = Shortcut::cmd('S');
        assert_eq!(s.key, KeyCode::Char('s'));
        let c = KeyCode::Char('s');
        assert!(s.matches_for(c, mods(false, true, false, false), false));
        assert!(!s.matches_for(c, mods(false, false, false, true), false));
        assert!(s.matches_for(c, mods(false, false, false, true), true));
        assert!(!s.matches_for(c, mods(false, true, false, false), true));
        // Extra modifiers don't match.
        assert!(!s.matches_for(c, mods(true, true, false, false), false));
        // Shift may deliver the upper-case keysym.
        let redo = Shortcut::cmd('z').shift();
        assert!(redo.matches_for(KeyCode::Char('Z'), mods(true, true, false, false), false));
        // A bare key.
        let f5 = Shortcut::key(KeyCode::F5);
        assert!(f5.matches_for(KeyCode::F5, Modifiers::default(), false));
        assert!(!f5.matches_for(KeyCode::F5, mods(false, true, false, false), false));
    }

    #[test]
    fn matches_and_labels_follow_the_host() {
        use crate::platform::event::with_apple_keys;
        let t = Shortcut::cmd('t');
        let c = KeyCode::Char('t');
        let (ctrl, cmd) = (Modifiers::CTRL, Modifiers::META);
        // A Mac's (or an iPad's) browser, or macOS: ⌘T, and Ctrl+T is
        // another key.
        with_apple_keys(true, || {
            assert!(t.matches(c, cmd));
            assert!(!t.matches(c, ctrl));
            assert!(t.matches(c, Modifiers::command()));
            assert_eq!(t.label(), "\u{2318}T");
            assert_eq!(Shortcut::cmd('z').shift().label(), "\u{21E7}\u{2318}Z");
            let control = Shortcut::key(c).ctrl();
            assert!(control.matches(c, ctrl));
            assert!(!control.matches(c, cmd));
        });
        // Anywhere else: Ctrl+T, and the logo key is another.
        with_apple_keys(false, || {
            assert!(t.matches(c, ctrl));
            assert!(!t.matches(c, cmd));
            assert!(t.matches(c, Modifiers::command()));
            assert_eq!(t.label(), "Ctrl+T");
            assert_eq!(Shortcut::cmd('z').shift().label(), "Ctrl+Shift+Z");
        });
    }

    #[test]
    fn labels_follow_the_platform() {
        let s = Shortcut::cmd('q').alt();
        assert_eq!(s.label_for(false), "Ctrl+Alt+Q");
        assert_eq!(s.label_for(true), "\u{2325}\u{2318}Q");
        assert_eq!(Shortcut::key(KeyCode::Delete).label_for(false), "Del");
        assert_eq!(Shortcut::key(KeyCode::F2).label_for(true), "F2");
    }
}
