//! A native Wayland backend implemented directly against the wire protocol.
//!
//! No `wayland-client`/`smithay` crate — just a `UnixStream` to the compositor
//! and the Wayland byte protocol (core `wl_*` plus `xdg-shell`), matching the
//! hand-authored X11 backend. It connects to `$WAYLAND_DISPLAY`, binds the
//! `wl_compositor` / `wl_shm` / `xdg_wm_base` globals, creates an `xdg_toplevel`
//! window, and presents the software [`Pixmap`] through a `wl_shm` buffer the
//! compositor maps directly.
//!
//! Scope: connection, the `xdg-shell` configure/ack handshake, shared-memory
//! presentation (window create + paint + close), and `wl_seat` input —
//! **keyboard** (decodes the compositor's `wl_keyboard.keymap`, received as an
//! fd via `recvmsg`/`SCM_RIGHTS`, by parsing the XKB_V1 text to map keycodes to
//! keysyms in each group (layout) and level, to read the key types' level maps,
//! and to find the real modifier bits the virtual ones (Alt, Super, Num Lock,
//! the level shifts) stand for in `wl_keyboard.modifiers`, whose group picks
//! the layout; no libxkbcommon; falls back to a layout-independent evdev table if none) and **pointer**
//! (motion, buttons and `axis` scrolling via `wl_pointer`, coordinates from
//! `wl_fixed`). The clipboard goes through `wl_data_device` (`wayland/clipboard.rs`).
//! GPU renderers hand their frames over as `dma-buf`s through
//! `zwp_linux_dmabuf_v1` (`wayland/dmabuf.rs`), with explicit sync where the
//! compositor has `wp_linux_drm_syncobj_v1` (`wayland/syncobj.rs`), in a
//! subsurface under decorations Stipple draws (`wayland/content.rs`).
//! The FFI footprint — `memfd_create`/`mmap`, `sendmsg`/`recvmsg` for fd
//! passing — is the reason for the module-level `allow(unsafe_code)`.
//!
//! **Verification:** the `Visual` workflow's headless-`sway` job screenshots the
//! render with `grim` and types into a field with `wtype` (whose virtual
//! keyboard exercises the keymap-decode path end to end); the evdev/xkb mappings
//! are unit-tested.

#![allow(unsafe_code)]

/// Attention requests (`xdg_activation_v1`) and the bell.
mod attention;
/// Transparent windows, and the blur behind them.
mod backdrop;
mod clipboard;
/// GPU frames in a subsurface under decorations Stipple draws.
#[cfg_attr(
    any(target_os = "fullrust", not(any(feature = "gl", feature = "vk"))),
    allow(dead_code)
)]
mod content;
/// Server-side decorations, or a title bar and borders drawn by Stipple.
mod decor;
/// Dialog and modal windows (`xdg-dialog-v1`).
mod dialog;
/// GPU frames as `dma-buf`s (`zwp_linux_dmabuf_v1`).
#[cfg_attr(
    any(target_os = "fullrust", not(any(feature = "gl", feature = "vk"))),
    allow(dead_code)
)]
mod dmabuf;
/// Fractional scales (`wp_fractional_scale_v1` and `wp_viewporter`).
mod fractional;
/// Raw key events and client-side key repeat.
mod keys;
mod owned;
mod pointer;
/// Explicit sync for GPU frames (`wp_linux_drm_syncobj_v1`).
#[cfg_attr(
    any(target_os = "fullrust", not(any(feature = "gl", feature = "vk"))),
    allow(dead_code)
)]
mod syncobj;
mod text_input;
/// Several windows: creating, destroying and configuring toplevels.
mod toplevel;
/// Whether a window shows: `suspended`, or its frame callbacks stalled.
mod visibility;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use crate::geometry::{PhysicalSize, Point, ScaleFactor, Size};
use crate::platform::ControlFlow;
use crate::platform::error::PlatformError;
use crate::platform::event::{ButtonState, Event, KeyCode, Modifiers};
use crate::platform::window::{CursorIcon, Window, WindowAttributes, fit_icon};
use crate::render::{Pixmap, Surface};
use pointer::{fixed_to_f64, pointer_button};

use core::ffi::{c_char, c_void};

// ---- libc FFI for the shared-memory buffer + fd passing ---------------------

unsafe extern "C" {
    fn memfd_create(name: *const c_char, flags: u32) -> i32;
    fn ftruncate(fd: i32, length: i64) -> i32;
    fn mmap(addr: *mut c_void, len: usize, prot: i32, flags: i32, fd: i32, off: i64)
    -> *mut c_void;
    fn munmap(addr: *mut c_void, len: usize) -> i32;
    fn close(fd: i32) -> i32;
    fn sendmsg(sockfd: i32, msg: *const Msghdr, flags: i32) -> isize;
    fn recvmsg(sockfd: i32, msg: *mut Msghdr, flags: i32) -> isize;
}
const PROT_READ: i32 = 1;
const PROT_WRITE: i32 = 2;
const MAP_SHARED: i32 = 1;
const MAP_PRIVATE: i32 = 2;
const SOL_SOCKET: i32 = 1;
const SCM_RIGHTS: i32 = 1;

// `sendmsg` scatter/gather + control-message structs (Linux x86_64 layout;
// `repr(C)` inserts the alignment padding glibc expects).
#[repr(C)]
struct Iovec {
    iov_base: *mut c_void,
    iov_len: usize,
}
#[repr(C)]
struct Msghdr {
    msg_name: *mut c_void,
    msg_namelen: u32,
    msg_iov: *mut Iovec,
    msg_iovlen: usize,
    msg_control: *mut c_void,
    msg_controllen: usize,
    msg_flags: i32,
}
#[repr(C)]
struct Cmsghdr {
    cmsg_len: usize,
    cmsg_level: i32,
    cmsg_type: i32,
}

/// Send `bytes` over `sock` with a single file descriptor attached as an
/// `SCM_RIGHTS` control message (one `sendmsg`).
fn sendmsg_fd(sock: i32, bytes: &[u8], fd: i32) -> io::Result<()> {
    // Control buffer: CMSG_SPACE(sizeof(int)) = align8(sizeof(cmsghdr)) + align8(4).
    let mut control = [0u8; 24];
    let cmsg = control.as_mut_ptr() as *mut Cmsghdr;
    unsafe {
        (*cmsg).cmsg_len = 20; // CMSG_LEN(4) = 16 + 4
        (*cmsg).cmsg_level = SOL_SOCKET;
        (*cmsg).cmsg_type = SCM_RIGHTS;
        // CMSG_DATA sits after the aligned header (offset 16).
        let data = control.as_mut_ptr().add(16) as *mut i32;
        data.write_unaligned(fd);
    }
    let mut iov = Iovec {
        iov_base: bytes.as_ptr() as *mut c_void,
        iov_len: bytes.len(),
    };
    let msg = Msghdr {
        msg_name: std::ptr::null_mut(),
        msg_namelen: 0,
        msg_iov: &mut iov,
        msg_iovlen: 1,
        msg_control: control.as_mut_ptr() as *mut c_void,
        msg_controllen: control.len(),
        msg_flags: 0,
    };
    let n = unsafe { sendmsg(sock, &msg, 0) };
    if n < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

// ---- Wayland object ids + opcodes -------------------------------------------

const WL_DISPLAY: u32 = 1;

// Request opcodes (client → server).
const WL_DISPLAY_GET_REGISTRY: u16 = 1;
const WL_DISPLAY_SYNC: u16 = 0;
const WL_REGISTRY_BIND: u16 = 0;
const WL_SHM_CREATE_POOL: u16 = 0;
const WL_SHM_POOL_CREATE_BUFFER: u16 = 0;
const WL_SURFACE_ATTACH: u16 = 1;
const WL_SURFACE_DAMAGE: u16 = 2;
const WL_SURFACE_COMMIT: u16 = 6;
const WL_SURFACE_SET_BUFFER_SCALE: u16 = 8;
const WL_SURFACE_ENTER: u16 = 0;
const WL_OUTPUT_SCALE: u16 = 3;
const WL_SEAT_GET_KEYBOARD: u16 = 1;
const XDG_WM_BASE_PONG: u16 = 3;
const XDG_SURFACE_ACK_CONFIGURE: u16 = 4;
const XDG_TOPLEVEL_SET_TITLE: u16 = 2;
const XDG_TOPLEVEL_SET_MAX_SIZE: u16 = 7;
const XDG_TOPLEVEL_SET_MIN_SIZE: u16 = 8;
const XDG_TOPLEVEL_SET_MAXIMIZED: u16 = 9;
const XDG_TOPLEVEL_UNSET_MAXIMIZED: u16 = 10;
const XDG_TOPLEVEL_SET_FULLSCREEN: u16 = 11;
const XDG_TOPLEVEL_UNSET_FULLSCREEN: u16 = 12;
// cursor-shape-v1: `wp_cursor_shape_manager_v1.get_pointer` and
// `wp_cursor_shape_device_v1.set_shape`.
const CURSOR_SHAPE_GET_POINTER: u16 = 1;
const CURSOR_SHAPE_SET_SHAPE: u16 = 1;
// xdg-toplevel-icon-v1: the manager's `create_icon` / `set_icon` and the
// icon's `add_buffer`.
const TOPLEVEL_ICON_CREATE_ICON: u16 = 1;
const TOPLEVEL_ICON_SET_ICON: u16 = 2;
const TOPLEVEL_ICON_ADD_BUFFER: u16 = 2;

// Event opcodes (server → client) for the objects we track.
const WL_DISPLAY_ERROR: u16 = 0;

/// Describe a `wl_display.error` event (object id, code, message), for the
/// error a protocol violation ends the connection with.
fn display_error(args: &[u8]) -> String {
    let word = |i: usize| {
        args.get(i..i + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .unwrap_or(0)
    };
    let len = word(8) as usize;
    let message = args
        .get(12..12 + len.saturating_sub(1))
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    format!("object {} code {}: {message}", word(0), word(4))
}
const WL_REGISTRY_GLOBAL: u16 = 0;
const WL_CALLBACK_DONE: u16 = 0;
const XDG_WM_BASE_PING: u16 = 0;
const XDG_SURFACE_CONFIGURE: u16 = 0;
const XDG_TOPLEVEL_CONFIGURE: u16 = 0;
const XDG_TOPLEVEL_CLOSE: u16 = 1;
const WL_SEAT_CAPABILITIES: u16 = 0;
const WL_SEAT_CAP_POINTER: u32 = 1;
const WL_SEAT_CAP_KEYBOARD: u32 = 2;
const WL_SEAT_GET_POINTER: u16 = 0;
const WL_KEYBOARD_KEYMAP: u16 = 0;
const WL_KEYBOARD_KEY: u16 = 3;
const WL_KEYBOARD_MODIFIERS: u16 = 4;
const WL_KEYBOARD_LEAVE: u16 = 2;
const WL_KEYBOARD_REPEAT_INFO: u16 = 5;
const WL_POINTER_ENTER: u16 = 0;
const WL_POINTER_MOTION: u16 = 2;
const WL_POINTER_BUTTON: u16 = 3;
const WL_POINTER_AXIS: u16 = 4;
/// Since `wl_seat` v5: a wheel's notch count, sent before its `axis` event.
const WL_POINTER_AXIS_DISCRETE: u16 = 8;
/// The highest `wl_seat` version we speak. v5 adds `axis_discrete`; v4's
/// `repeat_info` drives client-side key repeat; the other events (`frame`,
/// `axis_source`, `axis_stop`, `name`) are ignored. v8 would replace
/// `axis_discrete` with `axis_value120`.
const WL_SEAT_VERSION: u32 = 5;

// `wl_shm` pixel format: 32-bit little-endian XRGB → bytes `[B, G, R, X]`.
const WL_SHM_FORMAT_XRGB8888: u32 = 1;
// The same with premultiplied alpha → bytes `[B, G, R, A]`.
const WL_SHM_FORMAT_ARGB8888: u32 = 0;

/// The largest icon we hand the compositor (it scales down from there).
const MAX_ICON: u32 = 256;

/// The `wp_cursor_shape_device_v1.shape` value for each [`CursorIcon`].
fn cursor_shape(icon: CursorIcon) -> u32 {
    match icon {
        CursorIcon::Default => 1,
        CursorIcon::Pointer => 4,
        CursorIcon::Crosshair => 8,
        CursorIcon::Text => 9,
        CursorIcon::Move => 13,
        CursorIcon::NotAllowed => 15,
        CursorIcon::Grab => 16,
        CursorIcon::Grabbing => 17,
        CursorIcon::EwResize => 26,
        CursorIcon::NsResize => 27,
        CursorIcon::NeswResize => 28,
        CursorIcon::NwseResize => 29,
        // Hidden through `wl_pointer.set_cursor` instead (see `apply_cursor`).
        CursorIcon::Hidden => 1,
    }
}

/// An icon as a square `wl_shm` ARGB8888 image (premultiplied `[B, G, R, A]`),
/// centered on a transparent square if it isn't one: xdg-toplevel-icon needs
/// square buffers. Returns the side length and the bytes.
fn icon_argb(icon: &Pixmap) -> (u32, Vec<u8>) {
    let icon = fit_icon(icon, MAX_ICON);
    let size = icon.size();
    let side = size.width.max(size.height).max(1);
    let (ox, oy) = ((side - size.width) / 2, (side - size.height) / 2);
    let mut out = vec![0u8; (side * side * 4) as usize];
    for y in 0..size.height {
        for x in 0..size.width {
            let [r, g, b, a] = icon.pixel(x, y).unwrap_or_default();
            let pre = |c: u8| ((c as u32 * a as u32 + 127) / 255) as u8;
            let o = (((y + oy) * side + x + ox) * 4) as usize;
            out[o..o + 4].copy_from_slice(&[pre(b), pre(g), pre(r), a]);
        }
    }
    (side, out)
}

/// Whether a Wayland compositor is reachable (cheap check of `$WAYLAND_DISPLAY`).
pub(crate) fn available() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
}

fn dbg(args: std::fmt::Arguments<'_>) {
    if std::env::var_os("STIPPLE_WAYLAND_DEBUG").is_some() {
        eprintln!("stipple wayland: {args}");
    }
}

fn os(e: io::Error) -> PlatformError {
    PlatformError::Os(e.to_string())
}

/// Translate a Linux evdev key code + press/release into a Stipple event.
///
/// Editing/navigation keys have layout-independent evdev codes, so they map
/// directly. Printable keys use a best-effort US-QWERTY table for [`Event::Text`]
/// (full layout handling needs the compositor's xkb keymap, preferred when it
/// was received); Shift upper-cases letters, and with Ctrl/logo held a printable
/// key becomes a [`KeyCode::Char`] shortcut, as on X11.
fn evdev_to_event(code: u32, pressed: bool, modifiers: Modifiers) -> Option<Event> {
    let state = if pressed {
        ButtonState::Pressed
    } else {
        ButtonState::Released
    };
    // Editing / navigation keys (Linux input-event-codes.h).
    let key = match code {
        15 => Some(KeyCode::Tab),
        28 | 96 => Some(KeyCode::Enter), // Enter, KP-Enter
        14 => Some(KeyCode::Backspace),
        111 => Some(KeyCode::Delete),
        105 => Some(KeyCode::ArrowLeft),
        106 => Some(KeyCode::ArrowRight),
        103 => Some(KeyCode::ArrowUp),
        108 => Some(KeyCode::ArrowDown),
        102 => Some(KeyCode::Home),
        107 => Some(KeyCode::End),
        104 => Some(KeyCode::PageUp),
        109 => Some(KeyCode::PageDown),
        110 => Some(KeyCode::Insert),
        1 => Some(KeyCode::Escape),
        59..=68 => Some(FUNCTION_KEYS[(code - 59) as usize]), // F1 … F10
        87 => Some(KeyCode::F11),
        88 => Some(KeyCode::F12),
        56 => Some(KeyCode::Alt), // KEY_LEFTALT (right Alt is often AltGr)
        127 => Some(KeyCode::ContextMenu), // KEY_COMPOSE, the Menu key
        163 => Some(KeyCode::MediaTrackNext), // KEY_NEXTSONG
        164 => Some(KeyCode::MediaPlayPause), // KEY_PLAYPAUSE
        165 => Some(KeyCode::MediaTrackPrevious), // KEY_PREVIOUSSONG
        166 => Some(KeyCode::MediaStop), // KEY_STOPCD
        200 => Some(KeyCode::MediaPlay), // KEY_PLAYCD
        201 => Some(KeyCode::MediaPause), // KEY_PAUSECD
        _ => None,
    };
    if let Some(code) = key {
        return Some(Event::Key {
            code,
            state,
            modifiers,
        });
    }
    // Printable keys (US QWERTY).
    let ch = match code {
        16..=25 => Some(b"qwertyuiop"[(code - 16) as usize]),
        30..=38 => Some(b"asdfghjkl"[(code - 30) as usize]),
        44..=50 => Some(b"zxcvbnm"[(code - 44) as usize]),
        2..=10 => Some(b"123456789"[(code - 2) as usize]),
        11 => Some(b'0'),
        57 => Some(b' '),
        _ => None,
    };
    let c = ch? as char;
    let c = if modifiers.shift {
        c.to_ascii_uppercase()
    } else {
        c
    };
    char_event(c, state, modifiers)
}

/// F1 … F12, indexed from F1.
const FUNCTION_KEYS: [KeyCode; 12] = [
    KeyCode::F1,
    KeyCode::F2,
    KeyCode::F3,
    KeyCode::F4,
    KeyCode::F5,
    KeyCode::F6,
    KeyCode::F7,
    KeyCode::F8,
    KeyCode::F9,
    KeyCode::F10,
    KeyCode::F11,
    KeyCode::F12,
];

/// The keypad's keys by evdev code, for when no keymap came: with Num Lock
/// on (`num_lock`), the digit or the decimal point each types; off, the
/// navigation key it is marked with (KEY_KP9 is PageUp, KEY_KP5 Clear), as
/// xkb's keypad type has them. Shift picks the other one, as there.
fn evdev_keypad_event(
    code: u32,
    pressed: bool,
    modifiers: Modifiers,
    num_lock: bool,
) -> Option<Event> {
    let (digit, nav) = match code {
        71 => ('7', KeyCode::Home),
        72 => ('8', KeyCode::ArrowUp),
        73 => ('9', KeyCode::PageUp),
        75 => ('4', KeyCode::ArrowLeft),
        76 => ('5', KeyCode::Clear),
        77 => ('6', KeyCode::ArrowRight),
        79 => ('1', KeyCode::End),
        80 => ('2', KeyCode::ArrowDown),
        81 => ('3', KeyCode::PageDown),
        82 => ('0', KeyCode::Insert),
        83 => ('.', KeyCode::Delete),
        _ => return None,
    };
    let state = if pressed {
        ButtonState::Pressed
    } else {
        ButtonState::Released
    };
    if num_lock != modifiers.shift {
        return char_event(digit, state, modifiers);
    }
    Some(Event::Key {
        code: nav,
        state,
        modifiers,
    })
}

/// The event for a printable character: a [`KeyCode::Char`] shortcut while
/// Ctrl, Alt or the logo key is held (press and release), otherwise
/// [`Event::Text`] on press only. AltGr is another modifier, so it still types.
fn char_event(c: char, state: ButtonState, modifiers: Modifiers) -> Option<Event> {
    if modifiers.ctrl || modifiers.meta || modifiers.alt {
        return Some(Event::Key {
            code: KeyCode::Char(c),
            state,
            modifiers,
        });
    }
    (state == ButtonState::Pressed).then(|| Event::Text(c.to_string()))
}

// ---- xkb keymap (text format) -----------------------------------------------

/// `wl_keyboard.modifiers` bits for xkb's fixed real modifiers (Shift, Lock,
/// Control); Alt and the logo key are whichever of Mod1…Mod5 the keymap binds
/// them to.
const XKB_SHIFT: u32 = 1 << 0;
const XKB_LOCK: u32 = 1 << 1;
const XKB_CONTROL: u32 = 1 << 2;
/// The usual bindings, used when the keymap doesn't say: Alt on Mod1, the logo
/// key on Mod4.
const XKB_MOD1: u32 = 1 << 3;
const XKB_MOD4: u32 = 1 << 6;
/// Num Lock's usual binding: Mod2.
pub(super) const XKB_MOD2: u32 = 1 << 4;
/// AltGr's usual binding (`ISO_Level3_Shift`): Mod5.
const XKB_MOD5: u32 = 1 << 7;

/// The most groups and levels of a key that are kept, more than any layout
/// has: a keymap naming a larger one (`symbols[Group99]`) doesn't make the
/// parser allocate for it.
const XKB_MAX_GROUPS: usize = 32;
const XKB_MAX_LEVELS: usize = 8;

/// A key's symbols in one group (layout), by level, and the group's type.
#[derive(Clone, Debug, Default)]
struct XkbGroup {
    /// The keysym names at levels 1, 2, 3… (`None` for `NoSymbol`); empty
    /// for a group the key leaves out.
    levels: Vec<Option<String>>,
    /// The type the keymap names for the group (`FOUR_LEVEL_SEMIALPHABETIC`),
    /// if it does; else xkb's automatic one goes by the symbols.
    kind: Option<String>,
}

impl XkbGroup {
    /// The keysym name at level `level` (0 for level 1), if the group has
    /// one there.
    fn at(&self, level: usize) -> Option<&str> {
        self.levels.get(level).and_then(Option::as_deref)
    }

    /// Whether the group's levels are the keypad's: a navigation keysym and
    /// a digit (`KP_Home`, `KP_7`), Num Lock choosing between them, as xkb's
    /// `KEYPAD` types do.
    fn keypad(&self) -> bool {
        match &self.kind {
            Some(kind) => kind.contains("KEYPAD"),
            None => [0, 1]
                .iter()
                .any(|&l| self.at(l).is_some_and(|s| s.starts_with("KP_"))),
        }
    }

    /// Whether Caps Lock inverts Shift at levels 1 and 2 (`low`) or at the
    /// levels above them: by the group's type, as xkb's `ALPHABETIC` types
    /// (at every level) and `SEMIALPHABETIC` ones (at levels 1 and 2 only)
    /// have it, or, for a group the keymap gives no type, by the one xkb
    /// gives it: a lowercase letter and a capital at levels 1 and 2 are
    /// `ALPHABETIC`, and on a group of four levels, another pair at 3 and 4
    /// makes it `FOUR_LEVEL_ALPHABETIC`, else `FOUR_LEVEL_SEMIALPHABETIC`.
    fn caps(&self, low: bool) -> bool {
        match &self.kind {
            Some(kind) if kind.contains("SEMIALPHABETIC") => low,
            Some(kind) => kind.contains("ALPHABETIC"),
            None => self.cased(0) && (low || (self.levels.len() <= 4 && self.cased(2))),
        }
    }

    /// Whether levels `level` and the one after it are a lowercase letter
    /// and its capital.
    fn cased(&self, level: usize) -> bool {
        self.at(level)
            .is_some_and(|s| letter_case(s) == Some(false))
            && self
                .at(level + 1)
                .is_some_and(|s| letter_case(s) == Some(true))
    }

    /// The name of the group's type: the one the keymap names, else the one
    /// xkb gives a group by its symbols: `ONE_LEVEL`, `TWO_LEVEL`,
    /// `ALPHABETIC` for a lowercase letter and its capital, `KEYPAD` for
    /// the keypad's two levels, and for three or four levels `FOUR_LEVEL`,
    /// `FOUR_LEVEL_ALPHABETIC` or `FOUR_LEVEL_SEMIALPHABETIC` (two letter
    /// pairs, or only the first) or `FOUR_LEVEL_KEYPAD`. `None` for a group
    /// of more levels that names none, which xkb gives no automatic type.
    fn type_name(&self) -> Option<&str> {
        if let Some(kind) = self.kind.as_deref() {
            return Some(kind);
        }
        let keypad = [0, 1]
            .iter()
            .any(|&l| self.at(l).is_some_and(|s| s.starts_with("KP_")));
        Some(match self.levels.len() {
            0 | 1 => "ONE_LEVEL",
            2 if self.cased(0) => "ALPHABETIC",
            2 if keypad => "KEYPAD",
            2 => "TWO_LEVEL",
            3 | 4 if self.cased(0) && self.cased(2) => "FOUR_LEVEL_ALPHABETIC",
            3 | 4 if self.cased(0) => "FOUR_LEVEL_SEMIALPHABETIC",
            3 | 4 if keypad => "FOUR_LEVEL_KEYPAD",
            3 | 4 => "FOUR_LEVEL",
            _ => return None,
        })
    }
}

/// Where the keyboard's group goes on a key that doesn't have it, as the
/// key says: around the key's groups (xkb's default, `groupsWrap`), to the
/// last of them (`groupsClamp`), or to a given one (`groupsRedirect=
/// Group1`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum GroupRange {
    #[default]
    Wrap,
    Clamp,
    /// The group, from 0.
    Redirect(usize),
}

