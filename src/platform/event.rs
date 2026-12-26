//! Platform-neutral input and window events.
//!
//! Each backend translates its native event stream into these types so the
//! rest of Stipple never sees an X11 `XEvent`, an AppKit `NSEvent`, or a Win32
//! `WM_*` message.

use crate::geometry::{PhysicalSize, Point, ScaleFactor};

/// Opaque, process-unique identifier for a window.
///
/// The app hands these out for the windows it opens (see
/// [`App::open_window`](crate::App::open_window) and
/// [`AppHandle::open_window`](crate::core::AppHandle::open_window));
/// [`WindowId::PRIMARY`] is the window [`App::new`](crate::App::new) describes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WindowId(pub(crate) u64);

impl WindowId {
    /// The app's first window: the one [`App::new`](crate::App::new)'s view
    /// draws.
    pub const PRIMARY: WindowId = WindowId(0);
}

/// Whether a button or key is being pressed or released.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonState {
    Pressed,
    Released,
}

/// A pointer (mouse / pen / single touch) button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PointerButton {
    /// The primary button (a finger on a touch screen).
    Left,
    /// The secondary button.
    Right,
    /// The middle button, or a click of the wheel.
    Middle,
    /// The "back" side button (X11 button 8, `XBUTTON1`, AppKit button 3).
    Back,
    /// The "forward" side button (X11 button 9, `XBUTTON2`, AppKit button 4).
    Forward,
    /// Any other button, numbered as the platform numbers it.
    Other(u16),
}

/// Active keyboard modifier keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// The "logo"/Command/Super/Windows key.
    pub meta: bool,
}

impl Modifiers {
    /// No modifier held.
    pub const NONE: Modifiers = Modifiers {
        shift: false,
        ctrl: false,
        alt: false,
        meta: false,
    };
    /// Shift alone.
    pub const SHIFT: Modifiers = Modifiers {
        shift: true,
        ..Modifiers::NONE
    };
    /// Control alone.
    pub const CTRL: Modifiers = Modifiers {
        ctrl: true,
        ..Modifiers::NONE
    };
    /// Alt (Option on macOS) alone.
    pub const ALT: Modifiers = Modifiers {
        alt: true,
        ..Modifiers::NONE
    };
    /// The logo key (Command, Windows, Super) alone.
    pub const META: Modifiers = Modifiers {
        meta: true,
        ..Modifiers::NONE
    };

    /// The command modifier of the platform Stipple was built for:
    /// [`META`](Modifiers::META) (Command) on macOS and iOS,
    /// [`CTRL`](Modifiers::CTRL) elsewhere, as
    /// [`Shortcut::cmd`](crate::platform::Shortcut::cmd) expects there. A
    /// constant can't know where a web build runs, so on the web it is
    /// `CTRL` even in a browser on a Mac: [`command`](Modifiers::command)
    /// answers at run time.
    pub const COMMAND: Modifiers = if APPLE_TARGET {
        Modifiers::META
    } else {
        Modifiers::CTRL
    };

    /// The command modifier where the app runs, as
    /// [`Shortcut::cmd`](crate::platform::Shortcut::cmd) matches it:
    /// [`META`](Modifiers::META) (Command) on macOS, on iOS (a hardware
    /// keyboard's ⌘) and on the web in a browser on a Mac, iPhone or iPad;
    /// [`CTRL`](Modifiers::CTRL) elsewhere. Natively the same as
    /// [`COMMAND`](Modifiers::COMMAND).
    pub fn command() -> Modifiers {
        if apple_keys() {
            Modifiers::META
        } else {
            Modifiers::CTRL
        }
    }

    /// The modifiers held in either (also `a | b`):
    /// `Modifiers::CTRL.union(Modifiers::SHIFT)`.
    pub const fn union(self, other: Modifiers) -> Modifiers {
        Modifiers {
            shift: self.shift || other.shift,
            ctrl: self.ctrl || other.ctrl,
            alt: self.alt || other.alt,
            meta: self.meta || other.meta,
        }
    }

    /// Whether no modifier is held.
    pub const fn is_empty(self) -> bool {
        !(self.shift || self.ctrl || self.alt || self.meta)
    }
}