/// A key's symbols and types in each of its groups.
#[derive(Clone, Debug, Default)]
struct XkbKey {
    /// Groups 1, 2…
    groups: Vec<XkbGroup>,
    range: GroupRange,
}

impl XkbKey {
    /// The key's group when the keyboard's effective group is `group` (from
    /// 0): that one if the key has it, else the one the key's range gives,
    /// a redirect to a group the key hasn't giving its first, as xkb does.
    fn group(&self, group: u32) -> Option<&XkbGroup> {
        let count = self.groups.len();
        let group = group as usize;
        let index = if group < count {
            group
        } else {
            match self.range {
                GroupRange::Wrap => group % count.max(1),
                GroupRange::Clamp => count.saturating_sub(1),
                GroupRange::Redirect(to) if to < count => to,
                GroupRange::Redirect(_) => 0,
            }
        };
        self.groups.get(index)
    }
}

/// A key type from the keymap's `xkb_types` section: the modifiers it looks
/// at and the level each combination of them selects.
#[derive(Clone, Debug, Default)]
struct XkbType {
    /// The modifier bits the type looks at (`modifiers= Shift+LevelThree`).
    mask: u32,
    /// Its `map[…]= N` entries in the keymap's order: the modifier bits and
    /// the level (from 0) they select. An entry naming a virtual modifier
    /// bound to no real one isn't here: xkb leaves it inactive.
    map: Vec<(u32, usize)>,
}

impl XkbType {
    /// The level (from 0) modifier state `mask` selects: the first entry for
    /// exactly the type's modifiers held, else level 1. (`preserve[…]` says
    /// which modifiers a level leaves unconsumed, which doesn't change it.)
    fn level(&self, mask: u32) -> usize {
        let held = mask & self.mask;
        self.map
            .iter()
            .find(|&&(mods, _)| mods == held)
            .map_or(0, |&(_, level)| level)
    }
}

/// The character keysym name `name` types, if it types one.
fn keysym_char(name: &str) -> Option<char> {
    crate::platform::compose::keysym_to_char(keysym_value(name)?)
}

/// Whether keysym name `name` is a letter with a case: `Some(true)` for a
/// capital, `Some(false)` for a lowercase one.
fn letter_case(name: &str) -> Option<bool> {
    let c = keysym_char(name)?;
    if c.is_uppercase() {
        Some(true)
    } else if c.is_lowercase() {
        Some(false)
    } else {
        None
    }
}

/// What we read from the compositor's XKB_V1 keymap.
#[derive(Debug)]
struct XkbKeymap {
    /// xkb keycode (evdev + 8) → the key's symbols in each group.
    keys: HashMap<u32, XkbKey>,
    /// The key types the keymap defines, by name.
    types: HashMap<String, XkbType>,
    /// The modifier bits that mean Alt and the logo (Super) key.
    alt_mask: u32,
    meta_mask: u32,
    /// The modifier bit Num Lock locks.
    num_mask: u32,
    /// The modifier bits that select level 3 (AltGr, `ISO_Level3_Shift`)
    /// and level 5 (`ISO_Level5_Shift`; 0 when the keymap has none).
    level3_mask: u32,
    level5_mask: u32,
    /// Whether the keycodes are evdev codes plus 8, as a real keyboard's
    /// are (the keymap names its keys the way xkb's `evdev` keycodes do).
    /// Virtual keyboards such as `wtype`'s number their own keys
    /// (`<K1> = 9`, …) in the order they first type them, so the codes say
    /// nothing about where a key is.
    evdev_keycodes: bool,
}

impl XkbKeymap {
    /// The keysym name for `keycode` under the given modifier state, in the
    /// key's group for the keyboard's effective group `group` (from 0, as
    /// `wl_keyboard.modifiers` gives it), at the level the group's type
    /// selects. A type the keymap defines selects by its own map. One it
    /// doesn't define selects as xkb's standard types do: AltGr (level 3)
    /// and Level 5 select the key's levels 3 and 4, 5 and 6, or 7 and 8
    /// when it has them, and Shift the second of the two. Caps Lock inverts
    /// Shift on letters as the key's type says (on a `SEMIALPHABETIC` key,
    /// as German's Q is with its @ at level 3, only at levels 1 and 2). On
    /// the keypad, whose level 1 is a navigation key (`KP_Home`) and level
    /// 2 a digit (`KP_7`), Num Lock selects level 2 and Shift with it level
    /// 1 again, as xkb's `KEYPAD` type does. A level the key leaves empty
    /// gives the one the modifiers select without Shift and Caps Lock (the
    /// first of its pair), else level 1.
    fn sym(&self, keycode: u32, mask: u32, group: u32) -> Option<&str> {
        let key = self.keys.get(&keycode)?.group(group)?;
        let base = key.at(0)?;
        let keypad = key.keypad();
        // Named keys (Tab → ISO_Left_Tab, …) stay themselves: Shift is
        // reported through the modifiers instead.
        if !keypad && keysym_name_to_key(base).is_some() {
            return Some(base);
        }
        if let Some(kind) = key.type_name().and_then(|name| self.types.get(name)) {
            let unshifted = kind.level(mask & !(XKB_SHIFT | XKB_LOCK));
            return key
                .at(kind.level(mask))
                .or_else(|| key.at(unshifted))
                .or(Some(base));
        }
        let held = |bits: u32| bits != 0 && mask & bits != 0;
        // Which pair of levels: a level the key's type has no room for
        // leaves its modifier out, as a two-level key ignores AltGr.
        let width = key.levels.len();
        let mut pair = 0;
        if width > 2 && held(self.level3_mask) {
            pair += 1;
        }
        if width > 4 && held(self.level5_mask) {
            pair += 2;
        }
        let mut shift = mask & XKB_SHIFT != 0;
        if pair == 0 && keypad && mask & self.num_mask != 0 {
            shift = !shift;
        }
        if mask & XKB_LOCK != 0 && key.caps(pair == 0) {
            shift = !shift;
        }
        let first = 2 * pair;
        let level = first + usize::from(shift);
        key.at(level).or_else(|| key.at(first)).or(Some(base))
    }

    /// The keysym name for `keycode` in group `group` with Shift and the
    /// locks applied as held, but not AltGr, Level 5, Control, Alt or the
    /// logo key: the key's identity, as a raw key's `logical` and
    /// `text_ignoring_modifiers` give it.
    fn logical_sym(&self, keycode: u32, mask: u32, group: u32) -> Option<&str> {
        let ignored =
            self.level3_mask | self.level5_mask | XKB_CONTROL | self.alt_mask | self.meta_mask;
        self.sym(keycode, mask & !ignored, group)
    }

    /// For a shortcut on a letter that isn't Latin in group `group` (`С`
    /// under Russian): the key's identity ([`logical_sym`](Self::logical_sym))
    /// in the first group where it's a Latin letter (`C`), as GTK and
    /// browsers match shortcuts. `None` when the letter is Latin, the key
    /// isn't a letter, or no group has a Latin one there.
    fn latin_sym(&self, keycode: u32, mask: u32, group: u32) -> Option<&str> {
        let own = self.logical_sym(keycode, mask, group)?;
        if !keysym_char(own).is_some_and(|c| c.is_alphabetic() && !c.is_ascii()) {
            return None;
        }
        let groups = self.keys.get(&keycode)?.groups.len() as u32;
        (0..groups)
            .filter_map(|g| self.logical_sym(keycode, mask, g))
            .find(|s| keysym_char(s).is_some_and(|c| c.is_ascii_alphabetic()))
    }
}

/// Translate a `wl_keyboard.modifiers` state (depressed | latched | locked)
/// into [`Modifiers`].
fn wl_modifiers(mask: u32, keymap: Option<&XkbKeymap>) -> Modifiers {
    let (alt, meta) = keymap.map_or((XKB_MOD1, XKB_MOD4), |k| (k.alt_mask, k.meta_mask));
    Modifiers {
        shift: mask & XKB_SHIFT != 0,
        ctrl: mask & XKB_CONTROL != 0,
        alt: mask & alt != 0,
        meta: mask & meta != 0,
    }
}

/// The substring of `s` between the first `a` and the next `b`.
fn between(s: &str, a: char, b: char) -> Option<&str> {
    let start = s.find(a)? + 1;
    let end = s[start..].find(b)? + start;
    Some(&s[start..end])
}

/// A keysym name as the rest of the backend expects it. Keymaps written by
/// tools like `wtype` name keysyms by value (`0x61`, `0xff09`, `0x100263a`)
/// rather than by name; those become the name (`Tab`), the character (`a`) or
/// the `UXXXX` form, which [`keysym_name_to_event`] understands.
fn keysym_canonical_name(sym: &str) -> String {
    let Some(value) = sym
        .strip_prefix("0x")
        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
    else {
        return sym.to_string();
    };
    let named = match value {
        0xff09 => "Tab",
        0xfe20 => "ISO_Left_Tab",
        0xff0d => "Return",
        0xff8d => "KP_Enter",
        0xff08 => "BackSpace",
        0xffff => "Delete",
        0xff51 => "Left",
        0xff52 => "Up",
        0xff53 => "Right",
        0xff54 => "Down",
        0xff50 => "Home",
        0xff57 => "End",
        0xff55 => "Prior",
        0xff56 => "Next",
        0xff63 => "Insert",
        0xff1b => "Escape",
        0xff95 => "KP_Home",
        0xff96 => "KP_Left",
        0xff97 => "KP_Up",
        0xff98 => "KP_Right",
        0xff99 => "KP_Down",
        0xff9a => "KP_Prior",
        0xff9b => "KP_Next",
        0xff9c => "KP_End",
        0xff9d => "KP_Begin",
        0xff9e => "KP_Insert",
        0xff9f => "KP_Delete",
        0xffb0..=0xffb9 => return format!("KP_{}", value - 0xffb0),
        0x20 => "space",
        0xffbe..=0xffc9 => return format!("F{}", value - 0xffbe + 1),
        // Latin-1 keysyms are the code point; 0x01000000 + cp is Unicode.
        0x21..=0x7e | 0xa0..=0xff => {
            return char::from_u32(value).map_or_else(|| sym.to_string(), String::from);
        }
        0x0100_0000..=0x0110_ffff => return format!("U{:04X}", value - 0x0100_0000),
        _ => return sym.to_string(),
    };
    named.to_string()
}

/// The rest of line `t` after the word `word` and the blanks after it, if
/// `t` starts with them.
fn keyword<'a>(t: &'a str, word: &str) -> Option<&'a str> {
    let rest = t.strip_prefix(word)?;
    rest.starts_with(char::is_whitespace)
        .then(|| rest.trim_start())
}

/// `s` cut at each `sep` that isn't inside brackets, parentheses, braces or
/// quotes.
fn split_outside(s: &str, sep: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut quoted, mut start) = (0i32, false, 0);
    for (i, c) in s.char_indices() {
        match c {
            '"' => quoted = !quoted,
            _ if quoted => {}
            '[' | '(' | '{' => depth += 1,
            ']' | ')' | '}' => depth -= 1,
            _ if c == sep && depth == 0 => {
                parts.push(&s[start..i]);
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&s[start..]);
    parts
}

/// A field's name and its subscript: `symbols[Group2]` gives `symbols` and
/// `Group2`.
fn subscripted(field: &str) -> (&str, Option<&str>) {
    match field.split_once('[') {
        Some((name, rest)) => (name.trim(), rest.split(']').next()),
        None => (field.trim(), None),
    }
}

/// The index (from 0) of a numbered name such as `Group2` or `Level3`
/// (`prefix` and the number, or the number alone), if the number is 1 to
/// `max`.
fn numbered(s: &str, prefix: &str, max: usize) -> Option<usize> {
    let s = s.trim();
    let digits = match s.get(..prefix.len()) {
        Some(head) if head.eq_ignore_ascii_case(prefix) => &s[prefix.len()..],
        _ => s,
    };
    let n: usize = digits.trim().parse().ok()?;
    n.checked_sub(1).filter(|&index| index < max)
}

/// The bits of a real modifier's name (`Shift`, `Lock`, `Control`, `Mod1`
/// to `Mod5`), and `all` for all of them.
fn real_mod(name: &str) -> Option<u32> {
    let bit = match name.to_ascii_lowercase().as_str() {
        "shift" => 0,
        "lock" => 1,
        "control" | "ctrl" => 2,
        "mod1" => 3,
        "mod2" => 4,
        "mod3" => 5,
        "mod4" => 6,
        "mod5" => 7,
        "all" => return Some(0xff),
        _ => return None,
    };
    Some(1 << bit)
}

/// The real modifier bits modifier expression `expr` names
/// (`Shift+Lock+LevelThree`, `none`), the virtual ones' bits from `vmods`;
/// `None` when it names modifiers but they're bound to none.
fn mod_mask(expr: &str, vmods: &HashMap<String, u32>) -> Option<u32> {
    let mut mask = 0;
    let mut named = false;
    for name in expr.split('+').map(str::trim) {
        if name.is_empty() || name.eq_ignore_ascii_case("none") {
            continue;
        }
        named = true;
        mask |= real_mod(name)
            .or_else(|| vmods.get(name).copied())
            .unwrap_or(0);
    }
    (mask != 0 || !named).then_some(mask)
}

/// The real modifier bits a `virtual_modifiers Name= …` value gives: a
/// number (`0x80`) or real modifiers' names (`Mod5`).
fn mod_value(value: &str) -> u32 {
    let value = value.trim();
    let number = match value.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => value.parse().ok(),
    };
    number
        .or_else(|| mod_mask(value, &HashMap::new()))
        .unwrap_or(0)
        & 0xff
}

/// The keysym names in a symbols list (`[ q, Q, at ]`), by level: `None`
/// for `NoSymbol` and for a level of several keysyms (`{ a, b }`), which
/// types no single one.
fn levels(list: &str) -> Vec<Option<String>> {
    let Some(inner) = list
        .trim()
        .strip_prefix('[')
        .and_then(|l| l.strip_suffix(']'))
    else {
        return Vec::new();
    };
    split_outside(inner, ',')
        .into_iter()
        .map(str::trim)
        .take(XKB_MAX_LEVELS)
        .map(|s| Some(s).filter(|s| !s.is_empty() && *s != "NoSymbol" && !s.starts_with('{')))
        .map(|s| s.map(keysym_canonical_name))
        .collect()
}

/// Puts `value` at `index` of `list`, growing it as needed.
fn put<T: Default>(list: &mut Vec<T>, index: usize, value: T) {
    if list.len() <= index {
        list.resize_with(index + 1, T::default);
    }
    list[index] = value;
}

/// A `key <NAME> { … }` block's body: each group's symbols
/// (`symbols[Group2]= [ … ]`, or bare `[ … ]` lists, group after group) and
/// type (`type[Group2]= "…"`, with `type= "…"` for every group that names
/// none), where a group the key hasn't goes (`groupsClamp`,
/// `groupsRedirect= Group1`, else around), and the virtual modifiers the key
/// binds itself (`virtualMods= NumLock`).
fn parse_key(body: &str) -> (XkbKey, Vec<String>) {
    let mut symbols: Vec<Option<Vec<Option<String>>>> = Vec::new();
    let mut types: Vec<Option<String>> = Vec::new();
    let mut every_type = None;
    let mut range = GroupRange::Wrap;
    let mut vmods = Vec::new();
    // The groups any field names (`actions[Group2]` too): the key has them.
    let mut count = 0;
    for item in split_outside(body, ',') {
        let item = item.trim();
        // The next group without symbols, for a list that names none.
        let next = symbols
            .iter()
            .position(Option::is_none)
            .unwrap_or(symbols.len());
        if item.starts_with('[') {
            // A bare list of actions (`[ SetMods(…) ]`) isn't symbols.
            if !item.contains('(') && next < XKB_MAX_GROUPS {
                put(&mut symbols, next, Some(levels(item)));
                count = count.max(next + 1);
            }
            continue;
        }
        let (field, value) = item
            .split_once('=')
            .map_or((item, ""), |(f, v)| (f, v.trim()));
        let (field, sub) = subscripted(field);
        let group = match sub {
            Some(sub) => numbered(sub, "group", XKB_MAX_GROUPS),
            None => Some(next).filter(|&g| g < XKB_MAX_GROUPS),
        };
        match field.to_ascii_lowercase().as_str() {
            "symbols" => {
                if let Some(g) = group {
                    put(&mut symbols, g, Some(levels(value)));
                    count = count.max(g + 1);
                }
            }
            "actions" => {
                if let Some(g) = group.filter(|_| sub.is_some()) {
                    count = count.max(g + 1);
                }
            }
            "type" => {
                let name = between(value, '"', '"').map(str::to_string);
                match (sub, group) {
                    (None, _) => every_type = name,
                    (Some(_), Some(g)) => {
                        put(&mut types, g, name);
                        count = count.max(g + 1);
                    }
                    (Some(_), None) => {}
                }
            }
            "groupswrap" | "wrapgroups" => range = GroupRange::Wrap,
            "groupsclamp" | "clampgroups" => range = GroupRange::Clamp,
            "groupsredirect" | "redirectgroups" => {
                range = GroupRange::Redirect(numbered(value, "group", XKB_MAX_GROUPS).unwrap_or(0));
            }
            "virtualmods" | "vmods" | "virtualmodifiers" => {
                vmods = value
                    .split('+')
                    .map(str::trim)
                    .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case("none"))
                    .map(str::to_string)
                    .collect();
            }
            _ => {}
        }
    }
    let groups = (0..count)
        .map(|g| XkbGroup {
            levels: symbols
                .get_mut(g)
                .and_then(Option::take)
                .unwrap_or_default(),
            kind: types
                .get_mut(g)
                .and_then(Option::take)
                .or_else(|| every_type.clone()),
        })
        .collect();
    (XkbKey { groups, range }, vmods)
}

/// A key type as the keymap writes it, before its virtual modifiers are
/// bound.
#[derive(Debug, Default)]
struct TypeDef {
    /// What `modifiers= …` names.
    modifiers: String,
    /// The `map[…]= N` entries: what each names, and the level from 0.
    map: Vec<(String, usize)>,
}

/// A `type "NAME" { … }` block's body: its modifiers and `map[…]= N`
/// entries. `preserve[…]` and `level_name[…]` don't change the level.
fn parse_type(body: &str) -> TypeDef {
    let mut modifiers = String::new();
    let mut map = Vec::new();
    for statement in split_outside(body, ';') {
        let Some((field, value)) = statement.split_once('=') else {
            continue;
        };
        let (field, sub) = subscripted(field);
        if field.eq_ignore_ascii_case("modifiers") {
            modifiers = value.trim().to_string();
        } else if field.eq_ignore_ascii_case("map")
            && let Some(sub) = sub
            && let Some(level) = numbered(value, "level", XKB_MAX_LEVELS)
        {
            map.push((sub.trim().to_string(), level));
        }
    }
    TypeDef { modifiers, map }
}

/// How an interpret's modifiers match a key's modifier-map bits.
#[derive(Clone, Copy, Debug)]
enum Match {
    NoneOf,
    AnyOfOrNone,
    AnyOf,
    AllOf,
    Exactly,
}

/// A compat section's `interpret`, as far as binding virtual modifiers
/// goes.
#[derive(Clone, Debug)]
struct Interpret {
    /// The keysym it's for; `None` for `Any`.
    sym: Option<String>,
    /// How it matches a key's modifier-map bits, and the bits it matches
    /// (`AnyOf(all)`).
    matching: Match,
    mods: u32,
    /// The virtual modifier it binds (`virtualModifier= NumLock`).
    vmod: Option<String>,
    /// Whether it looks at a key's first level only (`useModMapMods=level1`).
    level_one: bool,
}

/// The interprets xkb's standard compat section binds virtual modifiers
/// with, for a keymap whose own compat section has none (`include
/// "complete"`, or no section): the keysym, the virtual modifier, and
/// whether only a key's first level binds it.
const STANDARD_INTERPRETS: &[(&str, &str, bool)] = &[
    ("Num_Lock", "NumLock", false),
    ("Alt_L", "Alt", false),
    ("Alt_R", "Alt", false),
    ("Meta_L", "Meta", false),
    ("Meta_R", "Meta", false),
    ("Super_L", "Super", false),
    ("Super_R", "Super", false),
    ("Hyper_L", "Hyper", false),
    ("Hyper_R", "Hyper", false),
    ("Scroll_Lock", "ScrollLock", false),
    ("ISO_Level3_Shift", "LevelThree", true),
    ("ISO_Level3_Latch", "LevelThree", true),
    ("ISO_Level3_Lock", "LevelThree", true),
    ("ISO_Level5_Shift", "LevelFive", true),
    ("ISO_Level5_Latch", "LevelFive", true),
    ("ISO_Level5_Lock", "LevelFive", true),
];

impl Interpret {
    /// An `interpret HEADER { BODY };` block: the header is the keysym and
    /// the predicate (`Num_Lock+AnyOf(all)`; none means `AnyOfOrNone(all)`,
    /// `Any` `AnyOf(all)`, and bare modifiers `Exactly` them).
    fn parse(header: &str, body: &str) -> Self {
        let (sym, predicate) = header.split_once('+').unwrap_or((header, ""));
        let sym = sym.trim();
        let predicate = predicate.trim();
        let (matching, mods) = match predicate.split_once('(') {
            _ if predicate.is_empty() => (Match::AnyOfOrNone, 0xff),
            _ if predicate.eq_ignore_ascii_case("any") => (Match::AnyOf, 0xff),
            Some((name, args)) => {
                let matching = match name.trim().to_ascii_lowercase().as_str() {
                    "noneof" => Match::NoneOf,
                    "anyofornone" => Match::AnyOfOrNone,
                    "anyof" => Match::AnyOf,
                    "allof" => Match::AllOf,
                    _ => Match::Exactly,
                };
                (matching, mod_value(args.trim_end_matches(')')))
            }
            None => (Match::Exactly, mod_value(predicate)),
        };
        let mut vmod = None;
        let mut level_one = false;
        for statement in split_outside(body, ';') {
            let Some((field, value)) = statement.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match field.trim().to_ascii_lowercase().as_str() {
                "virtualmodifier" | "virtualmod" => vmod = Some(value.to_string()),
                "usemodmapmods" | "usemodmap" => {
                    level_one = value.eq_ignore_ascii_case("level1")
                        || value.eq_ignore_ascii_case("levelone");
                }
                _ => {}
            }
        }
        Interpret {
            sym: (!sym.eq_ignore_ascii_case("any")).then(|| keysym_canonical_name(sym)),
            matching,
            mods,
            vmod,
            level_one,
        }
    }

    /// Whether it applies to keysym `sym` on a key whose modifier-map bits
    /// are `mods`.
    fn matches(&self, sym: &str, mods: u32) -> bool {
        if self.sym.as_deref().is_some_and(|own| own != sym) {
            return false;
        }
        let want = self.mods;
        match self.matching {
            Match::NoneOf => want & mods == 0,
            Match::AnyOfOrNone => mods == 0 || want & mods != 0,
            Match::AnyOf => want & mods != 0,
            Match::AllOf => want & mods == want,
            Match::Exactly => want == mods,
        }
    }
}

/// The real modifier bits each virtual modifier stands for, as xkb binds
/// them: a key in the modifier map (`modifier_map Mod2 { <NMLK> };`) gives
/// its bits to the virtual modifiers it binds, which are those it names
/// itself (`virtualMods= NumLock`), else the ones the first interpret
/// matching each of its keysyms names (`interpret Num_Lock+AnyOf(all) {
/// virtualModifier= NumLock; … };`; with `useModMapMods=level1`, only at
/// the key's first level). A keymap whose compat section has no such
/// interprets gets xkb's standard ones.
fn bind_vmods(
    keys: &HashMap<&str, XkbKey>,
    key_vmods: &HashMap<&str, Vec<String>>,
    mod_maps: &[(u32, Vec<&str>)],
    interprets: &[Interpret],
) -> HashMap<String, u32> {
    let standard: Vec<Interpret>;
    let interprets = if interprets.iter().any(|i| i.vmod.is_some()) {
        interprets
    } else {
        standard = STANDARD_INTERPRETS
            .iter()
            .map(|&(sym, vmod, level_one)| Interpret {
                sym: Some(sym.to_string()),
                matching: Match::AnyOf,
                mods: 0xff,
                vmod: Some(vmod.to_string()),
                level_one,
            })
            .collect();
        &standard
    };
    // Each member's bits: a key by name (`<NMLK>`), or a keysym.
    let mut members: HashMap<&str, u32> = HashMap::new();
    for (bit, list) in mod_maps {
        for &member in list {
            *members.entry(member).or_default() |= bit;
        }
    }
    let mut bound: HashMap<String, u32> = HashMap::new();
    for (&member, &mods) in &members {
        let name = member.strip_prefix('<').and_then(|m| m.strip_suffix('>'));
        if let Some(own) = name.and_then(|n| key_vmods.get(n)) {
            for vmod in own {
                *bound.entry(vmod.clone()).or_default() |= mods;
            }
            continue;
        }
        // The member's keysyms, with whether each is at the key's first
        // level and in its first group; a keysym member is at both.
        let mut syms = Vec::new();
        match name {
            Some(name) => {
                for (g, group) in keys
                    .get(name)
                    .into_iter()
                    .flat_map(|k| k.groups.iter().enumerate())
                {
                    for (l, sym) in group.levels.iter().enumerate() {
                        if let Some(sym) = sym {
                            syms.push((sym.as_str(), l == 0, g == 0 && l == 0));
                        }
                    }
                }
            }
            None => syms.push((member, true, true)),
        }
        for (sym, first_level, first) in syms {
            let found = interprets.iter().find(|i| {
                let seen = if i.level_one && !first_level { 0 } else { mods };
                i.matches(sym, seen)
            });
            if let Some(Interpret {
                vmod: Some(vmod),
                level_one,
                ..
            }) = found
                && (first || !level_one)
            {
                *bound.entry(vmod.clone()).or_default() |= mods;
            }
        }
    }
    bound
}

/// A block of the keymap's text: a key's symbols (`key <NAME> { … };`), a
/// key type (`type "NAME" { … };`) or a compat interpret
/// (`interpret Num_Lock+AnyOf(all) { … };`), by what it names.
#[derive(Clone, Copy, Debug)]
enum Block<'a> {
    Key(&'a str),
    Type(&'a str),
    /// The keysym and the predicate: `Num_Lock+AnyOf(all)`.
    Interpret(&'a str),
}

impl<'a> Block<'a> {
    /// The block line `t` opens, if it opens one.
    fn opened_by(t: &'a str) -> Option<Self> {
        if let Some(rest) = keyword(t, "key") {
            let rest = rest.strip_prefix('<')?;
            Some(Block::Key(&rest[..rest.find('>')?]))
        } else if let Some(rest) = keyword(t, "type").filter(|r| r.starts_with('"')) {
            between(rest, '"', '"').map(Block::Type)
        } else {
            let rest = keyword(t, "interpret")?;
            Some(Block::Interpret(
                rest.split('{').next().unwrap_or(rest).trim(),
            ))
        }
    }
}

/// A block being read: what it is, its text so far, and how many of its
/// braces are open.
#[derive(Debug)]
struct OpenBlock<'a> {
    block: Block<'a>,
    text: String,
    depth: i32,
}

impl OpenBlock<'_> {
    /// Adds line `t`; whether the block ends with it.
    fn feed(&mut self, t: &str) -> bool {
        self.text.push_str(t);
        self.text.push('\n');
        let mut quoted = false;
        for c in t.chars() {
            match c {
                '"' => quoted = !quoted,
                '{' if !quoted => self.depth += 1,
                '}' if !quoted => self.depth -= 1,
                _ => {}
            }
        }
        self.depth <= 0 && self.text.contains('{')
    }

    /// The text between the block's outer braces.
    fn body(&self) -> &str {
        let start = self.text.find('{').map_or(0, |i| i + 1);
        let end = self
            .text
            .rfind('}')
            .filter(|&end| end >= start)
            .unwrap_or(self.text.len());
        &self.text[start..end]
    }
}

/// Parse an XKB_V1 keymap. We read the keycodes (`<NAME> = N;`); each key's
/// symbols at every level of every group, its groups' types and where a
/// group it hasn't goes ([`parse_key`]); the key types the keymap defines
/// (`type "NAME" { … };`); and which real modifiers the virtual ones stand
/// for ([`bind_vmods`], from the modifier map, the compat section's
/// interprets and any `virtual_modifiers Name= …` values), which gives the
/// modifier bits of Alt, Super, Num Lock and the level 3 and level 5
/// shifts, and the bits each type's map means. Alt, Super, Num Lock and
/// AltGr bound to none take their usual bits: Mod1, Mod4, Mod2 and Mod5.
fn parse_xkb(text: &str) -> XkbKeymap {
    let mut codes: HashMap<&str, u32> = HashMap::new();
    let mut syms: HashMap<&str, XkbKey> = HashMap::new();
    // The virtual modifiers a key binds itself, by key.
    let mut key_vmods: HashMap<&str, Vec<String>> = HashMap::new();
    // Each type as written, by name.
    let mut type_defs: Vec<(&str, TypeDef)> = Vec::new();
    let mut interprets: Vec<Interpret> = Vec::new();
    // `virtual_modifiers Name= …` values.
    let mut declared: HashMap<String, u32> = HashMap::new();
    // (modifier bits, members: `<KEY>` names or keysym names)
    let mut mod_maps: Vec<(u32, Vec<&str>)> = Vec::new();
    let mut open: Option<OpenBlock> = None;
    for line in text.lines() {
        let t = line.trim();
        if open.is_none() {
            open = Block::opened_by(t).map(|block| OpenBlock {
                block,
                text: String::new(),
                depth: 0,
            });
        }
        if let Some(reading) = &mut open {
            if reading.feed(t) {
                let body = reading.body();
                match reading.block {
                    Block::Key(name) => {
                        let (key, vmods) = parse_key(body);
                        if key
                            .groups
                            .iter()
                            .any(|g| g.levels.iter().any(Option::is_some))
                        {
                            syms.insert(name, key);
                        }
                        if !vmods.is_empty() {
                            key_vmods.insert(name, vmods);
                        }
                    }
                    Block::Type(name) => type_defs.push((name, parse_type(body))),
                    Block::Interpret(header) => interprets.push(Interpret::parse(header, body)),
                }
                open = None;
            }
            continue;
        }
        if let Some(rest) = keyword(t, "modifier_map") {
            // modifier_map Mod1 { <LALT>, <META> };
            let modifier = rest.split_whitespace().next().unwrap_or("");
            if let (Some(bits), Some(members)) = (real_mod(modifier), between(t, '{', '}')) {
                let members = members.split(',').map(str::trim);
                mod_maps.push((bits, members.filter(|m| !m.is_empty()).collect()));
            }
        } else if let Some(rest) = keyword(t, "virtual_modifiers") {
            // virtual_modifiers NumLock,Alt,LevelThree= Mod5;
            for declaration in rest.trim_end_matches(';').split(',') {
                if let Some((name, value)) = declaration.split_once('=') {
                    declared.insert(name.trim().to_string(), mod_value(value));
                }
            }
        } else if t.starts_with('<') && t.contains('=') {
            // <NAME> = N;
            if let Some(name) = between(t, '<', '>')
                && let Some(eq) = t.find('=')
            {
                let num: String = t[eq + 1..].chars().filter(|c| c.is_ascii_digit()).collect();
                if let Ok(code) = num.parse::<u32>() {
                    codes.insert(name, code);
                }
            }
        }
    }
    let mut vmods = bind_vmods(&syms, &key_vmods, &mod_maps, &interprets);
    vmods.extend(declared);
    for (name, usual) in [
        ("Alt", XKB_MOD1),
        ("Super", XKB_MOD4),
        ("NumLock", XKB_MOD2),
        ("LevelThree", XKB_MOD5),
    ] {
        let bits = vmods.entry(name.to_string()).or_default();
        if *bits == 0 {
            *bits = usual;
        }
    }
    let types = type_defs
        .into_iter()
        .map(|(name, def)| {
            let mask = mod_mask(&def.modifiers, &vmods).unwrap_or(0);
            let map = def
                .map
                .iter()
                .filter_map(|(mods, level)| Some((mod_mask(mods, &vmods)? & mask, *level)))
                .collect();
            (name.to_string(), XkbType { mask, map })
        })
        .collect();
    // Keys every PC keyboard has, at their evdev codes plus 8.
    let evdev_keycodes = [
        ("ESC", 9),
        ("AE01", 10),
        ("TAB", 23),
        ("AC01", 38),
        ("SPCE", 65),
    ]
    .iter()
    .any(|(name, code)| codes.get(name) == Some(code));
    let keys = codes
        .into_iter()
        .filter_map(|(name, code)| syms.get(name).map(|s| (code, s.clone())))
        .collect();
    let bound = |name: &str| vmods.get(name).copied().unwrap_or(0);
    XkbKeymap {
        keys,
        types,
        alt_mask: bound("Alt") | bound("Meta"),
        meta_mask: bound("Super"),
        num_mask: bound("NumLock"),
        level3_mask: bound("LevelThree"),
        level5_mask: bound("LevelFive"),
        evdev_keycodes,
    }
}

/// The named key an xkb keysym name stands for, if it isn't printable.
fn keysym_name_to_key(name: &str) -> Option<KeyCode> {
    Some(match name {
        "Tab" | "ISO_Left_Tab" => KeyCode::Tab,
        "Return" | "KP_Enter" => KeyCode::Enter,
        "BackSpace" => KeyCode::Backspace,
        "Delete" => KeyCode::Delete,
        "Left" => KeyCode::ArrowLeft,
        "Right" => KeyCode::ArrowRight,
        "Up" => KeyCode::ArrowUp,
        "Down" => KeyCode::ArrowDown,
        "Home" => KeyCode::Home,
        "End" => KeyCode::End,
        "Prior" | "Page_Up" => KeyCode::PageUp,
        "Next" | "Page_Down" => KeyCode::PageDown,
        "Insert" => KeyCode::Insert,
        // The keypad's keys as Num Lock off gives them: the main block's.
        "KP_Left" => KeyCode::ArrowLeft,
        "KP_Right" => KeyCode::ArrowRight,
        "KP_Up" => KeyCode::ArrowUp,
        "KP_Down" => KeyCode::ArrowDown,
        "KP_Home" => KeyCode::Home,
        "KP_End" => KeyCode::End,
        "KP_Prior" | "KP_Page_Up" => KeyCode::PageUp,
        "KP_Next" | "KP_Page_Down" => KeyCode::PageDown,
        "KP_Insert" => KeyCode::Insert,
        "KP_Delete" => KeyCode::Delete,
        "KP_Begin" => KeyCode::Clear,
        "KP_Tab" => KeyCode::Tab,
        "Escape" => KeyCode::Escape,
        "F1" => KeyCode::F1,
        "F2" => KeyCode::F2,
        "F3" => KeyCode::F3,
        "F4" => KeyCode::F4,
        "F5" => KeyCode::F5,
        "F6" => KeyCode::F6,
        "F7" => KeyCode::F7,
        "F8" => KeyCode::F8,
        "F9" => KeyCode::F9,
        "F10" => KeyCode::F10,
        "F11" => KeyCode::F11,
        "F12" => KeyCode::F12,
        "Alt_L" | "Alt_R" | "Meta_L" | "Meta_R" => KeyCode::Alt,
        "Menu" => KeyCode::ContextMenu,
        "XF86AudioPlay" => KeyCode::MediaPlayPause,
        "XF86AudioPause" => KeyCode::MediaPause,
        "XF86AudioStop" => KeyCode::MediaStop,
        "XF86AudioNext" => KeyCode::MediaTrackNext,
        "XF86AudioPrev" => KeyCode::MediaTrackPrevious,
        _ => return None,
    })
}

/// Translate an xkb keysym name into a Stipple event (editing/navigation keys →
/// [`Event::Key`], printable keysyms → [`Event::Text`] on press, or a
/// [`KeyCode::Char`] shortcut with Ctrl/logo held).
fn keysym_name_to_event(name: &str, pressed: bool, modifiers: Modifiers) -> Option<Event> {
    let state = if pressed {
        ButtonState::Pressed
    } else {
        ButtonState::Released
    };
    if let Some(code) = keysym_name_to_key(name) {
        return Some(Event::Key {
            code,
            state,
            modifiers,
        });
    }
    // Printable: a one-character keysym name is the character itself; other
    // names (`space`, `eacute`, `Cyrillic_a`, `UXXXX`, …) go through the
    // keysym table.
    let ch = crate::platform::compose::keysym_to_char(keysym_value(name)?);
    char_event(ch?, state, modifiers)
}

/// The keysym value of a keysym name as [`XkbKeymap::sym`] gives it: a
/// one-character name is that character's keysym, anything else a name from
/// the keysym table (`dead_acute`, `eacute`, `UXXXX`, …) or a key that types
/// nothing (`F5`, `Left`, `Shift_L`).
fn keysym_value(name: &str) -> Option<u32> {
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if (c as u32) < 0x100 => Some(c as u32),
        (Some(c), None) => Some(0x0100_0000 + c as u32),
        _ => crate::platform::compose::keysym_from_name(name)
            .or_else(|| crate::platform::key::keysym_named(name)),
    }
}

/// Map a keymap `fd` of `size` bytes (the `wl_keyboard.keymap` payload) and
/// parse it. Closes the fd; returns `None` on failure.
fn read_keymap(fd: i32, size: usize) -> Option<XkbKeymap> {
    if size == 0 {
        unsafe { close(fd) };
        return None;
    }
    let addr = unsafe { mmap(std::ptr::null_mut(), size, PROT_READ, MAP_PRIVATE, fd, 0) };
    unsafe { close(fd) }; // the mapping outlives the fd
    if addr as isize == -1 {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(addr as *const u8, size) };
    let text = String::from_utf8_lossy(bytes).into_owned();
    let map = parse_xkb(&text);
    unsafe { munmap(addr, size) };
    Some(map)
}

// ---- Wire connection --------------------------------------------------------

/// The compositor connection plus the client-side object-id allocator.
struct WlConn {
    stream: UnixStream,
    next_id: u32,
    /// File descriptors received with messages (the `wl_keyboard.keymap` fd, a
    /// `wl_data_source.send` fd), in arrival order, taken by the handler of the
    /// message that carries each.
    fds: VecDeque<i32>,
    /// Messages read while a paste waited on its pipe, for the event loop.
    queue: VecDeque<(u32, u16, Vec<u8>)>,
    clip: clipboard::Clipboard,
    /// Buffer pixels per surface unit: the scale of the output we're on.
    buffer_scale: u32,
    /// The `wp_cursor_shape_device_v1` for our pointer, when the compositor
    /// supports cursor-shape-v1.
    cursor_device: Option<u32>,
    /// The serial of the pointer's last `enter`, which `set_shape` must quote.
    enter_serial: Option<u32>,
    /// The cursor the app asked for, re-applied on each `enter`.
    cursor: CursorIcon,
    /// The seat's `zwp_text_input_v3`, when the compositor offers it.
    text_input: text_input::TextInput,
    /// The seat's `wl_pointer`, once it has one (to hide the cursor).
    pointer: Option<u32>,
    /// The decorations of the window in use (see `toplevel::use_decor`),
    /// and the other windows'.
    decor: decor::Decor,
    decors: Vec<decor::Decor>,
    /// Activation (attention) requests and the bell.
    attention: attention::Attention,
    /// `xdg_wm_dialog_v1`, and the owned windows' `xdg_dialog_v1`s.
    dialogs: dialog::Dialogs,
    /// The pointer lock's globals and, while locked, objects.
    lock: pointer::Lock,
    /// `zwp_linux_dmabuf_v1`: the formats, and the GPU frames' buffers.
    dmabuf: dmabuf::Dmabuf,
    /// `wp_linux_drm_syncobj_v1`: the GPU frames' timelines.
    syncobj: syncobj::Syncobj,
    /// The windows' outstanding frame callbacks.
    frames: visibility::Callbacks,
    /// Fractional scales: the globals, and each surface's objects.
    fractional: fractional::Fractional,
    /// Transparent windows and blur.
    backdrop: backdrop::Backdrop,
}

impl WlConn {
    /// Connect to the compositor socket named by `$WAYLAND_DISPLAY` (relative
    /// names resolve under `$XDG_RUNTIME_DIR`).
    fn connect() -> Result<Self, PlatformError> {
        let disp = std::env::var_os("WAYLAND_DISPLAY")
            .ok_or_else(|| PlatformError::Os("WAYLAND_DISPLAY not set".into()))?;
        let path = std::path::PathBuf::from(&disp);
        let full = if path.is_absolute() {
            path
        } else {
            let dir = std::env::var_os("XDG_RUNTIME_DIR")
                .ok_or_else(|| PlatformError::Os("XDG_RUNTIME_DIR not set".into()))?;
            std::path::Path::new(&dir).join(path)
        };
        let stream = UnixStream::connect(&full).map_err(os)?;
        Ok(Self::over(stream))
    }

    /// A connection over `stream`, nothing bound yet.
    fn over(stream: UnixStream) -> Self {
        Self {
            stream,
            next_id: 2,
            fds: VecDeque::new(),
            queue: VecDeque::new(),
            clip: clipboard::Clipboard::default(),
            buffer_scale: 1,
            cursor_device: None,
            enter_serial: None,
            cursor: CursorIcon::Default,
            pointer: None,
            text_input: text_input::TextInput::default(),
            decor: decor::Decor::default(),
            decors: Vec::new(),
            attention: attention::Attention::default(),
            dialogs: dialog::Dialogs::default(),
            lock: pointer::Lock::default(),
            dmabuf: dmabuf::Dmabuf::default(),
            syncobj: syncobj::Syncobj::default(),
            frames: visibility::Callbacks::default(),
            fractional: fractional::Fractional::default(),
            backdrop: backdrop::Backdrop::default(),
        }
    }

    /// Show the current cursor shape, if the compositor supports
    /// cursor-shape-v1 and the pointer has entered our surface.
    fn apply_cursor(&mut self) {
        if let (Some(device), Some(serial)) = (self.cursor_device, self.enter_serial) {
            let mut a = Vec::new();
            arg_u32(&mut a, serial);
            if (self.cursor == CursorIcon::Hidden || self.lock.hides_cursor())
                && self.decor.cursor().is_none()
                && let Some(pointer) = self.pointer
            {
                // `wl_pointer.set_cursor` with no surface hides it (and a
                // shape shows it again). Without cursor-shape-v1 there'd be
                // no shape to bring it back, so it isn't hidden then.
                arg_u32(&mut a, 0); // surface
                arg_u32(&mut a, 0); // hotspot x
                arg_u32(&mut a, 0); // hotspot y
                let _ = self.send(pointer, pointer::WL_POINTER_SET_CURSOR, &a);
            } else {
                // Over the decorations Stipple draws, their cursor (a resize
                // arrow over the margin).
                let shape = self.decor.cursor().unwrap_or(self.cursor);
                arg_u32(&mut a, cursor_shape(shape));
                let _ = self.send(device, CURSOR_SHAPE_SET_SHAPE, &a);
            }
            let _ = self.stream.flush();
        }
    }

    /// Lock the pointer to `surface` (`true`): `zwp_pointer_constraints_v1`
    /// holds it still and hides the cursor, `zwp_relative_pointer_v1`
    /// reports its motion. Or release it. Returns whether the pointer is
    /// (being) locked or released as asked: not without the compositor's
    /// support or a pointer.
    fn set_pointer_lock(&mut self, surface: u32, on: bool) -> bool {
        if let Some((locked, relative, _)) = self.lock.active.take() {
            let _ = self.send(locked, pointer::LOCKED_POINTER_DESTROY, &[]);
            let _ = self.send(relative, pointer::RELATIVE_POINTER_DESTROY, &[]);
        }
        let ok = !on || self.lock_pointer(surface);
        self.apply_cursor();
        let _ = self.stream.flush();
        ok
    }

    fn lock_pointer(&mut self, surface: u32) -> bool {
        let (Some(constraints), Some(manager), Some(ptr)) = (
            self.lock.constraints,
            self.lock.relative_manager,
            self.pointer,
        ) else {
            return false;
        };
        let locked = self.new_id();
        let args = pointer::lock_pointer_args(locked, surface, ptr);
        if self
            .send(constraints, pointer::CONSTRAINTS_LOCK_POINTER, &args)
            .is_err()
        {
            return false;
        }
        let relative = self.new_id();
        let args = pointer::relative_pointer_args(relative, ptr);
        let _ = self.send(manager, pointer::RELATIVE_GET_RELATIVE_POINTER, &args);
        self.lock.active = Some((locked, relative, surface));
        dbg(format_args!(
            "pointer lock: locked={locked} relative={relative} surface={surface}"
        ));
        true
    }

    /// Allocate the next client object id.
    fn new_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Send a request `(object, opcode, args)`; `args` is the already-encoded
    /// argument block (a multiple of 4 bytes).
    fn send(&mut self, object: u32, opcode: u16, args: &[u8]) -> io::Result<()> {
        let size = (8 + args.len()) as u32;
        let mut msg = Vec::with_capacity(size as usize);
        msg.extend_from_slice(&object.to_le_bytes());
        msg.extend_from_slice(&((size << 16) | opcode as u32).to_le_bytes());
        msg.extend_from_slice(args);
        self.stream.write_all(&msg)
    }

    /// Send a request carrying a file descriptor via an `SCM_RIGHTS` control
    /// message (used by `wl_shm.create_pool`).
    fn send_with_fd(&mut self, object: u32, opcode: u16, args: &[u8], fd: i32) -> io::Result<()> {
        let size = (8 + args.len()) as u32;
        let mut msg = Vec::with_capacity(size as usize);
        msg.extend_from_slice(&object.to_le_bytes());
        msg.extend_from_slice(&((size << 16) | opcode as u32).to_le_bytes());
        msg.extend_from_slice(args);
        sendmsg_fd(self.stream.as_raw_fd(), &msg, fd)
    }

    /// Fill `buf` exactly via `recvmsg`, queueing any `SCM_RIGHTS` file
    /// descriptors that arrive with it in `self.fds`. Used instead of
    /// `read_exact` so the `wl_keyboard.keymap` fd isn't silently dropped.
    fn recv_exact(&mut self, buf: &mut [u8]) -> io::Result<()> {
        let sock = self.stream.as_raw_fd();
        let mut got = 0;
        while got < buf.len() {
            let mut iov = Iovec {
                iov_base: buf[got..].as_mut_ptr() as *mut c_void,
                iov_len: buf.len() - got,
            };
            let mut control = [0u8; 32];
            let mut msg = Msghdr {
                msg_name: std::ptr::null_mut(),
                msg_namelen: 0,
                msg_iov: &mut iov,
                msg_iovlen: 1,
                msg_control: control.as_mut_ptr() as *mut c_void,
                msg_controllen: control.len(),
                msg_flags: 0,
            };
            let n = unsafe { recvmsg(sock, &mut msg, 0) };
            if n <= 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "wayland socket closed",
                ));
            }
            got += n as usize;
            // Collect the SCM_RIGHTS fds if the kernel attached any.
            if msg.msg_controllen >= core::mem::size_of::<Cmsghdr>() {
                let cmsg = control.as_ptr() as *const Cmsghdr;
                let (len, level, ty) =
                    unsafe { ((*cmsg).cmsg_len, (*cmsg).cmsg_level, (*cmsg).cmsg_type) };
                if level == SOL_SOCKET && ty == SCM_RIGHTS {
                    let count = (len.min(msg.msg_controllen).saturating_sub(16)) / 4;
                    for i in 0..count {
                        let fd = unsafe {
                            (control.as_ptr().add(16 + i * 4) as *const i32).read_unaligned()
                        };
                        self.fds.push_back(fd);
                    }
                }
            }
        }
        Ok(())
    }

    /// Read exactly one message: returns `(object, opcode, args)`. Any attached
    /// fd lands in `self.fds`.
    fn recv(&mut self) -> io::Result<(u32, u16, Vec<u8>)> {
        let mut header = [0u8; 8];
        self.recv_exact(&mut header)?;
        let object = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let word = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
        let size = (word >> 16) as usize;
        let opcode = (word & 0xffff) as u16;
        let mut args = vec![0u8; size.saturating_sub(8)];
        self.recv_exact(&mut args)?;
        Ok((object, opcode, args))
    }
}