#[cfg(any(target_arch = "wasm32", test))]
thread_local! {
    /// What [`apple_keys`] answers where the build target doesn't settle
    /// it: on the web, whether the page's host is an Apple one
    /// (`web/stipple.js` says before the app starts); in tests, a test's
    /// choice on any host. `None`: the build target's answer.
    static APPLE_KEYS: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether the build target is an Apple system (macOS, iOS), whose keyboard
/// conventions [`apple_keys`] follows.
const APPLE_TARGET: bool = cfg!(any(target_os = "macos", target_os = "ios"));

/// Whether the keyboard follows Apple's conventions: Command (reported as
/// [`meta`](Modifiers::meta)) is the command modifier, so
/// [`Shortcut::cmd`](crate::platform::Shortcut::cmd) matches it and labels
/// read ⌘; Option moves and deletes by word; Control takes Cocoa's text
/// bindings (Ctrl+A and E to a line's ends, Ctrl+K deletes to its end…);
/// Ctrl+Y isn't redo; a lone Option doesn't reach for the menu bar. On
/// macOS and iOS (a hardware keyboard) always; on the web when the browser
/// runs on a Mac, iPhone or iPad (as the page found); elsewhere never.
pub(crate) fn apple_keys() -> bool {
    #[cfg(any(target_arch = "wasm32", test))]
    if let Some(apple) = APPLE_KEYS.with(|a| a.get()) {
        return apple;
    }
    APPLE_TARGET
}

/// Set what [`apple_keys`] answers on this thread (`None`: the build
/// target's answer): the web page's host, from `web/stipple.js`.
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn set_apple_keys(apple: Option<bool>) {
    APPLE_KEYS.with(|a| a.set(apple));
}

/// Run `f` with [`apple_keys`] answering `apple` on this thread, as on a
/// Mac's (or another host's) browser, then put the answer back.
#[cfg(test)]
pub(crate) fn with_apple_keys<R>(apple: bool, f: impl FnOnce() -> R) -> R {
    let before = APPLE_KEYS.with(|a| a.replace(Some(apple)));
    let out = f();
    set_apple_keys(before);
    out
}

impl std::ops::BitOr for Modifiers {
    type Output = Modifiers;
    fn bitor(self, other: Modifiers) -> Modifiers {
        self.union(other)
    }
}

impl std::ops::BitOrAssign for Modifiers {
    fn bitor_assign(&mut self, other: Modifiers) {
        *self = self.union(other);
    }
}

/// A platform-neutral key identity: the key's meaning under the current
/// layout (W3C UI Events' `key`). [`Event::Key`] carries it for keys that
/// aren't plain typing; [`Event::RawKey`]'s [`KeyEvent`](crate::platform::KeyEvent)
/// carries it for every key, with the physical key
/// ([`PhysicalKey`](crate::platform::PhysicalKey)) beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum KeyCode {
    Enter,
    Escape,
    Backspace,
    Tab,
    Space,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowDown,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    /// Either Alt key (Option on macOS), pressed or released on its own. A
    /// press and release with no other key in between focuses an in-window
    /// menu bar.
    Alt,
    /// The context-menu ("Menu" / "Apps") key.
    ContextMenu,
    /// Either Shift key on its own (only in [`Event::RawKey`]).
    Shift,
    /// Either Control key on its own (only in [`Event::RawKey`]).
    Control,
    /// Either logo key (Command, Windows, Super) on its own (only in
    /// [`Event::RawKey`]).
    Meta,
    /// AltGr (ISO Level 3 Shift) on its own (only in [`Event::RawKey`]).
    AltGraph,
    CapsLock,
    NumLock,
    ScrollLock,
    PrintScreen,
    Pause,
    /// Clear: the keypad's 5 with Num Lock off (X11's and Wayland's
    /// `KP_Begin`, Windows' `VK_CLEAR`, the web's `"Clear"`, Android's
    /// `KEYCODE_NUMPAD_5` without Num Lock), the keypad's other keys then
    /// being the navigation keys they are marked with. It edits nothing.
    Clear,
    /// The Play/Pause media key. With a
    /// [`MediaSession`](crate::platform::MediaSession), the media keys go to
    /// it instead, as [`MediaCommand`](crate::platform::MediaCommand)s, where
    /// the system routes them (see `docs/media-session.md`).
    MediaPlayPause,
    /// The Play media key (a remote's or a Bluetooth headset's).
    MediaPlay,
    /// The Pause media key (a remote's or a Bluetooth headset's).
    MediaPause,
    /// The Stop media key.
    MediaStop,
    /// The Next Track media key.
    MediaTrackNext,
    /// The Previous Track media key.
    MediaTrackPrevious,
    /// A printable character key, identified by its base character.
    Char(char),
    /// Anything not yet mapped, carrying the backend's raw scancode.
    Unidentified(u32),
}