// ---- Argument encoding helpers ----------------------------------------------

/// Append a 32-bit argument (int / uint / object / new_id).
fn arg_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}

/// Append a string argument: length (incl NUL) + bytes + NUL, padded to 4.
fn arg_str(buf: &mut Vec<u8>, s: &str) {
    let len = s.len() + 1; // include the trailing NUL
    arg_u32(buf, len as u32);
    buf.extend_from_slice(s.as_bytes());
    buf.push(0);
    while !buf.len().is_multiple_of(4) {
        buf.push(0);
    }
}

/// Deliver drag-and-drop messages from the data device to the app, answering
/// the drag source after each enter and move with what the app said through
/// `set_drop_accepted`.
fn deliver_dnd(
    shared: &Shared,
    win: &WaylandWindow,
    messages: Vec<clipboard::DndMessage>,
    handler: &mut dyn FnMut(Event, &dyn Window) -> ControlFlow,
) -> ControlFlow {
    use clipboard::DndMessage;
    for message in messages {
        let flow = match message {
            DndMessage::Enter { x, y, offer } => {
                let position = Point::new(x, y);
                win.drop_accepted.set(false);
                dbg(format_args!("dnd: enter at {position:?} {offer:?}"));
                let flow = handler(Event::DragEnter { position, offer }, win);
                clipboard::answer_drag(&mut shared.lock().unwrap(), win.drop_accepted.get());
                flow
            }
            DndMessage::Motion { x, y } => {
                let position = Point::new(x, y);
                let was = win.drop_accepted.get();
                let flow = handler(Event::DragOver { position }, win);
                if win.drop_accepted.get() != was {
                    clipboard::answer_drag(&mut shared.lock().unwrap(), win.drop_accepted.get());
                }
                flow
            }
            DndMessage::Leave => {
                dbg(format_args!("dnd: leave"));
                handler(Event::DragLeave, win)
            }
            DndMessage::Drop { x, y } => {
                let data =
                    clipboard::take_drop(&mut shared.lock().unwrap(), win.drop_accepted.get());
                dbg(format_args!("dnd: drop {data:?}"));
                match data {
                    Some(data) => handler(
                        Event::Drop {
                            position: Point::new(x, y),
                            data,
                        },
                        win,
                    ),
                    None => handler(Event::DragLeave, win),
                }
            }
        };
        if flow == ControlFlow::Exit {
            return flow;
        }
    }
    ControlFlow::Wait
}

/// Read a length-prefixed string from an event arg block at `off`, returning the
/// text (without the trailing NUL) and the next offset (the string bytes are
/// padded to a 4-byte boundary).
fn read_str(args: &[u8], off: usize) -> Option<(String, usize)> {
    let len = u32::from_le_bytes([
        *args.get(off)?,
        *args.get(off + 1)?,
        *args.get(off + 2)?,
        *args.get(off + 3)?,
    ]) as usize;
    let start = off + 4;
    let bytes = args.get(start..start + len)?;
    let text = String::from_utf8_lossy(&bytes[..len.saturating_sub(1)]).into_owned();
    let next = start + len.div_ceil(4) * 4;
    Some((text, next))
}

/// Convert a straight-RGBA8 pixmap into `wl_shm` XRGB8888 bytes (`[B, G, R, 0]`).
fn rgba_to_xrgb(rgba: &[u8], dst: &mut [u8]) {
    for (s, d) in rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dst.as_chunks_mut::<4>().0.iter_mut())
    {
        d[0] = s[2];
        d[1] = s[1];
        d[2] = s[0];
        d[3] = 0;
    }
}

// ---- Shared-memory buffer ---------------------------------------------------

/// A `memfd`-backed region mapped into this process and shared with the
/// compositor as a `wl_shm` pool.
struct ShmBuffer {
    fd: i32,
    ptr: *mut u8,
    capacity: usize,
    buffer: u32,
    size: PhysicalSize,
    format: u32,
}

impl ShmBuffer {
    fn bytes(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.capacity) }
    }
}

impl Drop for ShmBuffer {
    fn drop(&mut self) {
        unsafe {
            munmap(self.ptr as *mut c_void, self.capacity);
            close(self.fd);
        }
    }
}

/// Create a `memfd` of `bytes`, map it, and make a `wl_shm` pool + buffer of
/// `size` over it in `format`. Sends `create_pool` (with the fd) and
/// `create_buffer`.
fn make_shm(
    conn: &mut WlConn,
    shm: u32,
    size: PhysicalSize,
    format: u32,
) -> Result<ShmBuffer, PlatformError> {
    let stride = size.width as usize * 4;
    let bytes = stride * size.height as usize;
    let name = c"stipple-wl";
    let fd = unsafe { memfd_create(name.as_ptr(), 0) };
    if fd < 0 {
        return Err(PlatformError::Os("memfd_create failed".into()));
    }
    if unsafe { ftruncate(fd, bytes as i64) } < 0 {
        unsafe { close(fd) };
        return Err(PlatformError::Os("ftruncate failed".into()));
    }
    let addr = unsafe {
        mmap(
            std::ptr::null_mut(),
            bytes,
            PROT_READ | PROT_WRITE,
            MAP_SHARED,
            fd,
            0,
        )
    };
    if addr as isize == -1 {
        unsafe { close(fd) };
        return Err(PlatformError::Os("mmap failed".into()));
    }

    let pool = conn.new_id();
    let mut a = Vec::new();
    arg_u32(&mut a, pool);
    arg_u32(&mut a, bytes as u32);
    conn.send_with_fd(shm, WL_SHM_CREATE_POOL, &a, fd)
        .map_err(os)?;

    let buffer = conn.new_id();
    let mut a = Vec::new();
    arg_u32(&mut a, buffer);
    arg_u32(&mut a, 0); // offset
    arg_u32(&mut a, size.width);
    arg_u32(&mut a, size.height);
    arg_u32(&mut a, stride as u32);
    arg_u32(&mut a, format);
    conn.send(pool, WL_SHM_POOL_CREATE_BUFFER, &a).map_err(os)?;

    Ok(ShmBuffer {
        fd,
        ptr: addr as *mut u8,
        capacity: bytes,
        buffer,
        size,
        format,
    })
}

// ---- Window + Surface -------------------------------------------------------

type Shared = Arc<Mutex<WlConn>>;

struct WaylandWindow {
    exported: Option<u32>,
    portal_parent: std::cell::OnceCell<String>,
    conn: Shared,
    surface: u32,
    xdg_surface: u32,
    shm: u32,
    toplevel: u32,
    /// The `xdg_toplevel_icon_manager_v1`, when the compositor has one.
    icon_manager: Option<u32>,
    /// What new windows are made from, and where they wait for the loop.
    globals: toplevel::Globals,
    reg: Rc<RefCell<toplevel::Reg>>,
    /// The buffer size of the content, and the content's size in surface
    /// units (logical pixels), which the scale multiplies.
    size: Cell<PhysicalSize>,
    logical: Cell<PhysicalSize>,
    /// The window size the last `xdg_toplevel.configure` asked for (title
    /// bar included), applied with its `xdg_surface.configure`; and the
    /// maximized and fullscreen states, as asked and as applied.
    pending_size: Cell<Option<PhysicalSize>>,
    pending_state: Cell<(bool, bool)>,
    state: Cell<(bool, bool)>,
    /// The content's size (surface units) the last time the window was
    /// neither maximized nor fullscreen: what it goes back to when the
    /// compositor leaves the size to it, and its restored size.
    normal: Cell<PhysicalSize>,
    /// Whether the compositor suspended the window (`xdg_toplevel`'s
    /// `suspended` state) in the last configure; and whether it shows, as
    /// last reported (suspended, or its frame callback stalled).
    pending_suspended: Cell<bool>,
    visibility: Cell<visibility::Visibility>,
    /// Buffer pixels per surface unit, shared with its surface: the
    /// compositor's preferred fractional scale, or else the (whole) scale of
    /// the output the window is on, which `output` names.
    scale: Rc<Cell<f64>>,
    output: Cell<Option<u32>>,
    /// Whether its `xdg_surface` has had its first configure: attaching a
    /// buffer before that is a protocol error, so presents wait for it.
    configured: Rc<Cell<bool>>,
    /// The icon's pixels, which must stay mapped while the compositor uses them.
    icon: RefCell<Option<ShmBuffer>>,
    /// Whether the app takes the drag over the surface (see
    /// `set_drop_accepted`).
    drop_accepted: std::cell::Cell<bool>,
    /// Where a GPU renderer hands its frames as dma-bufs, once asked for.
    gpu: RefCell<Option<Box<crate::platform::dmabuf::Sink>>>,
    /// The subsurface GPU frames go to under decorations Stipple draws.
    content: Rc<RefCell<content::Content>>,
}

impl WaylandWindow {
    /// The window for `objects`, `logical` surface units at `scale`.
    fn new(
        conn: Shared,
        objects: toplevel::Objects,
        globals: toplevel::Globals,
        reg: Rc<RefCell<toplevel::Reg>>,
        logical: PhysicalSize,
        scale: f64,
        icon: Option<ShmBuffer>,
    ) -> Self {
        Self {
            conn,
            surface: objects.surface,
            xdg_surface: objects.xdg_surface,
            exported: objects.exported,
            portal_parent: std::cell::OnceCell::new(),
            shm: globals.shm,
            toplevel: objects.toplevel,
            icon_manager: globals.icon_manager,
            globals,
            reg,
            size: Cell::new(PhysicalSize::new(
                fractional::physical(logical.width, scale),
                fractional::physical(logical.height, scale),
            )),
            logical: Cell::new(logical),
            pending_size: Cell::new(None),
            pending_state: Cell::new((false, false)),
            state: Cell::new((false, false)),
            normal: Cell::new(logical),
            pending_suspended: Cell::new(false),
            visibility: Cell::new(visibility::Visibility::default()),
            scale: Rc::new(Cell::new(scale)),
            output: Cell::new(None),
            configured: Rc::new(Cell::new(false)),
            icon: RefCell::new(icon),
            drop_accepted: Cell::new(false),
            gpu: RefCell::new(None),
            content: Rc::new(RefCell::new(content::Content::new(
                globals.compositor,
                globals.subcompositor,
                globals.shm,
                objects.surface,
            ))),
        }
    }

    /// Its frame callback stalled (`true`) or was answered: report the
    /// window hidden or shown if that changed.
    fn set_stalled<H>(&self, stalled: bool, handler: &mut H) -> ControlFlow
    where
        H: FnMut(Event, &dyn Window) -> ControlFlow,
    {
        let mut visibility = self.visibility.get();
        let change = visibility.set_stalled(stalled);
        self.visibility.set(visibility);
        match change {
            Some(hidden) => self.report_hidden(hidden, "frame callback", handler),
            None => ControlFlow::Wait,
        }
    }

    /// Report the window hidden or shown again (`Event::Occluded`), as `why`
    /// says.
    fn report_hidden<H>(&self, hidden: bool, why: &str, handler: &mut H) -> ControlFlow
    where
        H: FnMut(Event, &dyn Window) -> ControlFlow,
    {
        crate::platform::window::debug_window(format_args!(
            "occluded {:#x} {hidden} ({why})",
            self.surface
        ));
        handler(Event::Occluded(hidden), self)
    }

    /// Draw the decorations over a GPU frame again, if they look different
    /// (a frame read back is framed with them anyway).
    fn refresh_decorations(&self) {
        // A hidden window commits nothing, the decorations over its GPU
        // frame included (they're brought up to date once it shows again).
        if self.visibility.get().hidden() {
            return;
        }
        let mut conn = self.conn.lock().unwrap();
        toplevel::use_decor(&mut conn, self.toplevel);
        if self.content.borrow_mut().refresh(&mut conn) {
            let _ = conn.stream.flush();
        }
    }

    fn objects(&self) -> toplevel::Objects {
        toplevel::Objects {
            surface: self.surface,
            xdg_surface: self.xdg_surface,
            exported: self.exported,
            toplevel: self.toplevel,
        }
    }

    /// Take a new content size (logical) at the current scale.
    fn set_logical(&self, logical: PhysicalSize) {
        let scale = self.scale.get();
        self.logical.set(logical);
        self.size.set(PhysicalSize::new(
            fractional::physical(logical.width, scale),
            fractional::physical(logical.height, scale),
        ));
    }

    /// Send a toplevel request, then commit so it applies (xdg-shell state is
    /// double-buffered).
    fn toplevel_request(&self, opcode: u16, args: &[u8]) {
        let mut conn = self.conn.lock().unwrap();
        let _ = conn.send(self.toplevel, opcode, args);
        let _ = conn.send(self.surface, WL_SURFACE_COMMIT, &[]);
        let _ = conn.stream.flush();
    }
}

/// The arguments of `xdg_toplevel.set_min_size` / `set_max_size`: a size in
/// surface coordinates (logical pixels), 0 for "no limit" (on a side that
/// is infinite, too).
fn size_args(size: Option<Size>) -> Vec<u8> {
    let side = |v: f64| {
        if v.is_finite() {
            v.round().clamp(1.0, i32::MAX as f64) as u32
        } else {
            0
        }
    };
    let (w, h) = size.map_or((0, 0), |s| (side(s.width), side(s.height)));
    let mut a = Vec::new();
    arg_u32(&mut a, w);
    arg_u32(&mut a, h);
    a
}

/// Set (or clear) the toplevel's icon through xdg-toplevel-icon-v1, returning
/// the buffer holding its pixels.
fn set_toplevel_icon(
    conn: &mut WlConn,
    shm: u32,
    manager: u32,
    toplevel: u32,
    icon: Option<&Pixmap>,
) -> Option<ShmBuffer> {
    let mut a = Vec::new();
    let Some(icon) = icon else {
        arg_u32(&mut a, toplevel);
        arg_u32(&mut a, 0); // null icon: back to the default
        let _ = conn.send(manager, TOPLEVEL_ICON_SET_ICON, &a);
        return None;
    };
    let (side, bytes) = icon_argb(icon);
    let mut buf = make_shm(
        conn,
        shm,
        PhysicalSize::new(side, side),
        WL_SHM_FORMAT_ARGB8888,
    )
    .ok()?;
    buf.bytes()[..bytes.len()].copy_from_slice(&bytes);
    let id = conn.new_id();
    arg_u32(&mut a, id);
    conn.send(manager, TOPLEVEL_ICON_CREATE_ICON, &a).ok()?;
    let mut a = Vec::new();
    arg_u32(&mut a, buf.buffer);
    arg_u32(&mut a, 1); // scale
    conn.send(id, TOPLEVEL_ICON_ADD_BUFFER, &a).ok()?;
    let mut a = Vec::new();
    arg_u32(&mut a, toplevel);
    arg_u32(&mut a, id);
    conn.send(manager, TOPLEVEL_ICON_SET_ICON, &a).ok()?;
    Some(buf)
}

impl std::fmt::Debug for WaylandWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WaylandWindow")
            .field("surface", &self.surface)
            .field("size", &self.size.get())
            .finish()
    }
}

impl Window for WaylandWindow {
    fn portal_parent(&self) -> &str {
        self.portal_parent.get().map_or("", String::as_str)
    }
    fn id(&self) -> crate::platform::WindowId {
        crate::platform::WindowId(self.surface as u64)
    }
    fn set_tray(&self, tray: Option<&crate::platform::NativeTray>) -> bool {
        crate::platform::shell::sni::set_tray(tray)
    }
    fn inner_size(&self) -> PhysicalSize {
        self.size.get()
    }
    fn scale_factor(&self) -> ScaleFactor {
        ScaleFactor::new(self.scale.get())
    }
    fn request_redraw(&self) {
        // Once the loop is back (a GPU frame that couldn't be shown); before
        // the first configure, its redraw comes anyway.
        if self.configured.get() {
            let mut reg = self.reg.borrow_mut();
            if !reg.redraw.contains(&self.surface) {
                reg.redraw.push(self.surface);
            }
        }
    }
    fn set_accessibility_tree(&self, root: &crate::platform::access::A11yNode) {
        // Wayland hides window positions: screen coordinates are the window's.
        let scale = self.scale_factor().get();
        crate::platform::atspi::set_tree(self.id(), root, None, scale);
    }
    fn set_title(&self, title: &str) {
        crate::platform::atspi::set_title(self.id(), title);
        // The title bar Stipple draws (if it does) shows it from the next
        // frame on.
        {
            let mut conn = self.conn.lock().unwrap();
            toplevel::use_decor(&mut conn, self.toplevel);
            conn.decor.title = title.to_string();
        }
        let mut a = Vec::new();
        arg_str(&mut a, title);
        self.toplevel_request(XDG_TOPLEVEL_SET_TITLE, &a);
        self.refresh_decorations();
        crate::platform::window::debug_window(format_args!("title {:#x} {title:?}", self.surface));
    }
    fn open_window(&self, attrs: WindowAttributes) -> Option<crate::platform::WindowId> {
        // Another toplevel on the same connection, adopted by the loop once
        // the handler returns. Wayland leaves focus to the compositor.
        let (objects, icon) = {
            let mut conn = self.conn.lock().unwrap();
            toplevel::create(&mut conn, self.globals, &attrs).ok()?
        };
        let logical = ScaleFactor::IDENTITY.to_physical(attrs.logical_size);
        let win = WaylandWindow::new(
            self.conn.clone(),
            objects,
            self.globals,
            self.reg.clone(),
            PhysicalSize::new(logical.width.max(1), logical.height.max(1)),
            self.scale.get(),
            icon,
        );
        let id = win.id();
        self.reg.borrow_mut().opened.push(win);
        Some(id)
    }
    fn close_window(&self) {
        crate::platform::atspi::closed(self.id());
        owned::forget(self.surface);
        self.reg.borrow_mut().closed.push(self.surface);
    }
    fn set_visible(&self, visible: bool) {
        toplevel::set_visible(&mut self.conn.lock().unwrap(), self.surface, visible);
    }
    fn info(&self) -> crate::platform::WindowInfo {
        let mut info = crate::platform::WindowInfo::from_size(self.size.get(), self.scale_factor());
        (info.maximized, info.fullscreen) = self.state.get();
        if info.maximized || info.fullscreen {
            let normal = self.normal.get();
            info.restored_size = Size::new(normal.width as f64, normal.height as f64);
        }
        info
    }
    fn set_inner_size(&self, size: Size) {
        self.reg.borrow_mut().resized.push((self.surface, size));
    }
    fn set_minimized(&self, minimized: bool) {
        // There's no request to bring a window back: the user does.
        if minimized {
            self.toplevel_request(toplevel::XDG_TOPLEVEL_SET_MINIMIZED, &[]);
        }
    }
    fn request_attention(&self, kind: Option<crate::platform::UserAttention>) {
        // Nothing to withdraw: the compositor drops it on activation.
        if kind.is_some() {
            let mut conn = self.conn.lock().unwrap();
            attention::request(&mut conn, self.surface);
            let _ = conn.stream.flush();
        }
        crate::platform::shell::launcher::set_urgent(kind.is_some());
    }
    fn set_badge(&self, label: Option<&str>) {
        crate::platform::shell::launcher::set_badge(label);
    }
    fn set_progress(&self, progress: Option<f64>) {
        crate::platform::shell::launcher::set_progress(progress);
    }
    fn beep(&self) {
        let mut conn = self.conn.lock().unwrap();
        attention::ring(&mut conn, self.surface);
        let _ = conn.stream.flush();
    }
    fn activate(&self, token: Option<&str>) {
        let mut conn = self.conn.lock().unwrap();
        match token {
            // A launcher's token lets the compositor hand the window the
            // focus.
            Some(token) => {
                attention::activate_with(&mut conn, token, self.surface);
            }
            // Else a token of our own, quoting the user's last input.
            None => {
                let serial = conn.clip.serial;
                attention::activate(&mut conn, self.surface, serial);
            }
        }
        let _ = conn.stream.flush();
        drop(conn);
        crate::platform::window::debug_window(format_args!("activate {:#x}", self.surface));
    }
    fn clipboard(&self) -> Option<String> {
        clipboard::text(&mut self.conn.lock().unwrap())
    }
    fn set_drop_accepted(&self, accepted: bool) {
        self.drop_accepted.set(accepted);
    }
    fn start_drag(&self, data: &crate::platform::DropData) -> bool {
        clipboard::drag_out::start(&mut self.conn.lock().unwrap(), self.surface, data)
    }
    fn set_clipboard(&self, text: &str) {
        let content = crate::platform::clipboard::ClipboardContent::from_text(text);
        clipboard::set(&mut self.conn.lock().unwrap(), &content);
    }
    fn read_clipboard(
        &self,
        kind: crate::platform::clipboard::ClipboardKind,
        formats: crate::platform::clipboard::ClipboardFormats,
    ) -> crate::platform::clipboard::ClipboardRead {
        use crate::platform::clipboard::{ClipboardKind, ClipboardRead};
        let mut conn = self.conn.lock().unwrap();
        ClipboardRead::Ready(match kind {
            ClipboardKind::Clipboard => clipboard::read(&mut conn, formats),
            ClipboardKind::Primary => clipboard::primary::read(&mut conn, formats),
        })
    }
    fn write_clipboard(
        &self,
        kind: crate::platform::clipboard::ClipboardKind,
        content: &crate::platform::clipboard::ClipboardContent,
    ) {
        use crate::platform::clipboard::ClipboardKind;
        let mut conn = self.conn.lock().unwrap();
        match kind {
            ClipboardKind::Clipboard => clipboard::set(&mut conn, content),
            ClipboardKind::Primary => clipboard::primary::set(&mut conn, content),
        }
    }
    fn has_primary_selection(&self) -> bool {
        self.conn.lock().unwrap().clip.primary.available()
    }
    fn set_ime(&self, state: Option<&crate::platform::ImeState>) {
        text_input::set_state(&mut self.conn.lock().unwrap(), state);
    }
    fn set_cursor(&self, cursor: CursorIcon) {
        let mut conn = self.conn.lock().unwrap();
        conn.cursor = cursor;
        conn.apply_cursor();
    }
    fn set_pointer_lock(&self, locked: bool) -> bool {
        let mut conn = self.conn.lock().unwrap();
        let mine = conn.lock.active.is_some_and(|(_, _, s)| s == self.surface);
        if !locked && !mine {
            return true;
        }
        if locked && mine {
            return true;
        }
        conn.set_pointer_lock(self.surface, locked)
    }
    fn set_min_size(&self, size: Option<Size>) {
        // The compositor's limits are the window's, title bar included.
        let (min, _) = {
            let mut conn = self.conn.lock().unwrap();
            toplevel::use_decor(&mut conn, self.toplevel);
            conn.decor.set_limits(Some(size), None)
        };
        self.toplevel_request(XDG_TOPLEVEL_SET_MIN_SIZE, &size_args(min));
    }
    fn set_max_size(&self, size: Option<Size>) {
        let (_, max) = {
            let mut conn = self.conn.lock().unwrap();
            toplevel::use_decor(&mut conn, self.toplevel);
            conn.decor.set_limits(None, Some(size))
        };
        self.toplevel_request(XDG_TOPLEVEL_SET_MAX_SIZE, &size_args(max));
    }
    fn set_maximized(&self, maximized: bool) {
        let opcode = if maximized {
            XDG_TOPLEVEL_SET_MAXIMIZED
        } else {
            XDG_TOPLEVEL_UNSET_MAXIMIZED
        };
        self.toplevel_request(opcode, &[]);
    }
    fn set_fullscreen(&self, fullscreen: bool) {
        if fullscreen {
            // A null output lets the compositor pick.
            self.toplevel_request(XDG_TOPLEVEL_SET_FULLSCREEN, &0u32.to_le_bytes());
        } else {
            self.toplevel_request(XDG_TOPLEVEL_UNSET_FULLSCREEN, &[]);
        }
    }
    fn set_icon(&self, icon: Option<&Pixmap>) {
        let Some(manager) = self.icon_manager else {
            return;
        };
        let mut conn = self.conn.lock().unwrap();
        let buf = set_toplevel_icon(&mut conn, self.shm, manager, self.toplevel, icon);
        // The icon is double-buffered toplevel state: commit to apply it.
        let _ = conn.send(self.surface, WL_SURFACE_COMMIT, &[]);
        let _ = conn.stream.flush();
        *self.icon.borrow_mut() = buf;
    }
    fn gpu_layer(&self) -> Option<crate::platform::GpuLayer> {
        // GPU frames go to the compositor as dma-bufs where it takes them;
        // under decorations Stipple draws, in a subsurface.
        if !dmabuf::enabled() {
            return None;
        }
        let alpha;
        {
            let mut conn = self.conn.lock().unwrap();
            if !dmabuf::available(&conn) {
                return None;
            }
            // A transparent window's buffers keep the frames' premultiplied
            // alpha (a format with alpha, see `dmabuf_present::choose`).
            alpha = backdrop::is_transparent(&conn, self.surface);
            toplevel::use_decor(&mut conn, self.toplevel);
            if conn.decor.title_height() > 0.0 && !self.content.borrow().available() {
                return None;
            }
            // The formats, and the compositor's main device for the renderer
            // about to be made (asked for once).
            dmabuf::tranches(&mut conn);
        }
        let mut gpu = self.gpu.borrow_mut();
        let sink = gpu.get_or_insert_with(|| {
            Box::new(crate::platform::dmabuf::Sink(Box::new(
                dmabuf::WindowSink {
                    conn: self.conn.clone(),
                    toplevel: self.toplevel,
                    scale: self.scale.clone(),
                    configured: self.configured.clone(),
                    content: self.content.clone(),
                    made: RefCell::new(Vec::new()),
                    explicit: Cell::new(None),
                    alpha,
                },
            )))
        });
        Some(crate::platform::GpuLayer::Wayland {
            surface: self.surface,
            sink: &**sink,
        })
    }
    fn create_surface(&self) -> Box<dyn Surface> {
        Box::new(WaylandSurface {
            conn: self.conn.clone(),
            surface: self.surface,
            toplevel: self.toplevel,
            shm: self.shm,
            size: self.size.get(),
            scale: self.scale.clone(),
            configured: self.configured.clone(),
            buffer: None,
            content: self.content.clone(),
        })
    }
}

struct WaylandSurface {
    conn: Shared,
    surface: u32,
    /// Its window's toplevel, whose decorations frame it.
    toplevel: u32,
    shm: u32,
    size: PhysicalSize,
    /// Its window's scale.
    scale: Rc<Cell<f64>>,
    /// Whether its window has been configured (no buffer before that).
    configured: Rc<Cell<bool>>,
    buffer: Option<ShmBuffer>,
    /// Its window's GPU frames' subsurface, emptied when a frame comes
    /// this way.
    content: Rc<RefCell<content::Content>>,
}

impl std::fmt::Debug for WaylandSurface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WaylandSurface")
            .field("surface", &self.surface)
            .field("size", &self.size)
            .finish()
    }
}

impl Surface for WaylandSurface {
    fn resize(&mut self, size: PhysicalSize) {
        if size != self.size {
            self.size = size;
            self.buffer = None; // reallocate at the new size on next present
        }
    }
    fn size(&self) -> PhysicalSize {
        self.size
    }
    fn present(&mut self, pixmap: &Pixmap, _damage: &[crate::geometry::Rect]) {
        let size = pixmap.size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        // Before the first configure; the configure's redraw paints it.
        if !self.configured.get() {
            return;
        }
        let mut conn = self.conn.lock().unwrap();
        let scale = self.scale.get();
        toplevel::use_decor(&mut conn, self.toplevel);
        // After GPU frames: no frame under the decorations, and no sync
        // object on a surface showing a wl_shm buffer.
        self.content.borrow_mut().leave(&mut conn);
        syncobj::forget(&mut conn, self.surface);
        // Decorations Stipple draws go around the content, in an ARGB buffer
        // (the resize margin is transparent). A transparent window's frames
        // keep their alpha.
        let content = size;
        let alpha = backdrop::is_transparent(&conn, self.surface);
        let framed = conn.decor.frame(pixmap, scale, alpha);
        let (size, format) = match &framed {
            Some((size, _)) => (*size, WL_SHM_FORMAT_ARGB8888),
            None if alpha => (size, WL_SHM_FORMAT_ARGB8888),
            None => (size, WL_SHM_FORMAT_XRGB8888),
        };
        // (Re)create the shm buffer if missing or the size changed.
        if self.buffer.as_ref().map(|b| (b.size, b.format)) != Some((size, format)) {
            self.buffer = make_shm(&mut conn, self.shm, size, format).ok();
        }
        let Some(buf) = self.buffer.as_mut() else {
            return;
        };
        let stride = size.width as usize * 4;
        let bytes = stride * size.height as usize;
        let buffer = buf.buffer;
        match &framed {
            Some((_, argb)) => buf.bytes()[..bytes].copy_from_slice(argb),
            None if alpha => {
                let all = crate::render::surface::damage_rects(content, &[]);
                let mut argb = Vec::new();
                crate::render::surface::copy_as_bgra(pixmap, &mut argb, &all, true);
                buf.bytes()[..bytes].copy_from_slice(&argb);
            }
            None => rgba_to_xrgb(pixmap.as_bytes(), &mut buf.bytes()[..bytes]),
        }
        // Which part is the window proper (all of it, without decorations).
        let logical = PhysicalSize::new(
            fractional::logical(content.width, scale),
            fractional::logical(content.height, scale),
        );
        decor::send_geometry(&mut conn, logical);
        // The buffer in surface units: the content and the decorations'
        // insets around it.
        let (l, t, r, b) = conn.decor.insets();
        let units = if framed.is_some() {
            (
                logical.width + (l + r) as u32,
                logical.height + (t + b) as u32,
            )
        } else {
            (logical.width, logical.height)
        };
        // Blur behind the window proper, if it asked for it.
        let (gx, gy, gw, gh) = conn.decor.geometry(logical);
        let geometry = if framed.is_some() {
            [gx as i32, gy as i32, gw as i32, gh as i32]
        } else {
            [0, 0, logical.width as i32, logical.height as i32]
        };
        let _ = backdrop::update(&mut conn, self.surface, geometry);

        let surface = self.surface;
        // attach(buffer, 0, 0); damage(0, 0, w, h); commit.
        let _ = fractional::set_scale(&mut conn, surface, scale, units);
        let mut a = Vec::new();
        arg_u32(&mut a, buffer);
        arg_u32(&mut a, 0);
        arg_u32(&mut a, 0);
        let _ = conn.send(surface, WL_SURFACE_ATTACH, &a);
        // Damage is in surface units.
        let mut a = Vec::new();
        arg_u32(&mut a, 0);
        arg_u32(&mut a, 0);
        arg_u32(&mut a, units.0);
        arg_u32(&mut a, units.1);
        let _ = conn.send(surface, WL_SURFACE_DAMAGE, &a);
        request_frame_callback(&mut conn, surface, surface);
        let _ = conn.send(surface, WL_SURFACE_COMMIT, &[]);
        let _ = conn.stream.flush();
        dbg(format_args!(
            "present {}x{}{}",
            size.width,
            size.height,
            if framed.is_some() { " decorated" } else { "" }
        ));
    }
}

/// `wl_output.mode`: flags, width, height, refresh in mHz.
const WL_OUTPUT_MODE: u16 = 1;