/// A scroll delta: whole lines (wheel notches) or logical pixels (trackpads
/// and other precise devices), as [`unit`](ScrollDelta::unit) says. Positive
/// `dy` scrolls down (towards the end of the content), positive `dx` to the
/// right. [`in_pixels`](ScrollDelta::in_pixels) converts lines at
/// [`SCROLL_LINE_PX`] per line, as Stipple's scroll containers do.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ScrollDelta {
    pub dx: f64,
    pub dy: f64,
    /// What `dx` and `dy` count.
    pub unit: ScrollUnit,
    /// Where the gesture this delta belongs to is, where the platform says.
    pub phase: ScrollPhase,
}

/// Logical pixels per line when a wheel's lines scroll pixel content (the
/// distance one notch scrolls a Stipple scroll container).
pub const SCROLL_LINE_PX: f64 = 40.0;

impl ScrollDelta {
    /// A wheel's delta, in lines (notches; fractions from high-resolution
    /// wheels).
    pub const fn lines(dx: f64, dy: f64) -> Self {
        Self {
            dx,
            dy,
            unit: ScrollUnit::Lines,
            phase: ScrollPhase::None,
        }
    }

    /// A precise delta in logical pixels (trackpads, smooth-scrolling mice).
    pub const fn pixels(dx: f64, dy: f64) -> Self {
        Self {
            dx,
            dy,
            unit: ScrollUnit::Pixels,
            phase: ScrollPhase::None,
        }
    }

    /// This delta, part of a gesture at `phase`.
    pub const fn phase(mut self, phase: ScrollPhase) -> Self {
        self.phase = phase;
        self
    }

    /// The delta in logical pixels: a line counts [`SCROLL_LINE_PX`].
    pub fn in_pixels(&self) -> (f64, f64) {
        match self.unit {
            ScrollUnit::Pixels => (self.dx, self.dy),
            ScrollUnit::Lines => (self.dx * SCROLL_LINE_PX, self.dy * SCROLL_LINE_PX),
        }
    }
}

/// What a [`ScrollDelta`] counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ScrollUnit {
    /// Logical pixels: a trackpad or another precise device. Accumulate them
    /// to scroll by lines.
    #[default]
    Pixels,
    /// Lines: a wheel's notches (fractional for high-resolution wheels, and
    /// for precision touchpads on Windows).
    Lines,
}

/// Where a scroll is in a gesture: trackpads (on macOS, and finger scrolling
/// on Wayland) start, move and end, then may coast with momentum. Wheels, and
/// platforms that don't say, report [`None`](ScrollPhase::None).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ScrollPhase {
    /// Not part of a gesture the platform tracks (a wheel notch).
    #[default]
    None,
    /// The fingers started scrolling.
    Started,
    /// The fingers scrolled on.
    Moved,
    /// The fingers lifted (usually with no delta). Momentum may follow.
    Ended,
    /// Coasting after the fingers lifted (macOS's momentum scrolling).
    Momentum,
}

/// Where a touch is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TouchPhase {
    /// The finger went down.
    Started,
    /// The finger moved (or another finger did: backends may report every
    /// finger still down on each move).
    Moved,
    /// The finger lifted.
    Ended,
    /// The system took the touch away (a gesture of its own, an incoming call):
    /// whatever it started should be undone rather than completed.
    Cancelled,
}

/// One finger on a touch screen.
///
/// Every finger is reported, each with an `id` that stays the same from
/// [`Started`](TouchPhase::Started) until it ends. The first finger down is
/// also the pointer: backends follow each of its touch events with the
/// matching [`Event::PointerMoved`] / [`Event::PointerButton`], so widgets
/// that only know the pointer keep working on touch screens.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Touch {
    /// Identifies the finger while it's down; ids may be reused afterwards.
    pub id: u64,
    pub phase: TouchPhase,
    /// Logical pixels, window-relative.
    pub position: Point,
}

impl Touch {
    /// Finger `id` at `position` (logical pixels, window-relative), in
    /// `phase`: what a backend reports, or a test feeds
    /// [`App::touch`](crate::App::touch).
    pub fn new(id: u64, phase: TouchPhase, position: Point) -> Touch {
        Touch {
            id,
            phase,
            position,
        }
    }
}