/// A `wl_output.mode` event: report the current mode's refresh.
fn output_mode(args: &[u8]) {
    const MODE_CURRENT: u32 = 1;
    let word = |i: usize| {
        args.get(i * 4..i * 4 + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    if let (Some(flags), Some(mhz)) = (word(0), word(3))
        && flags & MODE_CURRENT != 0
        && let Ok(mhz) = i32::try_from(mhz)
        && mhz > 0
    {
        let interval = std::time::Duration::from_secs_f64(1000.0 / f64::from(mhz));
        crate::platform::frame::report_refresh("wl_output.mode", interval);
    }
}

/// `wl_surface.frame`: a `wl_callback` that fires when the compositor wants the
/// next frame.
const WL_SURFACE_FRAME: u16 = 3;

/// The outstanding frame callback's object id, or 0 for none.
static FRAME_CALLBACK: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// If an animation wants a frame, ask the compositor for a frame callback with
/// the commit to `surface` (of the window whose surface is `window`) that's
/// about to go out, so the next frame is paced by its repaint (and stops
/// while the window is hidden). The window keeps one outstanding, which
/// tells whether it shows (`visibility`). Call just before `commit`.
fn request_frame_callback(conn: &mut WlConn, surface: u32, window: u32) {
    use std::sync::atomic::Ordering;
    if !crate::platform::frame::wanted() {
        return;
    }
    let for_clock = FRAME_CALLBACK.load(Ordering::Acquire) == 0;
    let for_window = !conn.frames.outstanding(window);
    if for_clock || for_window {
        let callback = conn.new_id();
        let mut a = Vec::new();
        arg_u32(&mut a, callback);
        if conn.send(surface, WL_SURFACE_FRAME, &a).is_err() {
            return;
        }
        if for_clock {
            FRAME_CALLBACK.store(callback, Ordering::Release);
        }
        if for_window {
            conn.frames
                .sent(window, callback, std::time::Instant::now());
        }
    }
    crate::platform::frame::claim();
}

/// Whether `(object, opcode)` is the outstanding frame callback firing; if so,
/// deliver the frame.
fn frame_callback_done(object: u32, opcode: u16) -> bool {
    use std::sync::atomic::Ordering;
    let ours = object != 0
        && opcode == WL_CALLBACK_DONE
        && FRAME_CALLBACK
            .compare_exchange(object, 0, Ordering::AcqRel, Ordering::Acquire)
            .is_ok();
    if ours {
        crate::platform::frame::tick();
    }
    ours
}

// ---- Run loop ---------------------------------------------------------------

/// Connect to the compositor, create a window, and drive `handler` over its
/// event stream until it returns [`ControlFlow::Exit`] or the toplevel closes.
pub(crate) fn run<H>(attrs: WindowAttributes, mut handler: H) -> Result<(), PlatformError>
where
    H: FnMut(Event, &dyn Window) -> ControlFlow,
{
    let mut conn = WlConn::connect()?;
    crate::platform::frame::name_source("wl_surface.frame");
    // The launcher's activation token (which nothing the app starts
    // inherits), for the first window.
    let mut startup_token = super::startup::take().activation_token;
    let size = ScaleFactor::IDENTITY.to_physical(attrs.logical_size);
    let size = PhysicalSize::new(size.width.max(1), size.height.max(1));

    // get_registry, then sync so the compositor flushes all globals before the
    // sync callback's `done` event.
    let registry = conn.new_id();
    let mut a = Vec::new();
    arg_u32(&mut a, registry);
    conn.send(WL_DISPLAY, WL_DISPLAY_GET_REGISTRY, &a)
        .map_err(os)?;
    let sync_cb = conn.new_id();
    let mut a = Vec::new();
    arg_u32(&mut a, sync_cb);
    conn.send(WL_DISPLAY, WL_DISPLAY_SYNC, &a).map_err(os)?;

    // Collect globals until the sync callback fires.
    let mut compositor_name = None;
    let mut shm_name = None;
    let mut wm_base_name = None;
    let mut wm_base_version = 1;
    let mut seat_name = None;
    let mut seat_version = 1;
    let mut data_manager = None;
    let mut output_names = Vec::new();
    let mut cursor_shape_name = None;
    let mut icon_manager_name = None;
    let mut text_input_name = None;
    let mut decoration_name = None;
    let mut exporter_name = None;
    let mut activation_name = None;
    let mut bell_name = None;
    let mut primary_name = None;
    let mut constraints_name = None;
    let mut relative_name = None;
    let mut dmabuf_name = None;
    let mut syncobj_name = None;
    let mut subcompositor_name = None;
    let mut fractional_name = None;
    let mut viewporter_name = None;
    let mut effect_name = None;
    let mut kde_blur_name = None;
    let mut dialog_name = None;
    loop {
        let (object, opcode, args) = conn.recv().map_err(os)?;
        if object == registry && opcode == WL_REGISTRY_GLOBAL {
            let name = u32::from_le_bytes([args[0], args[1], args[2], args[3]]);
            if let Some((iface, next)) = read_str(&args, 4) {
                let version = args
                    .get(next..next + 4)
                    .map_or(1, |v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]));
                match iface.as_str() {
                    "wl_compositor" => compositor_name = Some(name),
                    fractional::MANAGER => fractional_name = Some(name),
                    fractional::VIEWPORTER => viewporter_name = Some(name),
                    backdrop::BACKGROUND_EFFECT => effect_name = Some(name),
                    backdrop::KDE_BLUR => kde_blur_name = Some(name),
                    "wl_shm" => shm_name = Some(name),
                    "xdg_wm_base" => {
                        wm_base_name = Some(name);
                        wm_base_version = version.clamp(1, toplevel::WM_BASE_VERSION);
                    }
                    "wl_seat" => {
                        seat_name = Some(name);
                        seat_version = version.clamp(1, WL_SEAT_VERSION);
                    }
                    "wl_output" => output_names.push(name),
                    "wl_data_device_manager" => {
                        data_manager = Some((name, version.clamp(1, clipboard::MANAGER_VERSION)));
                    }
                    "wp_cursor_shape_manager_v1" => cursor_shape_name = Some(name),
                    "xdg_toplevel_icon_manager_v1" => icon_manager_name = Some(name),
                    text_input::MANAGER => text_input_name = Some(name),
                    decor::MANAGER => decoration_name = Some(name),
                    "zxdg_exporter_v2" => exporter_name = Some(name),
                    attention::ACTIVATION => activation_name = Some(name),
                    attention::SYSTEM_BELL => bell_name = Some(name),
                    clipboard::primary::MANAGER => primary_name = Some(name),
                    pointer::CONSTRAINTS => constraints_name = Some(name),
                    pointer::RELATIVE => relative_name = Some(name),
                    dmabuf::MANAGER => dmabuf_name = Some((name, version.min(dmabuf::VERSION))),
                    syncobj::MANAGER => syncobj_name = Some(name),
                    content::SUBCOMPOSITOR => subcompositor_name = Some(name),
                    dialog::MANAGER => dialog_name = Some(name),
                    _ => {}
                }
            }
        } else if object == sync_cb && opcode == WL_CALLBACK_DONE {
            break;
        } else if object == WL_DISPLAY && opcode == WL_DISPLAY_ERROR {
            return Err(PlatformError::Os(format!(
                "wl_display error during setup: {}",
                display_error(&args)
            )));
        }
    }

    let bind = |conn: &mut WlConn, name: u32, iface: &str, version: u32| -> u32 {
        let id = conn.new_id();
        let mut a = Vec::new();
        arg_u32(&mut a, name);
        arg_str(&mut a, iface);
        arg_u32(&mut a, version);
        arg_u32(&mut a, id);
        let _ = conn.send(registry, WL_REGISTRY_BIND, &a);
        id
    };
    let compositor = bind(
        &mut conn,
        compositor_name.ok_or_else(|| PlatformError::Os("no wl_compositor".into()))?,
        "wl_compositor",
        4,
    );
    let shm = bind(
        &mut conn,
        shm_name.ok_or_else(|| PlatformError::Os("no wl_shm".into()))?,
        "wl_shm",
        1,
    );
    let wm_base = bind(
        &mut conn,
        wm_base_name.ok_or_else(|| PlatformError::Os("no xdg_wm_base".into()))?,
        "xdg_wm_base",
        wm_base_version,
    );

    // Outputs report their scale; the surface's `enter` says which one we're on.
    let mut outputs: Vec<(u32, u32)> = output_names
        .into_iter()
        .map(|name| (bind(&mut conn, name, "wl_output", 2), 1))
        .collect();

    // Optional seat. The keyboard is created lazily from its `capabilities`
    // event — calling get_keyboard on a seat that never had the keyboard
    // capability (e.g. a headless compositor with no devices) is a protocol
    // error, so we wait until one is advertised.
    let seat = seat_name.map(|name| bind(&mut conn, name, "wl_seat", seat_version));
    // Optional protocols: cursor shapes, and the toplevel icon.
    let cursor_shape_manager =
        cursor_shape_name.map(|name| bind(&mut conn, name, "wp_cursor_shape_manager_v1", 1));
    let icon_manager =
        icon_manager_name.map(|name| bind(&mut conn, name, "xdg_toplevel_icon_manager_v1", 1));
    dbg(format_args!("seat={seat:?} v{seat_version}"));
    // The clipboard goes through the seat's data device.
    if let (Some(seat), Some((name, version))) = (seat, data_manager) {
        let manager = bind(&mut conn, name, "wl_data_device_manager", version);
        clipboard::setup(&mut conn, manager, version, seat);
    }
    // ...and the primary selection through its own device.
    if let (Some(seat), Some(name)) = (seat, primary_name) {
        let manager = bind(&mut conn, name, clipboard::primary::MANAGER, 1);
        clipboard::primary::setup(&mut conn, manager, seat);
    }
    // Input methods go through the seat's text input.
    if let (Some(seat), Some(name)) = (seat, text_input_name) {
        let manager = bind(&mut conn, name, text_input::MANAGER, 1);
        text_input::setup(&mut conn, manager, seat);
    }
    let decoration_manager = decoration_name.map(|name| bind(&mut conn, name, decor::MANAGER, 1));
    let activation = activation_name.map(|name| bind(&mut conn, name, attention::ACTIVATION, 1));
    let bell = bell_name.map(|name| bind(&mut conn, name, attention::SYSTEM_BELL, 1));
    attention::setup(&mut conn, activation, bell);
    // Owned windows are dialogs, and modal ones say so.
    let dialogs = dialog_name.map(|name| bind(&mut conn, name, dialog::MANAGER, 1));
    dbg(format_args!("xdg_wm_dialog_v1={dialogs:?}"));
    dialog::setup(&mut conn, dialogs);
    conn.attention.seat = seat;
    // The pointer lock, when the compositor has both halves.
    if let (Some(c), Some(r)) = (constraints_name, relative_name) {
        conn.lock.constraints = Some(bind(&mut conn, c, pointer::CONSTRAINTS, 1));
        conn.lock.relative_manager = Some(bind(&mut conn, r, pointer::RELATIVE, 1));
    }
    // Where GPU frames go as dma-bufs (their formats are asked for when a
    // window first wants a GPU layer).
    if let Some((name, version)) = dmabuf_name {
        let manager = bind(&mut conn, name, dmabuf::MANAGER, version);
        dmabuf::setup(&mut conn, manager, version);
        // ...with explicit sync where the compositor has it.
        if let Some(name) = syncobj_name {
            let manager = bind(&mut conn, name, syncobj::MANAGER, 1);
            syncobj::setup(&mut conn, manager);
        }
    }
    // GPU frames under decorations Stipple draws go in a subsurface.
    let subcompositor =
        subcompositor_name.map(|name| bind(&mut conn, name, content::SUBCOMPOSITOR, 1));
    // Fractional scales, where the compositor has both halves.
    let (fractional_manager, viewporter) = match (fractional_name, viewporter_name) {
        (Some(f), Some(v)) => (
            Some(bind(&mut conn, f, fractional::MANAGER, 1)),
            Some(bind(&mut conn, v, fractional::VIEWPORTER, 1)),
        ),
        _ => (None, None),
    };
    fractional::setup(&mut conn, fractional_manager, viewporter);
    // Blur behind transparent windows.
    let effect = effect_name.map(|name| bind(&mut conn, name, backdrop::BACKGROUND_EFFECT, 1));
    let kde_blur = kde_blur_name.map(|name| bind(&mut conn, name, backdrop::KDE_BLUR, 1));
    backdrop::setup(&mut conn, compositor, effect, kde_blur);

    // The first window; `open_window` makes more the same way.
    let globals = toplevel::Globals {
        compositor,
        wm_base,
        shm,
        icon_manager,
        decoration_manager,
        exporter: exporter_name.map(|name| bind(&mut conn, name, "zxdg_exporter_v2", 1)),
        seat,
        subcompositor,
    };
    let (objects, icon) = toplevel::create(&mut conn, globals, &attrs).map_err(os)?;
    dbg(format_args!(
        "window: surface={} xdg={} toplevel={} size={}x{}",
        objects.surface, objects.xdg_surface, objects.toplevel, size.width, size.height
    ));

    let shared: Shared = Arc::new(Mutex::new(conn));
    let reg: Rc<RefCell<toplevel::Reg>> = Default::default();
    let mut windows = vec![WaylandWindow::new(
        shared.clone(),
        objects,
        globals,
        reg.clone(),
        size,
        1.0,
        icon,
    )];
    // The windows the pointer, the keyboard and a drag are over (surfaces).
    let mut pointer_focus = objects.surface;
    let mut keyboard_focus = objects.surface;
    let mut drag_focus = objects.surface;

    // Event loop. The keyboard/pointer are created when the seat advertises
    // them; `pointer_pos` tracks the latest cursor position for button events,
    // and `keymap` decodes keycodes to characters once the compositor sends it.
    let mut keyboard: Option<u32> = None;
    // Keyboards we dropped: a keymap still in flight for one carries an fd that
    // must be taken off the queue (and closed), or the next keymap would get it.
    let mut old_keyboards: Vec<u32> = Vec::new();
    let mut pointer: Option<u32> = None;
    let mut pointer_pos = Point::new(0.0, 0.0);
    let mut keymap: Option<XkbKeymap> = None;
    // The keyboard's modifier state (depressed | latched | locked xkb bits),
    // and its effective group: the layout keys type in.
    let mut mods_mask = 0u32;
    let mut mods_group = 0u32;
    // Dead keys and compose sequences, raw keys and key repeat: the client's
    // job on Wayland.
    let mut keys = keys::Keys::default();
    // Wheel notches and the scroll source, for the `axis` events that follow.
    let mut axes = pointer::Axes::default();
    // Between messages, wait on the connection and on wakeups (timers, other
    // threads) together.
    crate::platform::wake::install_unix();
    let fd = shared.lock().unwrap().stream.as_raw_fd();
    // Unfocused until the compositor activates the toplevel.
    if handler(Event::FocusChanged(false), &windows[0]) == ControlFlow::Exit {
        return Ok(());
    }
    loop {
        // Windows opened, closed or resized by the last handler call.
        if settle(&shared, &reg, &mut windows, &mut handler) == ControlFlow::Exit
            || windows.is_empty()
        {
            break;
        }
        // A window whose frame callback has gone unanswered is hidden.
        let stalled = shared
            .lock()
            .unwrap()
            .frames
            .take_stalled(std::time::Instant::now());
        if stalled
            .into_iter()
            .filter_map(|surface| windows.iter().find(|w| w.surface == surface))
            .any(|win| win.set_stalled(true, &mut handler) == ControlFlow::Exit)
        {
            break;
        }
        // Messages a paste read while it waited come first.
        let (queued, stall) = {
            let mut conn = shared.lock().unwrap();
            (conn.queue.pop_front(), conn.frames.deadline())
        };
        let until = [keys.repeat.deadline(), stall].into_iter().flatten().min();
        if queued.is_none() && !crate::platform::wake::wait_readable_until(fd, until) {
            // A held key repeats.
            let now = std::time::Instant::now();
            if let Some(key) = keys.repeat.due(now) {
                dbg(format_args!("repeat key {key}"));
                let flow = keys.key(
                    keymap.as_ref(),
                    (mods_mask, mods_group),
                    (key, keys::Stroke::Repeat),
                    now,
                    &mut |e| handler(e, find(&windows, keyboard_focus)),
                );
                if flow == ControlFlow::Exit {
                    break;
                }
            }
            // Every window hears the wake, to bring itself up to date.
            if crate::platform::wake::take(std::time::Instant::now())
                && windows
                    .iter()
                    .any(|w| handler(Event::Wake, w) == ControlFlow::Exit)
            {
                break;
            }
            continue;
        }
        let (object, opcode, args) = {
            let mut conn = shared.lock().unwrap();
            let message = match queued {
                Some(message) => message,
                None => conn.recv().map_err(os)?,
            };
            // A drag entering names the surface it's over.
            if message.1 == WL_DATA_DEVICE_ENTER
                && conn.clip.device != 0
                && message.0 == conn.clip.device
                && let Some(s) = message.2.get(4..8)
            {
                drag_focus = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
            }
            // A GPU frame's buffer released, the formats for them.
            if dmabuf::handle(&mut conn, message.0, message.1, &message.2, false) {
                continue;
            }
            if clipboard::handle(&mut conn, message.0, message.1, &message.2) {
                let dnd = std::mem::take(&mut conn.clip.dnd);
                drop(conn);
                let win = find(&windows, drag_focus);
                if deliver_dnd(&shared, win, dnd, &mut handler) == ControlFlow::Exit {
                    break;
                }
                continue;
            }
            message
        };
        let first_word = args
            .get(0..4)
            .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let ours = |surface: u32| windows.iter().any(|w| w.surface == surface);
        // Input-method updates for the focused text field.
        let ime_surface = if ours(first_word) { first_word } else { 0 };
        let ime = text_input::handle(
            &mut shared.lock().unwrap(),
            object,
            opcode,
            &args,
            ime_surface,
        );
        if let Some(events) = ime {
            let win = find(&windows, keyboard_focus);
            if events
                .into_iter()
                .any(|ime| handler(Event::Ime(ime), win) == ControlFlow::Exit)
            {
                break;
            }
            continue;
        }
        // The compositor is ready for the next animation frame: it arrives as
        // a wake once this loop goes back to waiting. And it drew the window
        // the callback was for, so that shows.
        if opcode == WL_CALLBACK_DONE {
            let shown = shared.lock().unwrap().frames.done(object);
            let clock = frame_callback_done(object, opcode);
            if let Some(win) = shown.and_then(|s| windows.iter().find(|w| w.surface == s))
                && win.set_stalled(false, &mut handler) == ControlFlow::Exit
            {
                break;
            }
            if clock || shown.is_some() {
                continue;
            }
        }
        // An output's current mode: its refresh paces the fallback timer.
        if opcode == WL_OUTPUT_MODE && outputs.iter().any(|(id, _)| *id == object) {
            output_mode(&args);
        }
        // The locked pointer's motion, or the lock ending.
        let lock = shared.lock().unwrap().lock.event(object, opcode, &args);
        if let Some((surface, event)) = lock {
            let event = match event {
                pointer::LockEvent::Motion(dx, dy) => {
                    crate::platform::set_pointer_modifiers(wl_modifiers(
                        mods_mask,
                        keymap.as_ref(),
                    ));
                    Event::PointerDelta { dx, dy }
                }
                pointer::LockEvent::Unlocked => Event::PointerLockLost,
            };
            if handler(event, find(&windows, surface)) == ControlFlow::Exit {
                break;
            }
            continue;
        }
        // Decoration modes and activation tokens.
        {
            let mut conn = shared.lock().unwrap();
            if (toplevel::use_decor_of(&mut conn, object)
                && decor::handle(&mut conn, object, opcode, &args))
                || attention::handle(&mut conn, object, opcode, &args)
                || backdrop::handle(&mut conn, object, opcode, &args)
            {
                let _ = conn.stream.flush();
                continue;
            }
        }
        // The compositor's preferred (fractional) scale for a window: render
        // at the new resolution.
        let preferred = fractional::preferred(&shared.lock().unwrap(), object, opcode, &args);
        if let Some((surface, scale)) = preferred {
            let Some(win) = windows.iter().find(|w| w.surface == surface) else {
                continue;
            };
            if win.scale.get() != scale {
                dbg(format_args!("fractional scale {scale}"));
                win.scale.set(scale);
                win.set_logical(win.logical.get());
                if handler(Event::ScaleFactorChanged(ScaleFactor::new(scale)), win)
                    == ControlFlow::Exit
                    || handler(Event::Resized(win.size.get()), win) == ControlFlow::Exit
                    || handler(Event::RedrawRequested, win) == ControlFlow::Exit
                {
                    return Ok(());
                }
            }
            continue;
        }
        // Moving to another output, or an output's scale changing, means rendering
        // at a new resolution (where the scale isn't the compositor's
        // preferred one, which says it all).
        let entered = opcode == WL_SURFACE_ENTER && ours(object);
        let rescaled = opcode == WL_OUTPUT_SCALE && outputs.iter().any(|(id, _)| *id == object);
        if entered || rescaled {
            if entered {
                find(&windows, object).output.set(Some(first_word));
            } else if let Some(entry) = outputs.iter_mut().find(|(id, _)| *id == object) {
                entry.1 = first_word.max(1);
            }
            if shared.lock().unwrap().fractional.enabled() {
                continue;
            }
            for win in &windows {
                let scale = outputs
                    .iter()
                    .find(|(id, _)| Some(*id) == win.output.get())
                    .map_or(1, |(_, scale)| *scale);
                if win.scale.get() == scale as f64 {
                    continue;
                }
                dbg(format_args!("buffer scale {scale}"));
                shared.lock().unwrap().buffer_scale = scale;
                win.scale.set(scale as f64);
                win.set_logical(win.logical.get());
                if handler(Event::Resized(win.size.get()), win) == ControlFlow::Exit
                    || handler(Event::RedrawRequested, win) == ControlFlow::Exit
                {
                    return Ok(());
                }
            }
            continue;
        }
        if Some(object) == seat && opcode == WL_SEAT_CAPABILITIES {
            let caps = u32::from_le_bytes([args[0], args[1], args[2], args[3]]);
            dbg(format_args!("seat capabilities: {caps}"));
            let mut conn = shared.lock().unwrap();
            if caps & WL_SEAT_CAP_KEYBOARD != 0 {
                if keyboard.is_none() {
                    let kbd = conn.new_id();
                    let mut a = Vec::new();
                    arg_u32(&mut a, kbd);
                    if conn.send(seat.unwrap(), WL_SEAT_GET_KEYBOARD, &a).is_ok() {
                        keyboard = Some(kbd);
                        dbg(format_args!("keyboard={kbd} (caps={caps})"));
                    }
                }
            } else if let Some(old) = keyboard.take() {
                old_keyboards.push(old);
                // The keyboard went away (e.g. a virtual keyboard was destroyed).
                // The compositor makes the wl_keyboard inert on capability loss,
                // so we simply drop our reference (and its keymap) and acquire a
                // fresh one if the capability returns — sending an explicit
                // release races the compositor's own teardown and can error.
                keymap = None;
                mods_mask = 0;
                mods_group = 0;
                keys.reset();
                dbg(format_args!("keyboard dropped (caps={caps})"));
            }
            let change = pointer::seat_pointer(pointer.is_some(), caps & WL_SEAT_CAP_POINTER != 0);
            if change == pointer::SeatPointer::Drop {
                // The seat's last pointer went away (a mouse unplugged, a
                // virtual pointer destroyed): the compositor made our
                // wl_pointer inert, so one that comes back needs a fresh
                // wl_pointer, or the app never hears from it again. As for
                // the keyboard, no release (it races the teardown).
                pointer = None;
                conn.pointer = None;
                conn.enter_serial = None;
                conn.cursor_device = None;
                axes = pointer::Axes::default();
                let locked = conn.lock.active.map(|(_, _, surface)| surface);
                if let Some(surface) = locked {
                    conn.set_pointer_lock(surface, false);
                }
                drop(conn);
                dbg(format_args!("pointer dropped (caps={caps})"));
                // The hover ends with it, and a lock it held.
                if handler(Event::PointerLeft, find(&windows, pointer_focus)) == ControlFlow::Exit
                    || locked.is_some_and(|surface| {
                        handler(Event::PointerLockLost, find(&windows, surface))
                            == ControlFlow::Exit
                    })
                {
                    break;
                }
                continue;
            }
            if change == pointer::SeatPointer::Get {
                let ptr = conn.new_id();
                let mut a = Vec::new();
                arg_u32(&mut a, ptr);
                if conn.send(seat.unwrap(), WL_SEAT_GET_POINTER, &a).is_ok() {
                    pointer = Some(ptr);
                    conn.pointer = Some(ptr);
                    dbg(format_args!("pointer={ptr} (caps={caps})"));
                    if let Some(manager) = cursor_shape_manager {
                        let device = conn.new_id();
                        let mut a = Vec::new();
                        arg_u32(&mut a, device);
                        arg_u32(&mut a, ptr);
                        if conn.send(manager, CURSOR_SHAPE_GET_POINTER, &a).is_ok() {
                            conn.cursor_device = Some(device);
                        }
                    }
                }
            }
        } else if Some(object) == pointer
            && (opcode == WL_POINTER_ENTER || opcode == WL_POINTER_MOTION)
        {
            // enter: serial, surface, x, y. motion: time, x, y. Both end in two
            // wl_fixed coordinates.
            let n = args.len();
            if opcode == WL_POINTER_ENTER {
                if let Some(s) = args.get(4..8) {
                    pointer_focus = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
                }
                // The compositor resets the cursor on enter; set ours again.
                let serial = u32::from_le_bytes([args[0], args[1], args[2], args[3]]);
                let mut conn = shared.lock().unwrap();
                toplevel::use_decor(&mut conn, find(&windows, pointer_focus).toplevel);
                conn.enter_serial = Some(serial);
                conn.apply_cursor();
            }
            let x = u32::from_le_bytes([args[n - 8], args[n - 7], args[n - 6], args[n - 5]]);
            let y = u32::from_le_bytes([args[n - 4], args[n - 3], args[n - 2], args[n - 1]]);
            pointer_pos = Point::new(fixed_to_f64(x), fixed_to_f64(y));
            crate::platform::set_pointer_modifiers(wl_modifiers(mods_mask, keymap.as_ref()));
            // Over decorations Stipple draws, the pointer is theirs.
            let win = find(&windows, pointer_focus);
            let motion = {
                let mut conn = shared.lock().unwrap();
                toplevel::use_decor(&mut conn, win.toplevel);
                let motion = conn.decor.motion(pointer_pos, win.logical.get());
                conn.apply_cursor();
                motion
            };
            let mut events = Vec::new();
            if motion.left_content {
                events.push(Event::PointerLeft);
            }
            if let Some(position) = motion.forward {
                events.push(Event::PointerMoved { position });
            }
            if motion.redraw {
                win.refresh_decorations();
                events.push(Event::RedrawRequested);
            }
            if events
                .into_iter()
                .any(|event| handler(event, win) == ControlFlow::Exit)
            {
                break;
            }
        } else if Some(object) == pointer && opcode == WL_POINTER_BUTTON {
            // serial, time, button(evdev), state(0 released / 1 pressed).
            let serial = u32::from_le_bytes([args[0], args[1], args[2], args[3]]);
            let button = u32::from_le_bytes([args[8], args[9], args[10], args[11]]);
            let pressed = u32::from_le_bytes([args[12], args[13], args[14], args[15]]) == 1;
            {
                let mut conn = shared.lock().unwrap();
                conn.clip.serial = serial;
                // A drag out of the app cites the press that began it; a
                // new press means the last one is over.
                conn.clip.press_serial = pressed.then_some(serial);
                if pressed {
                    clipboard::drag_out::end(&mut conn);
                }
            }
            // A press on the decorations moves, resizes or clicks their
            // buttons; one on the content is the app's.
            let win = find(&windows, pointer_focus);
            let press = {
                let mut conn = shared.lock().unwrap();
                toplevel::use_decor(&mut conn, win.toplevel);
                let logical = win.logical.get();
                let press = decor::button(&mut conn, pointer_pos, logical, button, pressed, serial);
                let _ = conn.stream.flush();
                press
            };
            let position = match press {
                decor::Press::Forward(position) => position,
                decor::Press::Close => {
                    if handler(Event::CloseRequested, win) == ControlFlow::Exit {
                        break;
                    }
                    continue;
                }
                decor::Press::Redraw => {
                    win.refresh_decorations();
                    if handler(Event::RedrawRequested, win) == ControlFlow::Exit {
                        break;
                    }
                    continue;
                }
                decor::Press::Done => continue,
            };
            let state = if pressed {
                ButtonState::Pressed
            } else {
                ButtonState::Released
            };
            crate::platform::set_pointer_modifiers(wl_modifiers(mods_mask, keymap.as_ref()));
            if handler(
                Event::PointerButton {
                    button: pointer_button(button),
                    state,
                    position,
                },
                win,
            ) == ControlFlow::Exit
            {
                break;
            }
        } else if Some(object) == pointer && opcode == pointer::WL_POINTER_LEAVE {
            dbg(format_args!("pointer left"));
            let win = find(&windows, pointer_focus);
            let redraw = {
                let mut conn = shared.lock().unwrap();
                toplevel::use_decor(&mut conn, win.toplevel);
                conn.decor.leave()
            };
            if redraw {
                win.refresh_decorations();
            }
            if handler(Event::PointerLeft, win) == ControlFlow::Exit
                || (redraw && handler(Event::RedrawRequested, win) == ControlFlow::Exit)
            {
                break;
            }
        } else if Some(object) == pointer && opcode == WL_POINTER_AXIS_DISCRETE {
            // axis(4), discrete(4: signed notches).
            let axis = u32::from_le_bytes([args[0], args[1], args[2], args[3]]);
            let steps = i32::from_le_bytes([args[4], args[5], args[6], args[7]]);
            axes.discrete(axis, steps);
        } else if Some(object) == pointer && opcode == pointer::WL_POINTER_AXIS_SOURCE {
            axes.source(u32::from_le_bytes([args[0], args[1], args[2], args[3]]));
        } else if Some(object) == pointer && opcode == pointer::WL_POINTER_FRAME {
            axes.frame();
        } else if Some(object) == pointer
            && (opcode == WL_POINTER_AXIS || opcode == pointer::WL_POINTER_AXIS_STOP)
        {
            // axis: time(4), axis(4: 0 vertical, 1 horizontal), value(wl_fixed).
            // axis_stop: time(4), axis(4).
            let delta = if opcode == WL_POINTER_AXIS {
                let axis = u32::from_le_bytes([args[4], args[5], args[6], args[7]]);
                let value = u32::from_le_bytes([args[8], args[9], args[10], args[11]]);
                axes.axis(axis, value)
            } else {
                axes.stop()
            };
            crate::platform::set_pointer_modifiers(wl_modifiers(mods_mask, keymap.as_ref()));
            // The wheel over the decorations Stipple draws isn't the app's.
            let win = find(&windows, pointer_focus);
            let on_decor = {
                let mut conn = shared.lock().unwrap();
                toplevel::use_decor(&mut conn, win.toplevel);
                conn.decor.pointer_on_decorations()
            };
            if let Some(delta) = delta.filter(|_| !on_decor)
                && handler(Event::Scroll { delta }, win) == ControlFlow::Exit
            {
                break;
            }
        } else if opcode == 0
            && let Some(win) = windows.iter().find(|w| w.exported == Some(object))
        {
            if let Some((handle, _)) = read_str(&args, 0) {
                let _ = win.portal_parent.set(format!("wayland:{handle}"));
            }
        } else if object == wm_base && opcode == XDG_WM_BASE_PING {
            let serial = u32::from_le_bytes([args[0], args[1], args[2], args[3]]);
            let mut a = Vec::new();
            arg_u32(&mut a, serial);
            let mut conn = shared.lock().unwrap();
            let _ = conn.send(wm_base, XDG_WM_BASE_PONG, &a);
            let _ = conn.stream.flush();
        } else if let Some(win) = windows
            .iter()
            .find(|w| w.xdg_surface == object && opcode == XDG_SURFACE_CONFIGURE)
        {
            {
                let mut conn = shared.lock().unwrap();
                let mut a = Vec::new();
                arg_u32(&mut a, first_word);
                let _ = conn.send(win.xdg_surface, XDG_SURFACE_ACK_CONFIGURE, &a);
            }
            win.configured.set(true);
            // Apply the size from the toplevel.configure this one completes:
            // the window's, of which the content is what our title bar (if
            // any) leaves.
            let content = win.pending_size.take().map(|window| {
                let mut conn = shared.lock().unwrap();
                toplevel::use_decor(&mut conn, win.toplevel);
                conn.decor.content_size(window)
            });
            if let Some(size) = content.filter(|s| *s != win.logical.get()) {
                win.set_logical(size);
                if handler(Event::Resized(win.size.get()), win) == ControlFlow::Exit {
                    break;
                }
            }
            let state = win.pending_state.get();
            if state == (false, false) {
                win.normal.set(win.logical.get());
            }
            if state != win.state.get() {
                win.state.set(state);
                crate::platform::window::debug_window(format_args!(
                    "state {:#x} maximized={} minimized=false fullscreen={}",
                    win.surface, state.0, state.1
                ));
                if handler(Event::WindowChanged, win) == ControlFlow::Exit {
                    break;
                }
            }
            // Suspended: nothing of it shows, and no frame callbacks come.
            let suspended = win.pending_suspended.get();
            let mut visibility = win.visibility.get();
            if visibility.resumes(suspended) {
                // The compositor says it shows: time its callback afresh.
                let now = std::time::Instant::now();
                shared.lock().unwrap().frames.shown(win.surface, now);
            }
            let change = visibility.set_suspended(suspended);
            win.visibility.set(visibility);
            if let Some(hidden) = change
                && win.report_hidden(hidden, "suspended", &mut handler) == ControlFlow::Exit
            {
                break;
            }
            // Paint the frame for this configure (and the decorations over
            // a GPU frame, whose focus may have changed).
            win.refresh_decorations();
            if handler(Event::RedrawRequested, win) == ControlFlow::Exit {
                break;
            }
            // Launched with a token: once the first window shows, the
            // compositor focuses it as the launch's (past its focus-stealing
            // prevention).
            if let Some(token) = startup_token.take() {
                let mut conn = shared.lock().unwrap();
                let used = attention::activate_with(&mut conn, &token, win.surface);
                let _ = conn.stream.flush();
                dbg(format_args!("startup activation token used={used}"));
            }
        } else if let Some(win) = windows
            .iter()
            .find(|w| w.toplevel == object && opcode == XDG_TOPLEVEL_CONFIGURE)
        {
            // width, height, states[]: a 0 size means "client picks".
            let configure = toplevel::parse_configure(&args);
            dbg(format_args!("toplevel configure {configure:?}"));
            win.pending_state
                .set((configure.maximized, configure.fullscreen));
            win.pending_suspended.set(configure.suspended);
            let states = decor::configure_states(&args);
            let focus = {
                let mut conn = shared.lock().unwrap();
                toplevel::use_decor(&mut conn, win.toplevel);
                // Whether the window is active (`activated`) is its focus.
                let focus = conn.decor.set_states(&states);
                win.pending_size.set(Some(configure.size.unwrap_or_else(|| {
                    // The client picks: keep the content's size (the title
                    // bar may have come or gone), or, leaving maximized or
                    // fullscreen, go back to the size it had before.
                    let title = conn.decor.title_height() as u32;
                    let logical = if configure.maximized || configure.fullscreen {
                        win.logical.get()
                    } else {
                        win.normal.get()
                    };
                    PhysicalSize::new(logical.width, logical.height + title)
                })));
                focus
            };
            if let Some(focused) = focus {
                dbg(format_args!("focus {focused}"));
                // A held key stops repeating when the window loses focus.
                if !focused {
                    keys.reset();
                } else {
                    // The user looked: no longer urgent on the launcher.
                    crate::platform::shell::launcher::focused();
                }
                if handler(Event::FocusChanged(focused), win) == ControlFlow::Exit {
                    break;
                }
            }
        } else if let Some(win) = windows
            .iter()
            .find(|w| w.toplevel == object && opcode == XDG_TOPLEVEL_CLOSE)
        {
            // The app may keep the window (and ask the user first).
            if handler(Event::CloseRequested, win) == ControlFlow::Exit {
                break;
            }
        } else if old_keyboards.contains(&object) {
            if opcode == WL_KEYBOARD_KEYMAP
                && let Some(fd) = shared.lock().unwrap().fds.pop_front()
            {
                unsafe { close(fd) };
            }
        } else if Some(object) == keyboard && opcode == WL_KEYBOARD_KEYMAP {
            // format(4), [fd via ancillary], size(4). Format 1 = XKB_V1 text.
            let format = u32::from_le_bytes([args[0], args[1], args[2], args[3]]);
            let size = u32::from_le_bytes([args[4], args[5], args[6], args[7]]) as usize;
            let fd = shared.lock().unwrap().fds.pop_front();
            if let (1, Some(fd)) = (format, fd) {
                keymap = read_keymap(fd, size);
                dbg(format_args!(
                    "keymap parsed: {} keys, {} types",
                    keymap.as_ref().map_or(0, |m| m.keys.len()),
                    keymap.as_ref().map_or(0, |m| m.types.len())
                ));
            } else if let Some(fd) = fd {
                unsafe { close(fd) };
            }
        } else if Some(object) == keyboard && opcode == WL_KEYBOARD_KEY {
            // serial(4), time(4), key(4 evdev), state(4: 1 = pressed). A copy
            // cites the serial of the key that made it.
            shared.lock().unwrap().clip.serial =
                u32::from_le_bytes([args[0], args[1], args[2], args[3]]);
            let key = u32::from_le_bytes([args[8], args[9], args[10], args[11]]);
            let pressed = u32::from_le_bytes([args[12], args[13], args[14], args[15]]) == 1;
            dbg(format_args!(
                "raw key {key} pressed={pressed} sym={:?}",
                keymap
                    .as_ref()
                    .and_then(|m| m.sym(key + 8, mods_mask, mods_group))
            ));
            // Prefer the compositor's keymap (xkb keycode = evdev + 8); fall back
            // to the layout-independent evdev table when none was parsed. The
            // key goes out raw first, then through compose or as itself.
            let now = std::time::Instant::now();
            let stroke = if pressed {
                keys::Stroke::Press
            } else {
                keys::Stroke::Release
            };
            let mods = (mods_mask, mods_group);
            let flow = keys.key(keymap.as_ref(), mods, (key, stroke), now, &mut |e| {
                dbg(format_args!("key {key} pressed={pressed} -> {e:?}"));
                handler(e, find(&windows, keyboard_focus))
            });
            if flow == ControlFlow::Exit {
                break;
            }
        } else if Some(object) == keyboard && opcode == WL_KEYBOARD_MODIFIERS {
            // serial, mods_depressed, mods_latched, mods_locked, group.
            let word =
                |i: usize| u32::from_le_bytes([args[i], args[i + 1], args[i + 2], args[i + 3]]);
            mods_mask = word(4) | word(8) | word(12);
            mods_group = word(16);
            dbg(format_args!("modifiers {mods_mask:#x}, group {mods_group}"));
        } else if Some(object) == keyboard && opcode == WL_KEYBOARD_LEAVE {
            // Focus left the surface: keys held now are released elsewhere.
            keys.reset();
            shared.lock().unwrap().attention.keyboard_focus = None;
            dbg(format_args!("keyboard leave"));
        } else if Some(object) == keyboard && opcode == WL_KEYBOARD_REPEAT_INFO {
            // rate (keys per second, 0 = off), delay (ms).
            let word =
                |i: usize| i32::from_le_bytes([args[i], args[i + 1], args[i + 2], args[i + 3]]);
            keys.repeat.set_info(word(0), word(4));
            dbg(format_args!(
                "repeat info: {}/s after {} ms",
                word(0),
                word(4)
            ));
        } else if Some(object) == keyboard {
            // enter (1): serial, surface, keys. Keys go to that window; the
            // window's focus is its toplevel's `activated` state, which a seat
            // without a keyboard has too.
            if opcode == WL_KEYBOARD_ENTER
                && let Some(s) = args.get(4..8)
            {
                keyboard_focus = u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
                shared.lock().unwrap().attention.keyboard_focus = Some(keyboard_focus);
            }
            dbg(format_args!("keyboard event {opcode}"));
        } else if object == WL_DISPLAY && opcode == WL_DISPLAY_ERROR {
            return Err(PlatformError::Os(format!(
                "wl_display error: {}",
                display_error(&args)
            )));
        }
    }
    Ok(())
}

/// `wl_keyboard.enter` and `wl_data_device.enter`.
const WL_KEYBOARD_ENTER: u16 = 1;
const WL_DATA_DEVICE_ENTER: u16 = 1;

/// The window with this surface, or else the first.
fn find(windows: &[WaylandWindow], surface: u32) -> &WaylandWindow {
    windows
        .iter()
        .find(|w| w.surface == surface)
        .unwrap_or(&windows[0])
}