/// An event delivered to the application for a specific window.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Event {
    /// The window should repaint. Emitted after `request_redraw` or when the
    /// system invalidates the surface.
    RedrawRequested,
    /// The drawable was resized to the given physical-pixel size.
    Resized(PhysicalSize),
    /// The DPI scale factor changed (e.g. the window moved to another monitor).
    ScaleFactorChanged(ScaleFactor),
    /// The user requested the window be closed (title-bar button, ⌘W, …).
    /// The window stays open until the app acts on it, so it can ask first.
    CloseRequested,
    /// The user asked the whole application to quit (⌘Q or the Dock's Quit on
    /// macOS, logging out on Windows and macOS). The app quits unless it
    /// cancels.
    QuitRequested,
    /// The loop was woken: from another thread (an
    /// [`AppHandle`](crate::core::AppHandle)), by a timer, or for a frame.
    Wake,
    /// The window moved, or was maximized, minimized, restored or made
    /// fullscreen: anything [`WindowInfo`](crate::platform::WindowInfo)
    /// reports other than a resize, which comes as [`Resized`](Event::Resized).
    WindowChanged,
    /// Keyboard focus entered (`true`) or left (`false`) the window.
    FocusChanged(bool),
    /// The system's light/dark mode or accent color changed. Read the new look
    /// with [`Theme::native`](crate::style::Theme::native).
    ThemeChanged,
    /// The user's languages or formatting settings (the region, the 12/24-hour
    /// clock, …) may have changed: read them again with
    /// [`preferred_languages`](crate::platform::preferred_languages) and
    /// [`locale`](crate::platform::locale).
    LocaleChanged,
    /// The app went to the background, came back, or the system is short of
    /// memory (mobile platforms). See [`Lifecycle`].
    Lifecycle(Lifecycle),
    /// The window became fully hidden (`true`: minimized, on another
    /// virtual desktop, covered, its surface gone or suspended by the
    /// compositor) or visible again (`false`). While hidden its animation
    /// frames stop, on the CPU and the GPU alike; once every window is,
    /// the frame clock stops too. Coming back, the window is drawn afresh.
    /// See `docs/gpu.md#occlusion`.
    Occluded(bool),

    /// The pointer moved to `position` (logical pixels, window-relative).
    PointerMoved { position: Point },
    /// The pointer left the window surface.
    PointerLeft,
    /// A pointer button changed state at `position`.
    PointerButton {
        button: PointerButton,
        state: ButtonState,
        position: Point,
    },
    /// A scroll/wheel gesture.
    Scroll { delta: ScrollDelta },
    /// Relative pointer motion while the pointer is locked (see
    /// [`WindowRequest::PointerLock`](crate::platform::WindowRequest::PointerLock)):
    /// how far the mouse moved, positive right and down, in roughly logical
    /// pixels (the device's own counts where the platform gives them
    /// unaccelerated). Sent instead of [`PointerMoved`](Event::PointerMoved),
    /// which stops while the pointer stays put. See `docs/pointer-events.md`.
    PointerDelta { dx: f64, dy: f64 },
    /// The system ended the pointer lock (the window lost focus, the user
    /// pressed Escape in a browser, the compositor took it back), or refused
    /// one that was pending. Not sent when the app unlocks it itself.
    PointerLockLost,
    /// A finger on a touch screen started, moved, lifted or was cancelled.
    /// Sent before the pointer events the first finger also produces.
    Touch(Touch),

    /// A key changed state.
    Key {
        code: KeyCode,
        state: ButtonState,
        modifiers: Modifiers,
    },
    /// Every key press (repeats included) and release, with its physical key,
    /// text, left/right modifiers and repeat flag. Sent before the backend's
    /// own translation of the key into [`Key`](Event::Key) / [`Text`](Event::Text),
    /// which it skips if the handler calls
    /// [`consume_key`](crate::platform::consume_key). Keys an input method or
    /// a dead-key sequence takes aren't sent. See `docs/keyboard.md`.
    RawKey(crate::platform::KeyEvent),
    /// Committed text from the keyboard or IME (already composed).
    Text(String),
    /// An input method (IME) or compose-sequence update: composition (preedit)
    /// text to show at the caret, text to commit, or text to delete around the
    /// caret. See `docs/ime.md`.
    Ime(Ime),
    /// The user picked the item with this id from the native menu bar or the
    /// tray icon's menu.
    MenuCommand(u32),
    /// The user picked an item of the system's edit menu, which the App
    /// showed over a text field's selection on a touch screen: the App
    /// applies it to the focused field. See `docs/text-editing.md`.
    EditAction(crate::platform::EditAction),
    /// The user clicked the tray icon; its menu
    /// items arrive as [`MenuCommand`](Event::MenuCommand)s instead.
    TrayActivated,
    /// The user tapped (or clicked) the notification scheduled under this id
    /// with [`schedule_notification`](crate::platform::schedule_notification),
    /// which brought the app up (launching it, where the platform can). See
    /// [`App::on_notification_tapped`](crate::App::on_notification_tapped).
    NotificationTapped(String),
    /// A URL opened the app, or was handed to it while it runs: a custom
    /// scheme's (`myapp://callback?code=…`, an OAuth redirect), a universal
    /// link or a verified App Link. See
    /// [`App::on_open_url`](crate::App::on_open_url) and `docs/os-integration.md`.
    OpenUrl(String),
    /// Another launch of the app handed itself to this, the running
    /// instance, and exited. See
    /// [`App::single_instance`](crate::App::single_instance).
    Launch(crate::platform::Launch),
    /// The user opened the app again while it runs (on macOS, clicked its
    /// Dock icon or launched it from the Finder), with whether any of its
    /// windows show. See [`App::on_reopen`](crate::App::on_reopen).
    Reopen(bool),
    /// Files to open: dropped on the app's Dock icon, or opened with the app
    /// from the Finder (macOS). See
    /// [`App::on_open_files`](crate::App::on_open_files).
    OpenFiles(Vec<std::path::PathBuf>),
    /// A purchase changed: bought, restored or pending, from
    /// [`platform::store`](crate::platform::store). See
    /// [`App::on_transaction`](crate::App::on_transaction).
    Transaction(crate::platform::Transaction),
    /// The default network changed: online or offline, another transport,
    /// metered or constrained, or another network altogether (Wi-Fi to
    /// cellular, both online: a new
    /// [`generation`](crate::platform::NetworkStatus::generation)). Sent
    /// once the network is watched, by
    /// [`App::on_network`](crate::App::on_network) or a first
    /// [`network`](crate::platform::network) call.
    Network(crate::platform::NetworkStatus),
    /// The game service's player changed: its first answer after
    /// [`GameServices::authenticate`](crate::platform::GameServices::authenticate),
    /// a sign-in, a sign-out. See
    /// [`App::on_game_player`](crate::App::on_game_player).
    GamePlayer(crate::platform::GamePlayer),
    /// A command from the system's media controls, a media key or a
    /// headset, for the app's [`MediaSession`](crate::platform::MediaSession):
    /// play, pause, skip, seek. Sent whether or not a window has the focus.
    /// See [`App::on_media_command`](crate::App::on_media_command).
    MediaCommand(crate::platform::MediaCommand),

    /// A drag from another application entered the window at `position`
    /// (logical pixels), carrying the kinds of data in `offer`. The app answers
    /// whether it would accept a drop there, and again on each
    /// [`DragOver`](Event::DragOver).
    /// See `docs/drag-and-drop.md`.
    DragEnter { position: Point, offer: DragOffer },
    /// The drag moved to `position` within the window.
    DragOver { position: Point },
    /// The drag left the window, or was cancelled, without dropping.
    DragLeave,
    /// The user dropped `data` at `position`. Ends the drag (no
    /// [`DragLeave`](Event::DragLeave) follows).
    Drop { position: Point, data: DropData },
    /// The platform's own touch gesture is lifting what is at `position` to
    /// drag it out of the app (iOS's `UIDragInteraction`, after a long
    /// press): the app answers, while handling it, with the payload of the
    /// [`drag_source`](crate::core::Element::drag_source) there (the App
    /// does it), or not at all to let the lift fail. See
    /// `docs/drag-and-drop.md`.
    DragLift { position: Point },
    /// The answer to a clipboard read the owner answers later (X11): the
    /// content (`None` when the owner refused, had none of the formats
    /// asked for, or didn't answer in time).
    Clipboard {
        kind: crate::platform::clipboard::ClipboardKind,
        content: Option<crate::platform::clipboard::ClipboardContent>,
    },

    /// The user asked to go back: Android's Back button or gesture, or iOS's
    /// swipe from the leading edge (while back is enabled). A handler
    /// that goes back (closes a menu, a dialog, a screen) says so with
    /// [`handle_back`](crate::platform::handle_back) while handling it;
    /// otherwise the system does what it does by default (on Android, the
    /// activity finishes or its task moves to the back).
    BackRequested,
    /// The back gesture's progress, on Android 14 and later and for iOS's
    /// edge swipe, while the app takes Back (see [`set_back_enabled`](crate::platform::set_back_enabled)):
    /// for an app that animates what going back will show.
    BackProgress(crate::platform::BackGesture),
    /// The system may end the process while it's in the background, and
    /// start it again later where the user left it: the handler hands over
    /// what to keep with [`save_state`](crate::platform::save_state), and
    /// gets it back from
    /// [`take_restored_state`](crate::platform::take_restored_state) on the
    /// next start. Android sends it from `onSaveInstanceState`, iOS each
    /// time the app goes to the background, the web when the page hides or
    /// unloads.
    SaveState,
    /// The user acted on a live OS control (under
    /// [`Theme::native`](crate::style::Theme::native), in a window that
    /// hosts real controls; see
    /// `Window::set_native_views`):
    /// the App runs the handler of the element it stands for.
    NativeView {
        id: u64,
        event: crate::platform::native::NativeViewEvent,
    },
    /// A gamepad connected or disconnected, or one of its buttons or axes
    /// changed (see [`gamepad`](crate::gamepad)). Only sent once
    /// gamepad support has started ([`gamepad::start`](crate::gamepad::start)).
    Gamepad(crate::platform::gamepad::GamepadEvent),
}