/// Take up what the handler asked of the windows: adopt the ones it opened
/// (unfocused until the compositor activates them), destroy the ones it
/// closed, and resize the ones it resized (where the compositor leaves the
/// size to the window).
fn settle<H>(
    shared: &Shared,
    reg: &Rc<RefCell<toplevel::Reg>>,
    windows: &mut Vec<WaylandWindow>,
    handler: &mut H,
) -> ControlFlow
where
    H: FnMut(Event, &dyn Window) -> ControlFlow,
{
    let (opened, closed, resized, redraw) = {
        let mut r = reg.borrow_mut();
        (
            std::mem::take(&mut r.opened),
            std::mem::take(&mut r.closed),
            std::mem::take(&mut r.resized),
            std::mem::take(&mut r.redraw),
        )
    };
    for win in opened {
        windows.push(win);
        let win = windows.last().expect("just pushed");
        if handler(Event::FocusChanged(false), win) == ControlFlow::Exit {
            return ControlFlow::Exit;
        }
    }
    for surface in closed {
        if let Some(pos) = windows.iter().position(|w| w.surface == surface) {
            let win = windows.remove(pos);
            // The GPU renderer lets go of the window's buffers first.
            if let Some(sink) = win.gpu.borrow().as_deref() {
                crate::app_gpu::release_gpu_layer(crate::platform::GpuLayer::Wayland {
                    surface,
                    sink,
                });
            }
            let mut conn = shared.lock().unwrap();
            win.content.borrow_mut().destroy(&mut conn);
            conn.frames.forget(win.surface);
            toplevel::destroy(&mut conn, win.objects());
        }
    }
    for (surface, size) in resized {
        let Some(win) = windows.iter().find(|w| w.surface == surface) else {
            continue;
        };
        if win.state.get() != (false, false) {
            continue; // maximized or fullscreen: the compositor's size holds
        }
        let logical = PhysicalSize::new(
            size.width.round().max(1.0) as u32,
            size.height.round().max(1.0) as u32,
        );
        win.set_logical(logical);
        if handler(Event::Resized(win.size.get()), win) == ControlFlow::Exit
            || handler(Event::RedrawRequested, win) == ControlFlow::Exit
        {
            return ControlFlow::Exit;
        }
    }
    for surface in redraw {
        if let Some(win) = windows.iter().find(|w| w.surface == surface)
            && handler(Event::RedrawRequested, win) == ControlFlow::Exit
        {
            return ControlFlow::Exit;
        }
    }
    ControlFlow::Wait
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decode a message header `[object][size<<16|opcode]` as the wire encodes it.
    fn decode_header(msg: &[u8]) -> (u32, u32, u16) {
        let object = u32::from_le_bytes([msg[0], msg[1], msg[2], msg[3]]);
        let word = u32::from_le_bytes([msg[4], msg[5], msg[6], msg[7]]);
        (object, word >> 16, (word & 0xffff) as u16)
    }

    #[test]
    fn message_header_packs_size_and_opcode() {
        // get_registry(new_id=2): one u32 arg → size 12, opcode 1 on object 1.
        let mut msg = Vec::new();
        msg.extend_from_slice(&WL_DISPLAY.to_le_bytes());
        let mut args = Vec::new();
        arg_u32(&mut args, 2);
        let size = (8 + args.len()) as u32;
        msg.extend_from_slice(&((size << 16) | WL_DISPLAY_GET_REGISTRY as u32).to_le_bytes());
        msg.extend_from_slice(&args);
        let (object, sz, opcode) = decode_header(&msg);
        assert_eq!((object, sz, opcode), (1, 12, 1));
        assert_eq!(msg.len(), 12);
    }

    #[test]
    fn string_arg_pads_to_four_bytes() {
        let mut buf = Vec::new();
        arg_str(&mut buf, "wl_shm"); // len 6 + NUL = 7 → padded to 8 bytes of text
        // 4 (length) + 8 (padded "wl_shm\0") = 12 bytes, length field = 7.
        assert_eq!(buf.len(), 12);
        assert_eq!(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]), 7);
        assert!(buf.len().is_multiple_of(4));
        // Round-trips through read_str, leaving the offset at the padded end.
        let (s, next) = read_str(&buf, 0).unwrap();
        assert_eq!(s, "wl_shm");
        assert_eq!(next, 12);
    }

    #[test]
    fn read_str_parses_a_registry_global() {
        // name(uint) + interface(string) + version(uint), as wl_registry.global.
        let mut args = Vec::new();
        arg_u32(&mut args, 42);
        arg_str(&mut args, "xdg_wm_base");
        arg_u32(&mut args, 3);
        let name = u32::from_le_bytes([args[0], args[1], args[2], args[3]]);
        let (iface, next) = read_str(&args, 4).unwrap();
        let version =
            u32::from_le_bytes([args[next], args[next + 1], args[next + 2], args[next + 3]]);
        assert_eq!((name, iface.as_str(), version), (42, "xdg_wm_base", 3));
    }

    #[test]
    fn icon_is_square_premultiplied_argb() {
        let mut icon = Pixmap::new(PhysicalSize::new(2, 1));
        icon.as_bytes_mut()
            .copy_from_slice(&[255, 0, 0, 255, 0, 255, 0, 128]);
        let (side, bytes) = icon_argb(&icon);
        assert_eq!(side, 2);
        // The 2x1 icon fills row 0 of the 2x2 square (premultiplied BGRA);
        // row 1 is transparent padding.
        assert_eq!(&bytes[..8], &[0, 0, 255, 255, 0, 128, 0, 128]);
        assert_eq!(&bytes[8..], &[0; 8]);
    }

    #[test]
    fn cursor_shapes_and_size_args() {
        assert_eq!(cursor_shape(CursorIcon::Text), 9);
        assert_eq!(cursor_shape(CursorIcon::NwseResize), 29);
        assert_eq!(size_args(None), vec![0; 8]);
        assert_eq!(
            size_args(Some(Size::new(320.0, 240.0))),
            [320u32.to_le_bytes(), 240u32.to_le_bytes()].concat()
        );
    }

    #[test]
    fn xrgb_swizzle_drops_alpha() {
        let mut dst = [0u8; 8];
        rgba_to_xrgb(&[10, 20, 30, 255, 1, 2, 3, 128], &mut dst);
        assert_eq!(dst, [30, 20, 10, 0, 3, 2, 1, 0]);
    }

    #[test]
    fn evdev_maps_editing_keys_and_us_text() {
        let none = Modifiers::default();
        let evdev_to_event = |code, pressed| evdev_to_event(code, pressed, none);
        // Layout-independent editing/navigation keys.
        assert!(matches!(
            evdev_to_event(15, true),
            Some(Event::Key {
                code: KeyCode::Tab,
                state: ButtonState::Pressed,
                ..
            })
        ));
        assert!(matches!(
            evdev_to_event(105, true),
            Some(Event::Key {
                code: KeyCode::ArrowLeft,
                ..
            })
        ));
        assert!(matches!(
            evdev_to_event(28, false),
            Some(Event::Key {
                code: KeyCode::Enter,
                state: ButtonState::Released,
                ..
            })
        ));
        // US-QWERTY text on press; nothing on release.
        assert_eq!(evdev_to_event(30, true), Some(Event::Text("a".into()))); // KEY_A
        assert_eq!(evdev_to_event(57, true), Some(Event::Text(" ".into()))); // KEY_SPACE
        assert_eq!(evdev_to_event(30, false), None);
        assert_eq!(evdev_to_event(0, true), None);
    }

    #[test]
    fn evdev_maps_new_keys_and_modifiers() {
        let key = |code| match evdev_to_event(code, true, Modifiers::default()) {
            Some(Event::Key { code, .. }) => Some(code),
            _ => None,
        };
        assert_eq!(key(104), Some(KeyCode::PageUp));
        assert_eq!(key(109), Some(KeyCode::PageDown));
        assert_eq!(key(110), Some(KeyCode::Insert));
        assert_eq!(key(59), Some(KeyCode::F1));
        assert_eq!(key(68), Some(KeyCode::F10));
        assert_eq!(key(87), Some(KeyCode::F11));
        assert_eq!(key(88), Some(KeyCode::F12));
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        assert_eq!(
            evdev_to_event(30, true, shift),
            Some(Event::Text("A".into()))
        );
        let ctrl = Modifiers {
            ctrl: true,
            ..Modifiers::default()
        };
        assert_eq!(
            evdev_to_event(46, true, ctrl), // KEY_C
            Some(Event::Key {
                code: KeyCode::Char('c'),
                state: ButtonState::Pressed,
                modifiers: ctrl,
            })
        );
        // Shift-selection needs the modifiers on named keys too.
        assert_eq!(
            evdev_to_event(105, true, shift),
            Some(Event::Key {
                code: KeyCode::ArrowLeft,
                state: ButtonState::Pressed,
                modifiers: shift,
            })
        );
    }

    #[test]
    fn keysyms_given_by_value_become_names() {
        assert_eq!(keysym_canonical_name("0xff09"), "Tab");
        assert_eq!(keysym_canonical_name("0x61"), "a");
        assert_eq!(keysym_canonical_name("0x20"), "space");
        assert_eq!(keysym_canonical_name("0xffbf"), "F2");
        assert_eq!(keysym_canonical_name("0x100263a"), "U263A");
        assert_eq!(keysym_canonical_name("Return"), "Return");
        let ev = keysym_name_to_event(
            &keysym_canonical_name("0x63"),
            true,
            Modifiers {
                ctrl: true,
                ..Default::default()
            },
        );
        assert!(ev.is_some(), "Ctrl+c from a wtype keymap");
    }

    #[test]
    fn parse_xkb_maps_keycodes_to_keysyms() {
        let keymap = "\
xkb_keymap {
xkb_keycodes \"x\" {
    <AC01> = 38;
    <SPCE> = 65;
    <TAB>  = 23;
};
xkb_symbols \"x\" {
    key <AC01> { [ a, A ] };
    key <SPCE> { [ space ] };
    key <TAB>  { [ Tab ] };
};
};";
        let map = parse_xkb(keymap);
        assert_eq!(map.sym(38, 0, 0), Some("a"));
        assert_eq!(map.sym(38, XKB_SHIFT, 0), Some("A"));
        assert_eq!(map.sym(65, 0, 0), Some("space"));
        assert_eq!(map.sym(23, 0, 0), Some("Tab"));
        // No modifier_map: Alt and the logo key default to Mod1 and Mod4.
        assert_eq!((map.alt_mask, map.meta_mask), (XKB_MOD1, XKB_MOD4));
        // Standard key names at evdev codes: a real keyboard's keymap.
        assert!(map.evdev_keycodes);
        let none = Modifiers::default();
        let keysym_name_to_event = |name, pressed| keysym_name_to_event(name, pressed, none);
        // keysym names decode to events.
        assert_eq!(
            keysym_name_to_event("a", true),
            Some(Event::Text("a".into()))
        );
        assert_eq!(
            keysym_name_to_event("space", true),
            Some(Event::Text(" ".into()))
        );
        assert!(matches!(
            keysym_name_to_event("Tab", true),
            Some(Event::Key {
                code: KeyCode::Tab,
                ..
            })
        ));
        assert_eq!(keysym_name_to_event("a", false), None); // text on press only
    }

    #[test]
    fn parse_xkb_reads_levels_blocks_and_modifier_maps() {
        // The shape xkbcommon serializes: multi-line blocks for keys with an
        // explicit type, and modifier_map lines naming keys.
        let keymap = "\
xkb_keymap {
xkb_keycodes \"x\" {
    <TAB>  = 23;
    <AC01> = 38;
    <AE01> = 10;
    <LALT> = 64;
    <LWIN> = 133;
    <PGUP> = 112;
    <FK05> = 71;
};
xkb_symbols \"x\" {
    key <TAB>  {
        type= \"TWO_LEVEL\",
        symbols[Group1]= [             Tab,    ISO_Left_Tab ]
    };
    key  <AC01> {	[               a,               A ] };
    key <AE01> {	[               1,          exclam ] };
    key <LALT> {	[           Alt_L,          Meta_L ] };
    key <LWIN> {
        actions[Group1]= [ SetMods(modifiers=Mod4) ],
        symbols[Group1]= [ Super_L ]
    };
    key <PGUP> {	[           Prior ] };
    key <FK05> {	[              F5,              F5 ] };
    modifier_map Mod1 { <LALT> };
    modifier_map Mod4 { <LWIN> };
};
};";
        let map = parse_xkb(keymap);
        // Shift picks level 2 for printable keys, but Tab stays Tab.
        assert_eq!(map.sym(23, XKB_SHIFT, 0), Some("Tab"));
        assert_eq!(map.sym(10, XKB_SHIFT, 0), Some("exclam"));
        assert_eq!(map.sym(10, XKB_LOCK, 0), Some("1")); // Caps Lock: letters only
        assert_eq!(map.sym(38, XKB_LOCK, 0), Some("A"));
        assert_eq!(map.sym(38, XKB_LOCK | XKB_SHIFT, 0), Some("a"));
        assert_eq!(map.sym(133, 0, 0), Some("Super_L")); // not the actions list
        assert_eq!(map.sym(112, 0, 0), Some("Prior"));
        assert_eq!((map.alt_mask, map.meta_mask), (XKB_MOD1, XKB_MOD4));

        // A keymap that puts the logo key on Mod3.
        let moved = keymap.replace("modifier_map Mod4", "modifier_map Mod3");
        let moved = parse_xkb(&moved);
        assert_eq!(moved.meta_mask, 1 << 5);
        assert!(wl_modifiers(1 << 5, Some(&moved)).meta);
        assert!(!wl_modifiers(XKB_MOD4, Some(&moved)).meta);

        // wl_keyboard.modifiers bits → Modifiers.
        assert_eq!(
            wl_modifiers(XKB_SHIFT | XKB_CONTROL | XKB_MOD1 | XKB_MOD4, Some(&map)),
            Modifiers {
                shift: true,
                ctrl: true,
                alt: true,
                meta: true,
            }
        );
        assert_eq!(
            wl_modifiers(XKB_LOCK | (1 << 4), None),
            Modifiers::default()
        );

        // Named keys, and Ctrl+printable as a shortcut.
        let ctrl = Modifiers {
            ctrl: true,
            ..Modifiers::default()
        };
        assert!(matches!(
            keysym_name_to_event("Prior", true, ctrl),
            Some(Event::Key {
                code: KeyCode::PageUp,
                modifiers,
                ..
            }) if modifiers == ctrl
        ));
        assert!(matches!(
            keysym_name_to_event("F5", true, Modifiers::default()),
            Some(Event::Key {
                code: KeyCode::F5,
                ..
            })
        ));
        assert_eq!(
            keysym_name_to_event("v", true, ctrl),
            Some(Event::Key {
                code: KeyCode::Char('v'),
                state: ButtonState::Pressed,
                modifiers: ctrl,
            })
        );
        assert_eq!(
            keysym_name_to_event("exclam", true, Modifiers::default()),
            Some(Event::Text("!".into()))
        );
        assert_eq!(
            keysym_name_to_event("U20AC", true, Modifiers::default()),
            Some(Event::Text("\u{20ac}".into()))
        );
        // Named Latin-1 and other legacy keysyms type their character too.
        assert_eq!(
            keysym_name_to_event("eacute", true, Modifiers::default()),
            Some(Event::Text("é".into()))
        );
        assert_eq!(
            keysym_name_to_event("Cyrillic_a", true, Modifiers::default()),
            Some(Event::Text("а".into()))
        );
        // Dead keys type nothing by themselves: compose handles them.
        assert_eq!(
            keysym_name_to_event("dead_acute", true, Modifiers::default()),
            None
        );
        // The values the compose table matches on.
        assert_eq!(keysym_value("dead_acute"), Some(0xfe51));
        assert_eq!(keysym_value("é"), Some(0xe9));
        assert_eq!(keysym_value("€"), Some(0x0100_20ac));
        assert_eq!(keysym_value("Multi_key"), Some(0xff20));
    }

    /// The keypad as xkbcommon serializes it: with Num Lock off (Mod2 not
    /// locked) its keys are the main block's navigation keys (KP_Prior is
    /// PageUp, KP_Begin Clear); with Num Lock on, digits that type, Shift
    /// giving the navigation key back. A keymap binding Num Lock elsewhere
    /// says so in its modifier map; one that came by value (a virtual
    /// keyboard's) names the keypad's keysyms. With no keymap, the evdev
    /// codes do the same by Mod2.
    #[test]
    fn the_keypad_without_num_lock_is_navigation_keys() {
        let keymap = "\
xkb_keymap {
xkb_keycodes \"x\" {
    <KP9>  = 81;
    <KP5>  = 84;
    <KPDL> = 91;
    <NMLK> = 77;
};
xkb_symbols \"x\" {
    key  <KP9> {	[        KP_Prior,            KP_9 ] };
    key  <KP5> {	[        KP_Begin,            KP_5 ] };
    key <KPDL> {	[       KP_Delete,      KP_Decimal ] };
    key <NMLK> {	[        Num_Lock ] };
    modifier_map Mod2 { <NMLK> };
};
};";
        let map = parse_xkb(keymap);
        assert_eq!(map.num_mask, XKB_MOD2);
        assert_eq!(map.sym(81, 0, 0), Some("KP_Prior"));
        assert_eq!(map.sym(81, XKB_MOD2, 0), Some("KP_9"));
        assert_eq!(map.sym(81, XKB_MOD2 | XKB_SHIFT, 0), Some("KP_Prior"));
        assert_eq!(map.sym(81, XKB_SHIFT, 0), Some("KP_9"));
        assert_eq!(map.sym(84, 0, 0), Some("KP_Begin"));
        assert_eq!(map.sym(91, XKB_MOD2, 0), Some("KP_Decimal"));
        let none = Modifiers::default();
        let key = |name| match keysym_name_to_event(name, true, none) {
            Some(Event::Key { code, .. }) => Some(code),
            _ => None,
        };
        for (name, code) in [
            ("KP_Prior", KeyCode::PageUp),
            ("KP_Page_Up", KeyCode::PageUp),
            ("KP_Next", KeyCode::PageDown),
            ("KP_Home", KeyCode::Home),
            ("KP_End", KeyCode::End),
            ("KP_Up", KeyCode::ArrowUp),
            ("KP_Down", KeyCode::ArrowDown),
            ("KP_Left", KeyCode::ArrowLeft),
            ("KP_Right", KeyCode::ArrowRight),
            ("KP_Insert", KeyCode::Insert),
            ("KP_Delete", KeyCode::Delete),
            ("KP_Begin", KeyCode::Clear),
            ("KP_Enter", KeyCode::Enter),
        ] {
            assert_eq!(key(name), Some(code), "{name}");
        }
        assert_eq!(
            keysym_name_to_event("KP_9", true, none),
            Some(Event::Text("9".into()))
        );
        assert_eq!(
            keysym_name_to_event("KP_Decimal", true, none),
            Some(Event::Text(".".into()))
        );
        // Num Lock on Mod3.
        let moved = parse_xkb(&keymap.replace("modifier_map Mod2", "modifier_map Mod3"));
        assert_eq!(moved.sym(81, 1 << 5, 0), Some("KP_9"));
        assert_eq!(moved.sym(81, XKB_MOD2, 0), Some("KP_Prior"));
        // By value.
        assert_eq!(keysym_canonical_name("0xff9a"), "KP_Prior");
        assert_eq!(keysym_canonical_name("0xffb9"), "KP_9");
        // No keymap: KEY_KP9 and KEY_KP5 by Num Lock.
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        assert!(matches!(
            evdev_keypad_event(73, true, none, false),
            Some(Event::Key {
                code: KeyCode::PageUp,
                ..
            })
        ));
        assert!(matches!(
            evdev_keypad_event(76, true, none, false),
            Some(Event::Key {
                code: KeyCode::Clear,
                ..
            })
        ));
        assert_eq!(
            evdev_keypad_event(73, true, none, true),
            Some(Event::Text("9".into()))
        );
        assert!(matches!(
            evdev_keypad_event(73, true, shift, true),
            Some(Event::Key {
                code: KeyCode::PageUp,
                ..
            })
        ));
        assert_eq!(evdev_keypad_event(30, true, none, false), None);
    }

    /// Part of a German keymap as xkbcommon serializes it: four levels on
    /// the letters and digits with no type named (xkb gives Q, with its @
    /// and Ω, `FOUR_LEVEL_SEMIALPHABETIC`, and A, with its æ and Æ,
    /// `FOUR_LEVEL_ALPHABETIC`), AltGr (`ISO_Level3_Shift`) on Mod5, and a
    /// key of eight levels with Level 5 on Mod3. Of its types, only
    /// `FOUR_LEVEL` and `FOUR_LEVEL_SEMIALPHABETIC` are written out: the
    /// others are the standard ones Stipple knows without their maps.
    pub(super) const GERMAN_KEYMAP: &str = "\
xkb_keymap {
xkb_keycodes \"evdev+aliases(qwertz)\" {
\tminimum = 8;
\tmaximum = 255;
\t<ESC>                = 9;
\t<AE01>               = 10;
\t<AE11>               = 20;
\t<TAB>                = 23;
\t<AD01>               = 24;
\t<AD03>               = 26;
\t<AD06>               = 29;
\t<AC01>               = 38;
\t<AC02>               = 39;
\t<AC03>               = 40;
\t<SPCE>               = 65;
\t<RALT>               = 108;
\t<LVL3>               = 92;
\t<LVL5>               = 203;
\t<MDSW>               = 204;
};
xkb_types \"complete\" {
\tvirtual_modifiers NumLock,Alt,LevelThree,LevelFive,Meta,Super;
\ttype \"FOUR_LEVEL\" {
\t\tmodifiers= Shift+LevelThree;
\t\tmap[Shift]= 2;
\t\tmap[LevelThree]= 3;
\t\tmap[Shift+LevelThree]= 4;
\t\tlevel_name[1]= \"Base\";
\t\tlevel_name[2]= \"Shift\";
\t\tlevel_name[3]= \"Alt Base\";
\t\tlevel_name[4]= \"Shift Alt\";
\t};
\ttype \"FOUR_LEVEL_SEMIALPHABETIC\" {
\t\tmodifiers= Shift+Lock+LevelThree;
\t\tmap[Shift]= 2;
\t\tmap[Lock]= 2;
\t\tmap[LevelThree]= 3;
\t\tmap[Shift+LevelThree]= 4;
\t\tmap[Lock+LevelThree]= 3;
\t\tpreserve[Lock+LevelThree]= Lock;
\t\tmap[Shift+Lock+LevelThree]= 4;
\t\tpreserve[Shift+Lock+LevelThree]= Lock;
\t\tlevel_name[1]= \"Base\";
\t\tlevel_name[2]= \"Shift\";
\t\tlevel_name[3]= \"Alt Base\";
\t\tlevel_name[4]= \"Shift Alt\";
\t};
};
xkb_symbols \"pc+de+inet(evdev)\" {
\tname[Group1]=\"German\";
\tkey <ESC>                {\t[          Escape ] };
\tkey <AE01>               {\t[               1,          exclam,     onesuperior,      exclamdown ] };
\tkey <AE11>               {\t[          ssharp,        question,       backslash,    questiondown ] };
\tkey <TAB>                {
\t\ttype= \"TWO_LEVEL\",
\t\tsymbols[Group1]= [             Tab,    ISO_Left_Tab ]
\t};
\tkey <AD01>               {\t[               q,               Q,              at,     Greek_OMEGA ] };
\tkey <AD03>               {\t[               e,               E,        EuroSign,        EuroSign ] };
\tkey <AD06>               {
\t\ttype= \"FOUR_LEVEL_ALPHABETIC\",
\t\tsymbols[Group1]= [               z,               Z,       leftarrow,             yen ]
\t};
\tkey <AC01>               {\t[               a,               A,              ae,              AE ] };
\tkey <AC02>               {
\t\ttype= \"TWO_LEVEL\",
\t\tsymbols[Group1]= [               s,               S ]
\t};
\tkey <AC03>               {
\t\ttype[Group1]= \"EIGHT_LEVEL\",
\t\tsymbols[Group1]= [ d, D, U010F, U1E0C, eth, ETH, dstroke, NoSymbol ]
\t};
\tkey <SPCE>               {\t[           space,           space,           space,    nobreakspace ] };
\tkey <RALT>               {
\t\ttype= \"ONE_LEVEL\",
\t\tsymbols[Group1]= [ ISO_Level3_Shift ]
\t};
\tkey <LVL3>               {
\t\ttype= \"ONE_LEVEL\",
\t\tsymbols[Group1]= [ ISO_Level3_Shift ]
\t};
\tkey <LVL5>               {
\t\ttype= \"ONE_LEVEL\",
\t\tsymbols[Group1]= [ ISO_Level5_Shift ]
\t};
\tkey <MDSW>               {
\t\ttype= \"ONE_LEVEL\",
\t\tsymbols[Group1]= [     Mode_switch ]
\t};
\tmodifier_map Mod3 { <LVL5> };
\tmodifier_map Mod5 { <LVL3>, <MDSW> };
};
};";

    /// AltGr's levels: in a German keymap AltGr+Q is @ and AltGr+E €,
    /// Shift with AltGr the fourth level; Caps Lock leaves Q's @ alone (its
    /// type is semi-alphabetic) and turns A's æ into Æ (alphabetic), and a
    /// key's named type wins over its symbols (S is `TWO_LEVEL`: no Caps
    /// Lock). A key of two levels, or a named key, ignores AltGr; Level 5
    /// picks levels 5 to 8 of a key that has them and nothing on one that
    /// hasn't. The key's identity is its level without AltGr.
    #[test]
    fn altgr_and_level_five_pick_their_levels() {
        let map = parse_xkb(GERMAN_KEYMAP);
        let alt_gr = 1 << 7;
        let level5 = 1 << 5;
        assert_eq!((map.level3_mask, map.level5_mask), (alt_gr, level5));
        assert_eq!(map.sym(24, 0, 0), Some("q"));
        assert_eq!(map.sym(24, XKB_SHIFT, 0), Some("Q"));
        assert_eq!(map.sym(24, alt_gr, 0), Some("at"));
        assert_eq!(map.sym(24, alt_gr | XKB_SHIFT, 0), Some("Greek_OMEGA"));
        assert_eq!(map.sym(24, XKB_LOCK, 0), Some("Q"));
        assert_eq!(map.sym(24, alt_gr | XKB_LOCK, 0), Some("at"), "semi");
        assert_eq!(map.sym(26, alt_gr, 0), Some("EuroSign"));
        assert_eq!(map.sym(38, alt_gr, 0), Some("ae"));
        assert_eq!(map.sym(38, alt_gr | XKB_LOCK, 0), Some("AE"), "alphabetic");
        assert_eq!(map.sym(29, alt_gr | XKB_LOCK, 0), Some("yen"), "named type");
        assert_eq!(map.sym(39, XKB_LOCK, 0), Some("s"), "TWO_LEVEL");
        assert_eq!(map.sym(39, alt_gr, 0), Some("s"));
        assert_eq!(map.sym(10, alt_gr, 0), Some("onesuperior"));
        assert_eq!(map.sym(10, XKB_LOCK, 0), Some("1"));
        assert_eq!(map.sym(20, XKB_LOCK, 0), Some("ssharp"));
        assert_eq!(map.sym(20, alt_gr, 0), Some("backslash"));
        assert_eq!(map.sym(65, alt_gr | XKB_SHIFT, 0), Some("nobreakspace"));
        assert_eq!(map.sym(23, alt_gr | XKB_SHIFT, 0), Some("Tab"));
        assert_eq!(map.sym(9, alt_gr, 0), Some("Escape"));
        // Level 5 (and with AltGr, level 7); an empty level 8 gives level 7.
        assert_eq!(map.sym(40, level5, 0), Some("eth"));
        assert_eq!(map.sym(40, level5 | XKB_SHIFT, 0), Some("ETH"));
        assert_eq!(map.sym(40, level5 | alt_gr, 0), Some("dstroke"));
        assert_eq!(map.sym(40, level5 | alt_gr | XKB_SHIFT, 0), Some("dstroke"));
        assert_eq!(map.sym(40, alt_gr | XKB_SHIFT, 0), Some("U1E0C"));
        assert_eq!(map.sym(24, level5, 0), Some("q"), "four levels");
        assert_eq!(map.sym(24, level5 | alt_gr, 0), Some("at"));
        // The key without AltGr.
        assert_eq!(map.logical_sym(24, alt_gr | XKB_SHIFT, 0), Some("Q"));
        assert_eq!(map.logical_sym(40, level5 | alt_gr, 0), Some("d"));
        // AltGr isn't Alt: what it gives types.
        assert_eq!(wl_modifiers(alt_gr, Some(&map)), Modifiers::default());
        let typed = |mask| {
            keysym_name_to_event(map.sym(24, mask, 0)?, true, wl_modifiers(mask, Some(&map)))
        };
        assert_eq!(typed(alt_gr), Some(Event::Text("@".into())));
        assert_eq!(
            keysym_name_to_event("EuroSign", true, Modifiers::default()),
            Some(Event::Text("\u{20ac}".into()))
        );
        // A keymap with no level 3 shift in its modifier map: AltGr is
        // taken to be Mod5, and there is no Level 5.
        let plain = parse_xkb(&GERMAN_KEYMAP.replace("modifier_map", "# modifier_map"));
        assert_eq!((plain.level3_mask, plain.level5_mask), (alt_gr, 0));
        assert_eq!(plain.sym(24, alt_gr, 0), Some("at"));
        assert_eq!(plain.sym(40, level5, 0), Some("d"));
    }

    /// Part of a `us,ru` keymap (Alt+Shift switching between them) as
    /// xkbcommon serializes it: the letters and the keys whose symbols
    /// differ have a second group, the Russian layout's; the space bar, the
    /// keypad and the modifiers have only the first. Its types section is
    /// the standard types' maps, its compat section binds the virtual
    /// modifiers through interprets, and left Shift switches groups with
    /// Alt by its `PC_ALT_LEVEL2` type.
    pub(super) const US_RU_KEYMAP: &str = "\
xkb_keymap {
xkb_keycodes \"evdev+aliases(qwerty)\" {
\tminimum = 8;
\tmaximum = 255;
\t<ESC>                = 9;
\t<AE03>               = 12;
\t<AD01>               = 24;
\t<AC01>               = 38;
\t<AC10>               = 47;
\t<LFSH>               = 50;
\t<AB10>               = 61;
\t<LALT>               = 64;
\t<SPCE>               = 65;
\t<NMLK>               = 77;
\t<KP7>                = 79;
\t<LWIN>               = 133;
\tindicator 1 = \"Caps Lock\";
\talias <AC12>         = <BKSL>;
};