/// The kinds of data a drag carries, known as soon as it enters a window
/// (before the data itself, which some platforms only hand over on drop). Also
/// the filter of what a drop target accepts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct DragOffer {
    /// One or more files (or folders), as paths.
    pub files: bool,
    /// Plain text.
    pub text: bool,
    /// An in-app drag's own payload ([`DropData::Internal`]); never from
    /// another application.
    pub internal: bool,
}

impl DragOffer {
    /// Files only.
    pub const FILES: DragOffer = DragOffer {
        files: true,
        text: false,
        internal: false,
    };
    /// Text only.
    pub const TEXT: DragOffer = DragOffer {
        files: false,
        text: true,
        internal: false,
    };
    /// In-app payloads only.
    pub const INTERNAL: DragOffer = DragOffer {
        files: false,
        text: false,
        internal: true,
    };
    /// Every kind.
    pub const ANY: DragOffer = DragOffer {
        files: true,
        text: true,
        internal: true,
    };

    /// Whether a target accepting `self` takes something `offer` carries.
    pub fn accepts(self, offer: DragOffer) -> bool {
        (self.files && offer.files)
            || (self.text && offer.text)
            || (self.internal && offer.internal)
    }

    /// Whether the drag carries nothing Stipple understands.
    pub fn is_empty(self) -> bool {
        !(self.files || self.text || self.internal)
    }

    /// The kinds in either.
    pub fn union(self, other: DragOffer) -> DragOffer {
        DragOffer {
            files: self.files || other.files,
            text: self.text || other.text,
            internal: self.internal || other.internal,
        }
    }
}

/// Data dropped onto a window.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DropData {
    /// Files or folders, as local paths.
    Files(Vec<std::path::PathBuf>),
    /// Plain text.
    Text(String),
    /// The payload of a drag started inside the app (see
    /// [`Element::drag_source`](crate::core::Element::drag_source)): a string
    /// the app chose, such as an item's id.
    Internal(String),
}

impl DropData {
    /// The kind of data this is, as a one-kind [`DragOffer`].
    pub fn kind(&self) -> DragOffer {
        match self {
            DropData::Files(_) => DragOffer::FILES,
            DropData::Text(_) => DragOffer::TEXT,
            DropData::Internal(_) => DragOffer::INTERNAL,
        }
    }

    /// Whether this can be dragged out of the app to other applications:
    /// files and text can, an [`Internal`](DropData::Internal) payload can't
    /// (it means nothing outside the app).
    pub fn can_leave_app(&self) -> bool {
        !matches!(self, DropData::Internal(_))
    }
}

/// `paths` as a `text/uri-list` (RFC 2483): one percent-encoded `file://`
/// URI per line, each ending in CRLF. What X11 and Wayland drags carry files
/// as; [`parse_uri_list`] reads it back.
pub fn uri_list(paths: &[std::path::PathBuf]) -> String {
    paths.iter().map(|p| path_to_file_uri(p) + "\r\n").collect()
}