xkb_types \"complete\" {
\tvirtual_modifiers NumLock,Alt,LevelThree,LevelFive,Meta,Super,ScrollLock,Hyper;

\ttype \"ONE_LEVEL\" {
\t\tmodifiers= none;
\t\tlevel_name[1]= \"Any\";
\t};
\ttype \"TWO_LEVEL\" {
\t\tmodifiers= Shift;
\t\tmap[Shift]= 2;
\t\tlevel_name[1]= \"Base\";
\t\tlevel_name[2]= \"Shift\";
\t};
\ttype \"ALPHABETIC\" {
\t\tmodifiers= Shift+Lock;
\t\tmap[Shift]= 2;
\t\tmap[Lock]= 2;
\t\tlevel_name[1]= \"Base\";
\t\tlevel_name[2]= \"Caps\";
\t};
\ttype \"KEYPAD\" {
\t\tmodifiers= Shift+NumLock;
\t\tmap[Shift]= 2;
\t\tmap[NumLock]= 2;
\t\tlevel_name[1]= \"Base\";
\t\tlevel_name[2]= \"Number\";
\t};
\ttype \"PC_ALT_LEVEL2\" {
\t\tmodifiers= Alt;
\t\tmap[Alt]= 2;
\t\tlevel_name[1]= \"Base\";
\t\tlevel_name[2]= \"Alt\";
\t};
};

xkb_compatibility \"complete\" {
\tvirtual_modifiers NumLock,Alt,LevelThree,LevelFive,Meta,Super,ScrollLock,Hyper;

\tinterpret.useModMapMods= AnyLevel;
\tinterpret.repeat= False;
\tinterpret ISO_Level2_Latch+Exactly(Shift) {
\t\tuseModMapMods=level1;
\t\taction= LatchMods(modifiers=Shift,clearLocks,latchToLock);
\t};
\tinterpret Num_Lock+AnyOf(all) {
\t\tvirtualModifier= NumLock;
\t\taction= LockMods(modifiers=NumLock);
\t};
\tinterpret ISO_Level3_Shift+AnyOf(all) {
\t\tvirtualModifier= LevelThree;
\t\tuseModMapMods=level1;
\t\taction= SetMods(modifiers=LevelThree,clearLocks);
\t};
\tinterpret Alt_L+AnyOf(all) {
\t\tvirtualModifier= Alt;
\t\taction= SetMods(modifiers=modMapMods,clearLocks);
\t};
\tinterpret Super_L+AnyOf(all) {
\t\tvirtualModifier= Super;
\t\taction= SetMods(modifiers=modMapMods,clearLocks);
\t};
\tinterpret ISO_Next_Group {
\t\tuseModMapMods=level1;
\t\taction= LockGroup(group=+1);
\t};
\tinterpret Any+AnyOf(all) {
\t\taction= SetMods(modifiers=modMapMods,clearLocks);
\t};
\tindicator \"Caps Lock\" {
\t\twhichModState= locked;
\t\tmodifiers= Lock;
\t};
};

xkb_symbols \"pc+us+ru:2+inet(evdev)+group(alt_shift_toggle)\" {
\tname[Group1]=\"English (US)\";
\tname[Group2]=\"Russian\";

\tkey <ESC>                {\t[          Escape ] };
\tkey <AE03>               {
\t\tsymbols[Group1]= [               3,      numbersign ],
\t\tsymbols[Group2]= [               3,      numerosign ]
\t};
\tkey <AD01>               {
\t\tsymbols[Group1]= [               q,               Q ],
\t\tsymbols[Group2]= [ Cyrillic_shorti, Cyrillic_SHORTI ]
\t};
\tkey <AC01>               {
\t\tsymbols[Group1]= [               a,               A ],
\t\tsymbols[Group2]= [     Cyrillic_ef,     Cyrillic_EF ]
\t};
\tkey <AC10>               {
\t\tsymbols[Group1]= [       semicolon,           colon ],
\t\tsymbols[Group2]= [    Cyrillic_zhe,    Cyrillic_ZHE ]
\t};
\tkey <LFSH>               {
\t\ttype= \"PC_ALT_LEVEL2\",
\t\tsymbols[Group1]= [         Shift_L,  ISO_Next_Group ]
\t};
\tkey <AB10>               {
\t\tsymbols[Group1]= [           slash,        question ],
\t\tsymbols[Group2]= [          period,           comma ]
\t};
\tkey <LALT>               {\t[           Alt_L,  ISO_Next_Group ] };
\tkey <SPCE>               {\t[           space ] };
\tkey <NMLK>               {\t[        Num_Lock ] };
\tkey  <KP7>               {\t[         KP_Home,            KP_7 ] };
\tkey <LWIN>               {\t[         Super_L ] };
\tmodifier_map Shift { <LFSH> };
\tmodifier_map Mod1 { <LALT> };
\tmodifier_map Mod2 { <NMLK> };
\tmodifier_map Mod4 { <LWIN> };
};

};";

    /// The group `wl_keyboard.modifiers` reports picks the layout a key
    /// types in: Q types й in the second group, Shift and Caps Lock picking
    /// its capital by the type's map, as in the first. A key with one group
    /// types it in either (the group wraps around the key's groups), and a
    /// group past the keymap's wraps too. The virtual modifiers are the
    /// interprets': Alt (Mod1) picks left Shift's group switch.
    #[test]
    fn the_group_picks_the_layout() {
        let map = parse_xkb(US_RU_KEYMAP);
        assert_eq!(map.types.len(), 5);
        assert_eq!(map.keys[&24].groups.len(), 2);
        assert_eq!(map.keys[&65].groups.len(), 1);
        // Q: q in English, й in Russian.
        assert_eq!(map.sym(24, 0, 0), Some("q"));
        assert_eq!(map.sym(24, XKB_SHIFT, 0), Some("Q"));
        assert_eq!(map.sym(24, 0, 1), Some("Cyrillic_shorti"));
        assert_eq!(map.sym(24, XKB_SHIFT, 1), Some("Cyrillic_SHORTI"));
        assert_eq!(map.sym(24, XKB_LOCK, 1), Some("Cyrillic_SHORTI"));
        assert_eq!(
            map.sym(24, XKB_LOCK | XKB_SHIFT, 1),
            Some("Cyrillic_shorti")
        );
        assert_eq!(map.sym(38, 0, 1), Some("Cyrillic_ef"));
        assert_eq!(map.sym(47, XKB_SHIFT, 1), Some("Cyrillic_ZHE"));
        // Punctuation moves too; digits keep their place, and Caps Lock
        // leaves them alone (TWO_LEVEL).
        assert_eq!(map.sym(61, 0, 0), Some("slash"));
        assert_eq!(map.sym(61, 0, 1), Some("period"));
        assert_eq!(map.sym(61, XKB_SHIFT, 1), Some("comma"));
        assert_eq!(map.sym(12, XKB_SHIFT, 1), Some("numerosign"));
        assert_eq!(map.sym(12, XKB_LOCK, 1), Some("3"));
        // One group: the same in the second.
        assert_eq!(map.sym(65, 0, 1), Some("space"));
        assert_eq!(map.sym(9, 0, 1), Some("Escape"));
        assert_eq!(map.sym(79, 0, 1), Some("KP_Home"));
        assert_eq!(map.sym(79, XKB_MOD2, 1), Some("KP_7"));
        assert_eq!(map.sym(79, XKB_MOD2 | XKB_SHIFT, 1), Some("KP_Home"));
        // A group past the keymap's: around the key's groups.
        assert_eq!(map.sym(24, 0, 2), Some("q"));
        assert_eq!(map.sym(24, 0, 3), Some("Cyrillic_shorti"));
        assert_eq!(map.sym(65, 0, 5), Some("space"));
        // The interprets bind Alt, the logo key and Num Lock.
        assert_eq!(
            (map.alt_mask, map.meta_mask, map.num_mask),
            (XKB_MOD1, XKB_MOD4, XKB_MOD2)
        );
        assert_eq!(map.sym(50, 0, 1), Some("Shift_L"));
        assert_eq!(map.sym(50, XKB_MOD1, 1), Some("ISO_Next_Group"));
        assert_eq!(map.sym(50, XKB_SHIFT, 1), Some("Shift_L"), "not Shift");
        // The key's identity is the group's: й, Й with Shift.
        assert_eq!(map.logical_sym(24, XKB_SHIFT, 1), Some("Cyrillic_SHORTI"));
        assert_eq!(map.logical_sym(50, XKB_MOD1, 0), Some("Shift_L"));
        // A shortcut on it goes by its Latin letter: Ctrl+Й is Ctrl+Q. Keys
        // that are Latin already, or no letter in either group, have none.
        assert_eq!(map.latin_sym(24, XKB_CONTROL, 1), Some("q"));
        assert_eq!(map.latin_sym(24, XKB_CONTROL | XKB_SHIFT, 1), Some("Q"));
        assert_eq!(map.latin_sym(38, XKB_MOD1, 1), Some("a"));
        assert_eq!(map.latin_sym(24, XKB_CONTROL, 0), None);
        assert_eq!(map.latin_sym(47, XKB_CONTROL, 1), None, "; isn't a letter");
        assert_eq!(map.latin_sym(61, XKB_CONTROL, 1), None, ". isn't a letter");
        assert_eq!(
            keysym_name_to_event("Cyrillic_shorti", true, Modifiers::default()),
            Some(Event::Text("\u{439}".into()))
        );
        assert_eq!(
            keysym_name_to_event("numerosign", true, Modifiers::default()),
            Some(Event::Text("\u{2116}".into()))
        );
    }

    /// Groups in the compact form xkbcomp writes (`[ … ], [ … ]`, group
    /// after group) and with a key's own rule for a group it hasn't:
    /// around its groups by default, the last of them with `groupsClamp`,
    /// a given one with `groupsRedirect`; a type named for one group only;
    /// and a key whose first group is empty, which types nothing there.
    #[test]
    fn a_key_with_fewer_groups_wraps_clamps_or_redirects() {
        let keymap = "\
xkb_keymap {
xkb_keycodes \"x\" {
    <AC01> = 38;
    <AC02> = 39;
    <AC03> = 40;
    <AC04> = 41;
    <AC05> = 42;
    <AC06> = 43;
};
xkb_types \"x\" {
    type \"ONE_LEVEL\" {
        modifiers= none;
        level_name[1]= \"Any\";
    };
};
xkb_symbols \"x\" {
    key <AC01> { [ a, A ], [ Cyrillic_ef, Cyrillic_EF ], [ Greek_alpha, Greek_ALPHA ] };
    key <AC02> { [ s, S ], [ Cyrillic_yeru, Cyrillic_YERU ] };
    key <AC03> { groupsClamp, [ d, D ], [ Cyrillic_ve, Cyrillic_VE ] };
    key <AC04> {
        groupsRedirect= Group2,
        symbols[Group1]= [ f, F ],
        symbols[Group2]= [ Cyrillic_a, Cyrillic_A ]
    };
    key <AC05> {
        type[Group2]= \"ONE_LEVEL\",
        symbols[Group1]= [ g, G ],
        symbols[Group2]= [ Cyrillic_pe, Cyrillic_PE ]
    };
    key <AC06> { symbols[Group2]= [ Cyrillic_er, Cyrillic_ER ] };
};
};";
        let map = parse_xkb(keymap);
        // The third group: AC01 has it.
        assert_eq!(map.sym(38, 0, 2), Some("Greek_alpha"));
        assert_eq!(map.sym(38, XKB_SHIFT, 2), Some("Greek_ALPHA"));
        assert_eq!(map.sym(38, 0, 3), Some("a"), "wraps: 3 of 3 is 0");
        // AC02 has two: the third wraps to the first.
        assert_eq!(map.sym(39, 0, 1), Some("Cyrillic_yeru"));
        assert_eq!(map.sym(39, 0, 2), Some("s"));
        assert_eq!(map.sym(39, 0, 3), Some("Cyrillic_yeru"));
        // AC03 clamps to its last.
        assert_eq!(map.keys[&40].range, GroupRange::Clamp);
        assert_eq!(map.sym(40, 0, 2), Some("Cyrillic_ve"));
        assert_eq!(map.sym(40, XKB_SHIFT, 3), Some("Cyrillic_VE"));
        // AC04 redirects to its second, and has its first.
        assert_eq!(map.keys[&41].range, GroupRange::Redirect(1));
        assert_eq!(map.sym(41, 0, 0), Some("f"));
        assert_eq!(map.sym(41, 0, 2), Some("Cyrillic_a"));
        // AC05's second group is ONE_LEVEL: Shift doesn't reach its П.
        assert_eq!(map.keys[&42].groups[1].kind.as_deref(), Some("ONE_LEVEL"));
        assert_eq!(map.keys[&42].groups[0].kind, None);
        assert_eq!(map.sym(42, XKB_SHIFT, 0), Some("G"));
        assert_eq!(map.sym(42, XKB_SHIFT, 1), Some("Cyrillic_pe"));
        // AC06 has only a second group: nothing in the first.
        assert_eq!(map.sym(43, 0, 0), None);
        assert_eq!(map.sym(43, XKB_SHIFT, 1), Some("Cyrillic_ER"));
    }

    /// A keymap's own types: a key whose type has Control select its
    /// second level and AltGr its third (Shift does nothing there, and the
    /// key's identity stays its first level), with AltGr bound to Mod3 by
    /// an interpret; the standard `TWO_LEVEL` redefined so Caps Lock shifts
    /// digits too; and a type whose map names Level 5, which only selects
    /// once the keymap binds Level 5 to a real modifier.
    #[test]
    fn a_keymaps_own_types_select_the_level() {
        let keymap = "\
xkb_keymap {
xkb_keycodes \"x\" {
\t<AE01>               = 10;
\t<AC01>               = 38;
\t<AC02>               = 39;
\t<LVL3>               = 92;
};
xkb_types \"custom\" {
\tvirtual_modifiers NumLock,LevelThree,LevelFive;

\ttype \"TWO_LEVEL\" {
\t\tmodifiers= Shift+Lock;
\t\tmap[Shift]= 2;
\t\tmap[Lock]= 2;
\t\tlevel_name[1]= \"Base\";
\t\tlevel_name[2]= \"Shift\";
\t};
\ttype \"CONTROL_LEVEL2\" {
\t\tmodifiers= Control+LevelThree;
\t\tmap[Control]= 2;
\t\tmap[LevelThree]= 3;
\t\tmap[Control+LevelThree]= 3;
\t\tpreserve[Control+LevelThree]= Control;
\t\tlevel_name[1]= \"Base\";
\t\tlevel_name[2]= \"Control\";
\t\tlevel_name[3]= \"AltGr\";
\t};
\ttype \"LEVEL5_THIRD\" {
\t\tmodifiers= Shift+LevelFive;
\t\tmap[Shift]= Level2;
\t\tmap[LevelFive]= Level3;
\t};
};
xkb_compatibility \"custom\" {
\tinterpret ISO_Level3_Shift+AnyOf(all) {
\t\tvirtualModifier= LevelThree;
\t\tuseModMapMods=level1;
\t\taction= SetMods(modifiers=LevelThree,clearLocks);
\t};
};
xkb_symbols \"custom\" {
\tkey <AE01>               {\t[               1,          exclam ] };
\tkey <AC01>               {
\t\ttype= \"CONTROL_LEVEL2\",
\t\tsymbols[Group1]= [               a,           U263A,              ae ]
\t};
\tkey <AC02>               {
\t\ttype= \"LEVEL5_THIRD\",
\t\tsymbols[Group1]= [               s,               S,           U2605 ]
\t};
\tkey <LVL3>               {
\t\ttype= \"ONE_LEVEL\",
\t\tsymbols[Group1]= [ ISO_Level3_Shift ]
\t};
\tmodifier_map Mod3 { <LVL3> };
};
};";
        let map = parse_xkb(keymap);
        let mod3 = 1 << 5;
        assert_eq!((map.level3_mask, map.level5_mask), (mod3, 0));
        // Control selects level 2, AltGr (Mod3 here) level 3; Shift and
        // Caps Lock aren't the type's, and Mod5 isn't AltGr here.
        assert_eq!(map.sym(38, 0, 0), Some("a"));
        assert_eq!(map.sym(38, XKB_SHIFT, 0), Some("a"));
        assert_eq!(map.sym(38, XKB_LOCK, 0), Some("a"));
        assert_eq!(map.sym(38, XKB_CONTROL, 0), Some("U263A"));
        assert_eq!(map.sym(38, XKB_CONTROL | XKB_SHIFT, 0), Some("U263A"));
        assert_eq!(map.sym(38, mod3, 0), Some("ae"));
        assert_eq!(map.sym(38, mod3 | XKB_CONTROL, 0), Some("ae"));
        assert_eq!(map.sym(38, XKB_MOD5, 0), Some("a"));
        // The key without Control is still a.
        assert_eq!(map.logical_sym(38, XKB_CONTROL, 0), Some("a"));
        // TWO_LEVEL as this keymap has it: Caps Lock shifts 1 too.
        assert_eq!(map.sym(10, XKB_LOCK, 0), Some("exclam"));
        assert_eq!(map.sym(10, XKB_LOCK | XKB_SHIFT, 0), Some("1"));
        // Level 5 bound to nothing: its entry never selects.
        assert_eq!(map.types["LEVEL5_THIRD"].map, [(XKB_SHIFT, 1)]);
        assert_eq!(map.sym(39, 0, 0), Some("s"));
        assert_eq!(map.sym(39, XKB_SHIFT, 0), Some("S"));
        // Bound to Mod4 by the keymap's own value, it does.
        let bound =
            parse_xkb(&keymap.replace("LevelThree,LevelFive;", "LevelThree,LevelFive=Mod4;"));
        assert_eq!(bound.level5_mask, XKB_MOD4);
        assert_eq!(bound.sym(39, XKB_MOD4, 0), Some("U2605"));
        assert_eq!(bound.sym(39, 0, 0), Some("s"));
        assert_eq!(
            keysym_name_to_event(
                map.sym(38, XKB_CONTROL, 0).unwrap(),
                true,
                Modifiers::default()
            ),
            Some(Event::Text("\u{263a}".into()))
        );
    }
}