/// The `file://` URI of an absolute local path, percent-encoding every byte
/// outside RFC 3986's unreserved set and `/` (Windows paths get forward
/// slashes and a leading `/`: `file:///C:/x`).
pub fn path_to_file_uri(path: &std::path::Path) -> String {
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    };
    #[cfg(not(unix))]
    let bytes = {
        let s = path.to_string_lossy().replace('\\', "/");
        let s = if s.starts_with('/') {
            s
        } else {
            format!("/{s}")
        };
        s.into_bytes()
    };
    let mut uri = String::from("file://");
    for b in bytes {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) || (cfg!(not(unix)) && b == b':') {
            uri.push(b as char);
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

/// Parse a `text/uri-list` (RFC 2483), as X11 and Wayland drags carry files:
/// one URI per line, `#` comments skipped, `file:` URIs percent-decoded to
/// paths and other schemes skipped.
pub fn parse_uri_list(list: &str) -> Vec<std::path::PathBuf> {
    list.lines()
        .map(|l| l.trim_matches(|c: char| c.is_whitespace() || c == '\0'))
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(file_uri_to_path)
        .collect()
}

/// The path of a `file:` URI (`file:///p`, `file://localhost/p` or `file:/p`),
/// percent-decoded. `None` for other schemes and remote hosts.
pub fn file_uri_to_path(uri: &str) -> Option<std::path::PathBuf> {
    let rest = uri.strip_prefix("file:")?;
    let path = match rest.strip_prefix("//") {
        Some(after) => {
            // An authority: empty or localhost means this machine.
            let slash = after.find('/')?;
            let host = &after[..slash];
            if !(host.is_empty() || host.eq_ignore_ascii_case("localhost")) {
                return None;
            }
            &after[slash..]
        }
        None => rest,
    };
    let bytes = path.as_bytes();
    let hex = |b: Option<&u8>| b.and_then(|&b| (b as char).to_digit(16)).map(|d| d as u8);
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match (bytes[i], hex(bytes.get(i + 1)), hex(bytes.get(i + 2))) {
            (b'%', Some(h), Some(l)) => {
                out.push(h << 4 | l);
                i += 3;
            }
            (b, _, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok().map(std::path::PathBuf::from)
}

/// A `CF_HDROP` block as Windows drags carry files: a `DROPFILES` header
/// (20 bytes: the offset of the list, a point, the non-client flag and
/// "wide"), then each path in UTF-16 with a terminating NUL, then one more
/// NUL. `paths` are UTF-16 code units, without NULs.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn hdrop_bytes(paths: &[Vec<u16>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&20u32.to_le_bytes()); // pFiles
    out.extend_from_slice(&[0; 12]); // pt, fNC
    out.extend_from_slice(&1u32.to_le_bytes()); // fWide
    for unit in paths
        .iter()
        .flat_map(|p| p.iter().copied().chain([0]))
        .chain([0])
    {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

/// `text` as `CF_UNICODETEXT`: UTF-16 with a terminating NUL.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn unicode_text_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// An update from an input method (Chinese, Japanese and Korean IMEs, and dead
/// keys and compose sequences, which Stipple runs as a tiny input method on
/// X11 and Wayland).
///
/// While the user composes, the IME sends [`Preedit`](Ime::Preedit) text, which
/// the focused text field shows underlined at the caret without making it part
/// of its text; [`Commit`](Ime::Commit) replaces the preedit with final text.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Ime {
    /// The composition in progress. An empty `text` ends it. `cursor` is the
    /// byte range within `text` the IME highlights (equal ends for a plain
    /// caret); `None` hides the caret.
    Preedit {
        text: String,
        cursor: Option<(usize, usize)>,
    },
    /// Final text: clears the preedit and inserts `text` at the caret.
    Commit(String),
    /// Delete `before` bytes before the selection and `after` bytes after it
    /// (around the caret when nothing is selected; the preedit not counted),
    /// as Wayland's `text-input-v3` and Android's `deleteSurroundingText`
    /// have input methods ask. The selection stays, and stays selected: a
    /// [`Commit`](Self::Commit) that follows replaces it. To delete around
    /// the caret whatever is selected, place it first with
    /// [`SetSelection`](Self::SetSelection).
    /// The field deletes what is asked, widened to whole code points only:
    /// not to grapheme clusters, which the input method may mean to take
    /// part of (the platforms' own fields don't widen either).
    DeleteSurrounding { before: usize, after: usize },
    /// Select `anchor..caret` (byte indices into the field's text, the caret
    /// being the moving end; equal for a plain caret), as a keyboard or
    /// assistive technology asks (AT-SPI's `SetCaretOffset` / `SetSelection`).
    SetSelection { anchor: usize, caret: usize },
}

/// A change in the app's life on a mobile platform, delivered as
/// [`Event::Lifecycle`] and to [`App::on_lifecycle`](crate::App::on_lifecycle).
///
/// While in the background the app isn't on screen: the `App` stops asking
/// for animation frames and doesn't repaint until it comes back, and the
/// system may end the process without warning, so save what must survive on
/// [`Background`](Lifecycle::Background).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Lifecycle {
    /// The app left the screen (the user went home or switched apps).
    Background,
    /// The app is back on screen.
    Foreground,
    /// The system is short of memory: drop caches and anything that can be
    /// rebuilt.
    LowMemory,
}

#[cfg(test)]
mod modifier_tests {
    use super::*;

    #[test]
    fn the_command_modifier_follows_the_host() {
        assert_eq!(with_apple_keys(true, Modifiers::command), Modifiers::META);
        assert_eq!(with_apple_keys(false, Modifiers::command), Modifiers::CTRL);
        assert!(with_apple_keys(true, apple_keys));
        assert!(!with_apple_keys(false, apple_keys));
        // Without an answer from the page, the build target's: macOS and
        // iOS are Apple hosts.
        assert_eq!(
            apple_keys(),
            cfg!(any(target_os = "macos", target_os = "ios"))
        );
        assert_eq!(Modifiers::command(), Modifiers::COMMAND);
    }
}

#[cfg(test)]
mod dnd_tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn uri_lists_encode_and_round_trip() {
        let paths = vec![
            PathBuf::from("/tmp/a b.txt"),
            PathBuf::from("/tmp/h\u{e9}llo%#?.txt"),
        ];
        let list = uri_list(&paths);
        assert_eq!(
            list,
            "file:///tmp/a%20b.txt\r\nfile:///tmp/h%C3%A9llo%25%23%3F.txt\r\n"
        );
        assert_eq!(parse_uri_list(&list), paths);
        assert!(DropData::Files(paths).can_leave_app());
        assert!(DropData::Text("x".into()).can_leave_app());
        assert!(!DropData::Internal("x".into()).can_leave_app());
    }

    #[test]
    fn windows_formats_are_laid_out() {
        let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let block = hdrop_bytes(&[wide("C:\\a"), wide("D:\\\u{e9}")]);
        assert_eq!(&block[..4], &20u32.to_le_bytes());
        assert_eq!(&block[16..20], &1u32.to_le_bytes());
        let units: Vec<u16> = block[20..]
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        let mut want = wide("C:\\a");
        want.push(0);
        want.extend(wide("D:\\\u{e9}"));
        want.extend([0, 0]);
        assert_eq!(units, want);
        assert_eq!(unicode_text_bytes("h\u{e9}"), vec![b'h', 0, 0xe9, 0, 0, 0]);
    }

    #[test]
    fn uri_list_parses_file_uris() {
        let list = "# comment\r\nfile:///tmp/a%20b.txt\r\nhttp://example.com/x\r\n\
                    file://localhost/etc/hosts\nfile:/x/y\nfile://remote/z\n\0";
        assert_eq!(
            parse_uri_list(list),
            vec![
                PathBuf::from("/tmp/a b.txt"),
                PathBuf::from("/etc/hosts"),
                PathBuf::from("/x/y"),
            ]
        );
    }

    #[test]
    fn offers_filter_kinds() {
        assert!(DragOffer::ANY.accepts(DragOffer::FILES));
        assert!(!DragOffer::TEXT.accepts(DragOffer::FILES));
        assert!(
            DragOffer::FILES
                .union(DragOffer::TEXT)
                .accepts(DragOffer::TEXT)
        );
        assert!(DragOffer::default().is_empty());
        assert_eq!(DropData::Text("x".into()).kind(), DragOffer::TEXT);
    }
}
