//! A native macOS backend over the raw Objective-C runtime + Cocoa/CoreGraphics.
//!
//! No `objc`/`cocoa`/`core-graphics` crate — direct `objc_msgSend` FFI and
//! framework links, so the only "dependency" is the OS (workspace policy in
//! `ROADMAP.md` §1). This module opts into `unsafe` for the crate.
//!
//! An `NSWindow` hosts a custom `NSView` whose `drawRect:` blits the software
//! [`Pixmap`] as a `CGImage`. A manual `nextEventMatchingMask:` loop translates
//! `NSEvent`s into Stipple pointer/keyboard events (y-flipped to top-left origin)
//! for the window each belongs to, and polls the views' bounds for live resize.
//! The app opens more windows with `Window::open_window`; each is an
//! `NSWindow` with its own `StippleView`, which is also its delegate (close
//! requests, moves, zoom, miniaturize and fullscreen; see `geometry`). A wake
//! is delivered to every open window, and the loop ends when the last closes.
//!
//! **Verification:** build-checked on the `macos-latest` CI runner via the
//! build matrix; runtime-screenshotted by the Visual workflow's macOS job
//! (`screencapture`).
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::ffi::{CString, c_void};
use std::rc::Rc;

use crate::geometry::{PhysicalSize, Point, ScaleFactor, Size};
use crate::platform::ControlFlow;
use crate::platform::error::PlatformError;
use crate::platform::event::{ButtonState, Event, KeyCode, PointerButton, ScrollPhase, WindowId};
use crate::platform::input;
use crate::platform::menu::{
    DOCK_ID_BASE, MenuPopup, MenuRole, NativeMenu, NativeMenuBar, NativeMenuItem, NativeTray,
    TRAY_ID_BASE, mnemonic,
};
use crate::platform::native::objc::{Bool, msg_send};
use crate::platform::window::{CursorIcon, Window, WindowAttributes, WindowInfo, debug_window};
use crate::render::{Pixmap, Surface};

/// `AXAttributedStringForRange`: a text's runs as an attributed string.
mod ax_attributed;
/// Keyboard focus through NSAccessibility (`AXFocused`, focus changes).
mod ax_focus;
/// Title elements, linked elements, outline rows' disclosure and static
/// text values, set once a window's elements are made.
mod ax_links;
/// What the elements say beyond role and label, and the notifications a
/// tree swap posts (AppKit-free).
mod ax_plan;
/// `AXPress` on the elements of the controls a click activates.
mod ax_press;
/// Range values (sliders, progress bars) and tables.
mod ax_range;
/// Values, text ranges, scroll areas and change notifications.
mod ax_value;
/// Pacing animation frames by the display (`CVDisplayLink`).
mod display_link;
/// Receiving drops (`NSDraggingDestination`).
mod dnd;
/// Reopening, the Dock menu, and the Window, Services and Help menus.
mod dock;
/// Window geometry and state, and the window delegate.
mod geometry;
/// Raw key events (`Event::RawKey`).
mod keys;
/// Close and quit requests, focus, attention, the Dock badge and the beep.
mod lifecycle;
/// The CI self-test of the menus (`STIPPLE_COCOA_MENU_SELFTEST`).
mod menu_check;
/// URLs that open the app: `application:openURLs:`.
mod open_url;
/// Child windows and sheets (`WindowAttributes::parent`).
mod owned;
pub(crate) use owned::ns_window;
/// The pointer leaving the view, hiding the cursor, double-click time.
mod pointer;
/// Putting frames on screen: the framebuffer, damage, `drawRect:`.
mod present;
use present::Framebuffer;
mod text_input;

// ---- Objective-C runtime + framework FFI ------------------------------------

type Id = *mut c_void;
type Sel = *mut c_void;
type Class = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct CgPoint {
    x: f64,
    y: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct CgSize {
    width: f64,
    height: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct CgRect {
    origin: CgPoint,
    size: CgSize,
}

#[link(name = "objc", kind = "dylib")]
unsafe extern "C" {
    fn objc_getClass(name: *const i8) -> Class;
    fn sel_registerName(name: *const i8) -> Sel;
    fn objc_msgSend();
    fn objc_allocateClassPair(superclass: Class, name: *const i8, extra: usize) -> Class;
    fn objc_registerClassPair(cls: Class);
    fn class_addMethod(cls: Class, name: Sel, imp: *const c_void, types: *const i8) -> i8;
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDataCreate(allocator: *const c_void, bytes: *const u8, length: isize) -> *mut c_void;
    fn CFRelease(cf: *const c_void);
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGDataProviderCreateWithCFData(data: *mut c_void) -> *mut c_void;
    fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
    fn CGColorSpaceRelease(space: *mut c_void);
    fn CGDataProviderRelease(provider: *mut c_void);
    #[allow(clippy::too_many_arguments)]
    fn CGImageCreate(
        width: usize,
        height: usize,
        bits_per_component: usize,
        bits_per_pixel: usize,
        bytes_per_row: usize,
        space: *mut c_void,
        bitmap_info: u32,
        provider: *mut c_void,
        decode: *const f64,
        should_interpolate: bool,
        intent: i32,
    ) -> *mut c_void;
    fn CGImageRelease(image: *mut c_void);
}

const NS_WINDOW_STYLE_TITLED: u64 = 1;
const NS_WINDOW_STYLE_CLOSABLE: u64 = 2;
const NS_WINDOW_STYLE_RESIZABLE: u64 = 8;
const NS_BACKING_BUFFERED: u64 = 2;
/// `NSWindowStyleMaskFullScreen`: set while the window is fullscreen.
const NS_WINDOW_STYLE_FULLSCREEN: u64 = 1 << 14;
/// `NSWindowCollectionBehaviorFullScreenPrimary`: the window can go fullscreen.
const NS_COLLECTION_FULLSCREEN_PRIMARY: u64 = 1 << 7;
// kCGImageAlphaLast | kCGBitmapByteOrder32Big — interprets the buffer bytes as
// R,G,B,A in memory with *straight* (non-premultiplied) alpha, matching the
// stipple::render Pixmap convention (see `crate::render::surface`).
const CG_BITMAP_RGBA8: u32 = 3 | (4 << 12);
const ACTIVATION_REGULAR: i64 = 0;

fn class(name: &str) -> Class {
    let c = CString::new(name).unwrap();
    unsafe { objc_getClass(c.as_ptr()) }
}

fn sel(name: &str) -> Sel {
    let c = CString::new(name).unwrap();
    unsafe { sel_registerName(c.as_ptr()) }
}

// Typed `objc_msgSend` shims. `objc_msgSend` is variadic in C; we transmute it
// to the exact signature of each call site (the documented way to use it).
unsafe fn msg_id(obj: Id, s: Sel) -> Id {
    let f: unsafe extern "C" fn(Id, Sel) -> Id =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, s) }
}
unsafe fn msg_void(obj: Id, s: Sel) {
    let f: unsafe extern "C" fn(Id, Sel) =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, s) }
}
unsafe fn msg_f64(obj: Id, s: Sel) -> f64 {
    let f: unsafe extern "C" fn(Id, Sel) -> f64 =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, s) }
}
unsafe fn msg_id_id(obj: Id, s: Sel, a: Id) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, Id) -> Id =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, s, a) }
}

unsafe fn msg_void_id(obj: Id, s: Sel, a: Id) {
    let f: unsafe extern "C" fn(Id, Sel, Id) =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, s, a) }
}
unsafe fn msg_void_bool(obj: Id, s: Sel, a: bool) {
    let f: unsafe extern "C" fn(Id, Sel, bool) =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, s, a) }
}
unsafe fn msg_void_i64(obj: Id, s: Sel, a: i64) {
    let f: unsafe extern "C" fn(Id, Sel, i64) =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, s, a) }
}
unsafe fn msg_u64(obj: Id, s: Sel) -> u64 {
    let f: unsafe extern "C" fn(Id, Sel) -> u64 =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, s) }
}
unsafe fn msg_id_u64(obj: Id, s: Sel, a: u64) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, u64) -> Id =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, s, a) }
}
unsafe fn msg_i64(obj: Id, s: Sel) -> i64 {
    let f: unsafe extern "C" fn(Id, Sel) -> i64 =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, s) }
}
unsafe fn msg_u16(obj: Id, s: Sel) -> u16 {
    let f: unsafe extern "C" fn(Id, Sel) -> u16 =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, s) }
}
/// A `BOOL` getter, read as a [`Bool`].
unsafe fn msg_bool(obj: Id, s: Sel) -> bool {
    let f: unsafe extern "C" fn(Id, Sel) -> Bool =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, s) }.is_yes()
}
// NSPoint / NSRect are 2 / 4 doubles. An NSPoint comes back in registers
// through `objc_msgSend`; an NSRect, over 16 bytes, through a hidden pointer
// on x86_64, which `msg_send` sends through `objc_msgSend_stret`.
unsafe fn msg_point(obj: Id, s: Sel) -> CgPoint {
    let f: unsafe extern "C" fn(Id, Sel) -> CgPoint =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, s) }
}
unsafe fn msg_rect(obj: Id, s: Sel) -> CgRect {
    let f: unsafe extern "C" fn(Id, Sel) -> CgRect = unsafe { msg_send() };
    unsafe { f(obj, s) }
}

unsafe fn msg_void_size(obj: Id, s: Sel, a: CgSize) {
    let f: unsafe extern "C" fn(Id, Sel, CgSize) =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, s, a) }
}
unsafe fn msg_void_u64(obj: Id, s: Sel, a: u64) {
    let f: unsafe extern "C" fn(Id, Sel, u64) =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, s, a) }
}
/// `-respondsToSelector:` (a `BOOL`, read as in [`msg_bool`]).
unsafe fn responds_to(obj: Id, s: Sel) -> bool {
    let f: unsafe extern "C" fn(Id, Sel, Sel) -> Bool =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, sel("respondsToSelector:"), s) }.is_yes()
}

/// The `NSCursor` for `icon`. AppKit has no public diagonal-resize or move
/// cursors; the private ones (also used by WebKit and winit) are taken when
/// present, else the nearest public cursor.
fn ns_cursor(icon: CursorIcon) -> Id {
    let (name, fallback) = match icon {
        CursorIcon::Default => ("arrowCursor", "arrowCursor"),
        CursorIcon::Text => ("IBeamCursor", "IBeamCursor"),
        CursorIcon::Pointer => ("pointingHandCursor", "pointingHandCursor"),
        CursorIcon::Crosshair => ("crosshairCursor", "crosshairCursor"),
        CursorIcon::NotAllowed => ("operationNotAllowedCursor", "operationNotAllowedCursor"),
        CursorIcon::Grab => ("openHandCursor", "openHandCursor"),
        CursorIcon::Grabbing => ("closedHandCursor", "closedHandCursor"),
        CursorIcon::Move => ("_moveCursor", "openHandCursor"),
        CursorIcon::EwResize => ("resizeLeftRightCursor", "resizeLeftRightCursor"),
        CursorIcon::NsResize => ("resizeUpDownCursor", "resizeUpDownCursor"),
        CursorIcon::NwseResize => ("_windowResizeNorthWestSouthEastCursor", "crosshairCursor"),
        CursorIcon::NeswResize => ("_windowResizeNorthEastSouthWestCursor", "crosshairCursor"),
        // Not a cursor: `set_cursor` hides it instead.
        CursorIcon::Hidden => ("arrowCursor", "arrowCursor"),
    };
    let cls = class("NSCursor");
    let s = sel(name);
    let s = if unsafe { responds_to(cls, s) } {
        s
    } else {
        sel(fallback)
    };
    unsafe { msg_id(cls, s) }
}

/// An `NSImage` of a straight-alpha RGBA image (+1 retained), via a `CGImage`
/// over a copy of the pixels.
unsafe fn ns_image(icon: &Pixmap) -> Id {
    let size = icon.size();
    let (w, h) = (size.width as usize, size.height as usize);
    let bytes = icon.as_bytes();
    unsafe {
        let data = CFDataCreate(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize);
        let provider = CGDataProviderCreateWithCFData(data);
        CFRelease(data);
        let space = CGColorSpaceCreateDeviceRGB();
        let image = CGImageCreate(
            w,
            h,
            8,
            32,
            w * 4,
            space,
            CG_BITMAP_RGBA8,
            provider,
            std::ptr::null(),
            true,
            0,
        );
        CGColorSpaceRelease(space);
        CGDataProviderRelease(provider);
        if image.is_null() {
            return std::ptr::null_mut();
        }
        let init: unsafe extern "C" fn(Id, Sel, *mut c_void, CgSize) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        let ns = init(
            msg_id(class("NSImage"), sel("alloc")),
            sel("initWithCGImage:size:"),
            image,
            CgSize {
                width: w as f64,
                height: h as f64,
            },
        );
        CGImageRelease(image);
        ns
    }
}

/// `[NSString stringWithUTF8String:s]` — an autoreleased NSString.
fn nsstring(s: &str) -> Id {
    let c = CString::new(s).unwrap();
    let f: unsafe extern "C" fn(Id, Sel, *const i8) -> Id =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(class("NSString"), sel("stringWithUTF8String:"), c.as_ptr()) }
}

// NSEventType values we care about.
const NS_LEFT_MOUSE_DOWN: u64 = 1;
const NS_LEFT_MOUSE_UP: u64 = 2;
const NS_RIGHT_MOUSE_DOWN: u64 = 3;
const NS_RIGHT_MOUSE_UP: u64 = 4;
const NS_MOUSE_MOVED: u64 = 5;
const NS_LEFT_MOUSE_DRAGGED: u64 = 6;
const NS_KEY_DOWN: u64 = 10;
const NS_KEY_UP: u64 = 11;
const NS_SCROLL_WHEEL: u64 = 22;

/// The string an `NSString`-returning getter gives, or `None` if it's nil.
unsafe fn event_string(ev: Id, getter: &str) -> Option<String> {
    let chars = unsafe { msg_id(ev, sel(getter)) };
    if chars.is_null() {
        return None;
    }
    let utf8 = unsafe { msg_id(chars, sel("UTF8String")) } as *const i8;
    if utf8.is_null() {
        return None;
    }
    let s = unsafe { std::ffi::CStr::from_ptr(utf8) };
    Some(s.to_string_lossy().into_owned())
}

/// Translate a key-down or key-up `NSEvent`. Named keys (by virtual key code)
/// become [`Event::Key`]; with Command or Control held, a printable key becomes
/// a [`KeyCode::Char`] shortcut (from `charactersIgnoringModifiers`, which
/// keeps Shift); otherwise a key-down's `characters` are the typed text.
unsafe fn key_event(ev: Id, state: ButtonState) -> Option<Event> {
    let modifiers = input::mac_modifiers(unsafe { msg_u64(ev, sel("modifierFlags")) });
    let kc = unsafe { msg_u16(ev, sel("keyCode")) };
    if let Some(code) = input::mac_keycode(kc) {
        return Some(Event::Key {
            code,
            state,
            modifiers,
        });
    }
    if modifiers.meta || modifiers.ctrl {
        let s = unsafe { event_string(ev, "charactersIgnoringModifiers") }?;
        let mut chars = s.chars();
        let c = chars.next().filter(|c| !c.is_control())?;
        if chars.next().is_some() || input::mac_is_function_key(&s) {
            return None;
        }
        return Some(Event::Key {
            code: KeyCode::Char(c),
            state,
            modifiers,
        });
    }
    if state != ButtonState::Pressed {
        return None;
    }
    // Otherwise deliver the typed characters as text. Unmapped function keys
    // (F13, Page Up on old layouts, …) report private-use code points.
    let s = unsafe { event_string(ev, "characters") }?;
    if s.chars().all(|c| c.is_control()) || input::mac_is_function_key(&s) {
        None
    } else {
        Some(Event::Text(s))
    }
}

/// Post an application-defined event, ending the main loop's wait. Safe from any
/// thread.
fn post_wake_event() {
    const APPLICATION_DEFINED: u64 = 15;
    unsafe {
        let make: unsafe extern "C" fn(
            Id,
            Sel,
            u64,
            CgPoint,
            u64,
            f64,
            i64,
            Id,
            i16,
            i64,
            i64,
        ) -> Id = std::mem::transmute(objc_msgSend as *const c_void);
        let event = make(
            class("NSEvent"),
            sel(
                "otherEventWithType:location:modifierFlags:timestamp:windowNumber:context:subtype:data1:data2:",
            ),
            APPLICATION_DEFINED,
            CgPoint { x: 0.0, y: 0.0 },
            0,
            0.0,
            0,
            std::ptr::null_mut(),
            0,
            0,
            0,
        );
        if event.is_null() {
            return;
        }
        let app = msg_id(class("NSApplication"), sel("sharedApplication"));
        let post: unsafe extern "C" fn(Id, Sel, Id, bool) =
            std::mem::transmute(objc_msgSend as *const c_void);
        post(app, sel("postEvent:atStart:"), event, false);
    }
}

/// Translate an `NSEvent` into a Stipple event. `view_h` is the content height,
/// used to flip the y axis (Cocoa's window origin is bottom-left).
unsafe fn translate_event(etype: u64, ev: Id, view_h: f64) -> Option<Event> {
    // Every pointer event records the modifiers held.
    let position = || {
        crate::platform::set_pointer_modifiers(input::mac_modifiers(unsafe {
            msg_u64(ev, sel("modifierFlags"))
        }));
        let p = unsafe { msg_point(ev, sel("locationInWindow")) };
        Point::new(p.x, view_h - p.y)
    };
    let pointer = |button: PointerButton, state: ButtonState| Event::PointerButton {
        button,
        state,
        position: position(),
    };
    // `otherMouse…`: the middle and side buttons.
    let other = || input::mac_other_button(unsafe { msg_i64(ev, sel("buttonNumber")) });
    match etype {
        NS_LEFT_MOUSE_DOWN => Some(pointer(PointerButton::Left, ButtonState::Pressed)),
        NS_LEFT_MOUSE_UP => Some(pointer(PointerButton::Left, ButtonState::Released)),
        NS_RIGHT_MOUSE_DOWN => Some(pointer(PointerButton::Right, ButtonState::Pressed)),
        NS_RIGHT_MOUSE_UP => Some(pointer(PointerButton::Right, ButtonState::Released)),
        pointer::NS_OTHER_MOUSE_DOWN => Some(pointer(other(), ButtonState::Pressed)),
        pointer::NS_OTHER_MOUSE_UP => Some(pointer(other(), ButtonState::Released)),
        // AppKit sends a press's drags to the view it went down in, even
        // outside the window: the capture.
        NS_MOUSE_MOVED
        | NS_LEFT_MOUSE_DRAGGED
        | pointer::NS_RIGHT_MOUSE_DRAGGED
        | pointer::NS_OTHER_MOUSE_DRAGGED => Some(Event::PointerMoved {
            position: position(),
        }),
        pointer::NS_MOUSE_EXITED => Some(Event::PointerLeft),
        NS_KEY_DOWN => unsafe { key_event(ev, ButtonState::Pressed) },
        NS_KEY_UP => unsafe { key_event(ev, ButtonState::Released) },
        NS_SCROLL_WHEEL => {
            let _ = position();
            // CGFloat deltas: points for trackpads (precise), lines for wheels.
            let dx = unsafe { msg_f64(ev, sel("scrollingDeltaX")) };
            let dy = unsafe { msg_f64(ev, sel("scrollingDeltaY")) };
            let precise = unsafe { msg_bool(ev, sel("hasPreciseScrollingDeltas")) };
            let phase = unsafe { msg_u64(ev, sel("phase")) };
            let momentum = unsafe { msg_u64(ev, sel("momentumPhase")) };
            let delta =
                input::mac_scroll(dx, dy, precise).phase(input::mac_scroll_phase(phase, momentum));
            // Momentum and phase-end events can carry no movement; a
            // gesture's start and end still say so.
            let says = delta.dx != 0.0
                || delta.dy != 0.0
                || matches!(delta.phase, ScrollPhase::Started | ScrollPhase::Ended);
            says.then_some(Event::Scroll { delta })
        }
        _ => None,
    }
}

// ---- Shared framebuffer -----------------------------------------------------

#[derive(Default)]
struct MacCtx {
    /// The active window (the one the last event came from) and its view:
    /// the input method composes into it.
    view: Id,
    window: Id,
    /// Set by Quit (and the menu self-test) to end the event loop.
    should_close: bool,
    /// The active window's focused text field, for the input method (see
    /// `text_input`).
    ime: Option<crate::platform::ImeState>,
    /// The input method's marked (composition) text.
    marked: String,
    /// What the `NSTextInputClient` callbacks made of the key-down being
    /// interpreted.
    ime_out: text_input::Interpreted,
    /// Which Option keys act as Meta for the focused element.
    option_as_meta: crate::platform::OptionAsMeta,
    /// The target of the menu bar's items (a `StippleMenuTarget`), created
    /// with the first menu bar.
    menu_target: Id,
    /// Each menu bar command's state by tag, for `validateMenuItem:`, and its
    /// shortcut, to tell AppKit's key-equivalent matches the app already saw.
    menu_states: std::collections::HashMap<i64, MenuState>,
    /// Events raised inside AppKit callbacks (a menu pick), delivered to the
    /// handler once `sendEvent:` returns.
    pending: Vec<Event>,
    /// Events for one window raised inside AppKit callbacks (a drop, a close
    /// request, a move), by its content view.
    window_pending: Vec<(Id, Event)>,
    /// The tag of the item picked from the context menu being shown.
    context_pick: Option<i64>,
    /// The tray icon's `NSStatusItem` (retained), or null.
    status_item: Id,
    /// Whether the app takes the drag over the view (its last
    /// `set_drop_accepted`), and where the drag last was.
    drop_accepted: bool,
    drag_last: Option<Point>,
    /// A drag out of the app the app started with `Window::start_drag`, for
    /// the event loop to begin with the event it is handling.
    drag_out: Option<crate::platform::DropData>,
}

// Cocoa is single-threaded (main thread); the backend runs there.
thread_local! {
    static CTX: RefCell<MacCtx> = RefCell::new(MacCtx::default());
}

/// `drawRect:` implementation for our NSView subclass: blit the framebuffer.
extern "C" fn draw_rect(this: Id, _cmd: Sel, _dirty: CgRect) {
    let Some(win) = window_for_view(this) else {
        return;
    };
    let scale = win.scale.get();
    unsafe { win.fb.borrow().draw(scale) };
}

/// `isFlipped` => YES, so the view's coordinate origin is top-left and our
/// top-row-first framebuffer draws upright.
extern "C" fn is_flipped(_this: Id, _cmd: Sel) -> Bool {
    Bool::YES
}

/// `stippleAppearanceChanged:` — the view observes the system's appearance and
/// accent-color notifications; the next wake reports the change to the App.
extern "C" fn appearance_changed(_this: Id, _cmd: Sel, _notification: Id) {
    crate::platform::native::note_changed();
}

/// `stippleLocaleChanged:` — the user's region, languages or formats changed
/// (`NSCurrentLocaleDidChangeNotification`); the next wake reports it.
extern "C" fn locale_changed(_this: Id, _cmd: Sel, _notification: Id) {
    crate::platform::locale::note_changed();
}

/// Have `view` hear about dark mode and accent changes: dark mode and accent
/// changes are distributed notifications (they come from System Settings), and
/// AppKit posts `NSSystemColorsDidChangeNotification` once its colors follow.
/// Reduce motion is an accessibility display option, which `NSWorkspace`
/// announces.
///
/// # Safety
/// `view` must be a live `StippleView`, which stays alive for the process.
unsafe fn observe_appearance(view: Id) {
    let add: unsafe extern "C" fn(Id, Sel, Id, Sel, Id, Id) =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    let selector = sel("stippleAppearanceChanged:");
    let observe = sel("addObserver:selector:name:object:");
    unsafe {
        let distributed = msg_id(
            class("NSDistributedNotificationCenter"),
            sel("defaultCenter"),
        );
        for name in [
            "AppleInterfaceThemeChangedNotification",
            "AppleColorPreferencesChangedNotification",
        ] {
            add(
                distributed,
                observe,
                view,
                selector,
                nsstring(name),
                std::ptr::null_mut(),
            );
        }
        let local = msg_id(class("NSNotificationCenter"), sel("defaultCenter"));
        let name = nsstring("NSSystemColorsDidChangeNotification");
        add(local, observe, view, selector, name, std::ptr::null_mut());
        // The region, the languages, the 24-hour clock.
        #[link(name = "Foundation", kind = "framework")]
        unsafe extern "C" {
            static NSCurrentLocaleDidChangeNotification: Id;
        }
        add(
            local,
            observe,
            view,
            sel("stippleLocaleChanged:"),
            NSCurrentLocaleDidChangeNotification,
            std::ptr::null_mut(),
        );
        // Reduce motion, posted on the workspace's own center.
        #[link(name = "AppKit", kind = "framework")]
        unsafe extern "C" {
            static NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification: Id;
        }
        let workspace = msg_id(class("NSWorkspace"), sel("sharedWorkspace"));
        let center = msg_id(workspace, sel("notificationCenter"));
        add(
            center,
            observe,
            view,
            selector,
            NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification,
            std::ptr::null_mut(),
        );
    }
}

/// Give `window` the dark or light appearance, which its title bar follows.
///
/// # Safety
/// `window` must be a live `NSWindow`.
unsafe fn set_window_dark(window: Id, dark: bool) {
    let name = nsstring(if dark {
        "NSAppearanceNameDarkAqua"
    } else {
        "NSAppearanceNameAqua"
    });
    unsafe {
        let appearance = msg_id_id(class("NSAppearance"), sel("appearanceNamed:"), name);
        msg_void_id(window, sel("setAppearance:"), appearance);
    }
}

// ---- NSAccessibility ----------------------------------------------------
//
// Stipple draws every control itself, so to AppKit the window is one opaque view.
// We override the NSAccessibility protocol methods on our view to vend semantic
// info (the macOS half of the cross-platform a11y bridge; AT-SPI is the Linux
// half). This first step exposes the view as an accessible group with the
// window's title as its label; exposing the full element tree builds on it.

/// `isAccessibilityElement` => YES (the view is a real accessibility element).
extern "C" fn acc_is_element(_this: Id, _cmd: Sel) -> Bool {
    Bool::YES
}

/// `accessibilityRole` => `NSAccessibilityGroupRole` ("AXGroup"): a self-drawn
/// container.
extern "C" fn acc_role(_this: Id, _cmd: Sel) -> Id {
    nsstring("AXGroup")
}

/// `accessibilityLabel` => the window's accessible label.
extern "C" fn acc_label(this: Id, _cmd: Sel) -> Id {
    let label = window_for_view(this).map(|w| w.a11y_label.borrow().clone());
    nsstring(label.as_deref().unwrap_or(""))
}

/// Map a neutral [`A11yRole`](crate::platform::access::A11yRole) to its `NSAccessibility`
/// role constant. The window root stays the view's own `AXGroup` (see
/// [`acc_role`]); its descendants get specific control roles here.
fn ax_role(role: crate::platform::access::A11yRole) -> &'static str {
    use crate::platform::access::A11yRole::*;
    match role {
        Window | Group => "AXGroup",
        Button => "AXButton",
        TextField => "AXTextField",
        Text => "AXStaticText",
        List => "AXList",
        Cell => "AXCell",
        Table => "AXTable",
        ListItem | Row | TreeItem => "AXRow",
        ColumnHeader => "AXButton",
        Tree => "AXOutline",
        MenuBar => "AXMenuBar",
        Menu => "AXMenu",
        MenuItem => "AXMenuItem",
        // A switch is a checkbox with the `AXSwitch` subrole, as AppKit's.
        CheckBox | Switch => "AXCheckBox",
        ComboBox => "AXPopUpButton",
        RadioButton => "AXRadioButton",
        SpinButton => "AXTextField",
        Slider => "AXSlider",
        ProgressBar => "AXProgressIndicator",
        // Not named to NSAccessibility yet: the closest role above.
        Splitter | Toolbar | Separator | Alert => "AXGroup",
        TabList => "AXTabGroup",
        Tab => "AXRadioButton",
        // `AXTextField` with the `AXSecureTextField` subrole, in AppKit.
        PasswordField => "AXTextField",
        Dialog => "AXGroup",
        ScrollBar => "AXScrollBar",
    }
}

/// Build a native `NSAccessibilityElement` for `node` (parented to `parent`),
/// recursing so the whole subtree is exposed. Uses the built-in convenience
/// constructor `+accessibilityElementWithRole:frame:label:parent:`, so no custom
/// element class or ivars are needed.
///
/// `frame` is in screen coordinates, as NSAccessibility wants it (and an
/// assistive client reads back as `AXPosition`/`AXSize`): the node's bounds
/// in the (flipped) `view`, converted through its window.
///
/// `identity` is the node's identity (see `access::identity`), which the
/// element remembers (see [`ax_value`]).
unsafe fn build_ax_element(
    kept: &mut ax_value::Kept,
    node: &crate::platform::access::A11yNode,
    parent: Id,
    view: Id,
    root: Option<&crate::platform::access::A11yNode>,
    identity: u64,
) -> Id {
    // A live OS control speaks for itself.
    if let Some(control) = node
        .native_view
        .and_then(|id| crate::platform::native::os_views::handle_of(view, id))
    {
        return control;
    }
    let (x, y, w, h) = node.bounds;
    let mut frame = CgRect {
        origin: CgPoint { x, y },
        size: CgSize {
            width: w,
            height: h,
        },
    };
    let window = unsafe { msg_id(view, sel("window")) };
    if !window.is_null() {
        unsafe {
            let convert: unsafe extern "C" fn(Id, Sel, CgRect, Id) -> CgRect = msg_send();
            let in_window = convert(
                view,
                sel("convertRect:toView:"),
                frame,
                std::ptr::null_mut(),
            );
            let to_screen: unsafe extern "C" fn(Id, Sel, CgRect) -> CgRect = msg_send();
            frame = to_screen(window, sel("convertRectToScreen:"), in_window);
        }
    }
    let (role, label) = (nsstring(ax_role(node.role)), nsstring(&node.name));
    // A control a click activates answers `AXPress` (VoiceOver's VO-Space).
    let cls = if ax_press::pressable(node.role) {
        ax_press::press_class()
    } else if ax_plan::range_settable(node) {
        ax_range::range_class()
    } else {
        ax_value::element_class()
    };
    // The element made for the node before, if any (see `ax_value::Kept`).
    let what = (ax_value::Kind::Node, identity);
    let el = unsafe { kept.element(what, cls, role, frame, label, parent) };
    unsafe { ax_focus::mark(el, node) };
    unsafe { ax_value::decorate(el, node, identity, root) };
    unsafe { ax_range::decorate(el, node) };
    // A field's placeholder is its `AXPlaceholderValue`, which VoiceOver
    // reads after an empty field's role, as it does an `NSTextField`'s.
    if let Some(hint) = node.hint()
        && !el.is_null()
    {
        unsafe { msg_void_id(el, sel("setAccessibilityPlaceholderValue:"), nsstring(hint)) };
    }
    // A scroll container's scroll bars come after its content, so the
    // content's children keep their indexes (their paths).
    let bars = if el.is_null() {
        Vec::new()
    } else {
        unsafe { ax_value::scroll_bars(kept, el, node, identity, frame) }
    };
    if !node.children.is_empty() || !bars.is_empty() {
        let arr = unsafe { msg_id(class("NSMutableArray"), sel("array")) };
        for (i, child) in node.children.iter().enumerate() {
            // The scroll area's own bars (`ax_value::scroll_bars`,
            // settable; a list's or a table's, when it took its body's
            // scrolling) stand for the tree's bars along their axes: only a
            // bar along an axis it doesn't scroll on is kept.
            if let Some(bar) = child.scroll_bar
                && (node.scroll.is_none() || node.scroll_along(bar.horizontal).is_some())
            {
                continue;
            }
            let id = crate::platform::access::identity::of_child(identity, i, child);
            let ce = unsafe { build_ax_element(kept, child, el, view, root, id) };
            if child.scroll_bar.is_some() && !ce.is_null() {
                unsafe { ax_value::scroll_bar_node(ce, child) };
            }
            unsafe { msg_void_id(arr, sel("addObject:"), ce) };
        }
        if !bars.is_empty() {
            unsafe {
                msg_void_id(
                    el,
                    sel("setAccessibilityContents:"),
                    msg_id(msg_id(arr, sel("copy")), sel("autorelease")),
                )
            };
            for bar in bars {
                unsafe { msg_void_id(arr, sel("addObject:"), bar) };
            }
        }
        unsafe { msg_void_id(el, sel("setAccessibilityChildren:"), arr) };
        unsafe { ax_range::link_table(el, node) };
    }
    el
}

/// Recursively walk the *native* AppKit accessibility element tree (the same
/// `-accessibilityChildren` / `-accessibilityRole` / `-accessibilityLabel`
/// messages an assistive client sends), printing each element. Used by the CI
/// self-check to prove the whole hierarchy — not just the root — is vended.
unsafe fn dump_ax(el: Id, depth: usize) {
    let role = nsstring_to_string(unsafe { msg_id(el, sel("accessibilityRole")) });
    let label = nsstring_to_string(unsafe { msg_id(el, sel("accessibilityLabel")) });
    let indent = "  ".repeat(depth);
    let hint = nsstring_to_string(unsafe { msg_id(el, sel("accessibilityPlaceholderValue")) });
    let more = ax_value::describe(el);
    if hint.is_empty() {
        println!("Cocoa a11y:{indent} role={role} label={label}{more}");
    } else {
        println!("Cocoa a11y:{indent} role={role} label={label} placeholder={hint}{more}");
    }
    let children = unsafe { msg_id(el, sel("accessibilityChildren")) };
    if !children.is_null() {
        let n = unsafe { msg_u64(children, sel("count")) };
        for i in 0..n {
            let child = unsafe { msg_id_u64(children, sel("objectAtIndex:"), i) };
            unsafe { dump_ax(child, depth + 1) };
        }
    }
}

/// `accessibilityChildren` => the window root's children as native elements, so
/// AppKit exposes the full Stipple element tree to assistive technologies. The
/// root node maps to the view itself (an `AXGroup`), so we vend *its* children.
///
/// The elements are kept (retained in [`MacWindow::a11y_elements`]) until the
/// tree changes or the window moves (their frames are in screen coordinates),
/// and the same objects are handed out on every call. An assistive app in
/// another process gets tokens for them and asks each one its role, label and
/// frame in later requests; AppKit doesn't keep them alive for it, so
/// elements made afresh per call (autoreleased) were gone by then and read as
/// nothing from outside, though fine in-process. Built again for a new tree,
/// each node's element is the one made for it before (by its identity, see
/// [`ax_value::Kept`]), so a token a client holds stays good, and names the
/// same node, while the node lives, wherever it moved.
extern "C" fn acc_children(this: Id, _cmd: Sel) -> Id {
    let Some(win) = window_for_view(this) else {
        return std::ptr::null_mut();
    };
    let tree = win.a11y_tree.borrow();
    let Some(root) = tree.as_ref() else {
        return std::ptr::null_mut();
    };
    unsafe {
        let frame: unsafe extern "C" fn(Id, Sel) -> CgRect = msg_send();
        let r = frame(win.window, sel("frame"));
        let at = [r.origin.x, r.origin.y, r.size.width, r.size.height];
        let mut cache = win.a11y_elements.borrow_mut();
        if let Some((arr, cached_at)) = *cache
            && cached_at == at
        {
            return arr;
        }
        let arr = msg_id(class("NSMutableArray"), sel("array"));
        let top = root.root_identity();
        // Each node's element is the one made for it before, if it was.
        let mut kept = win.a11y_kept.borrow_mut();
        kept.start();
        for (i, child) in root.children.iter().enumerate() {
            let id = crate::platform::access::identity::of_child(top, i, child);
            let el = build_ax_element(&mut kept, child, this, this, Some(root), id);
            msg_void_id(arr, sel("addObject:"), el);
        }
        kept.finish();
        if std::env::var_os("STIPPLE_COCOA_A11Y").is_some() {
            println!("Cocoa a11y: {} elements kept", kept.len());
        }
        drop(kept);
        ax_links::link(arr, root);
        msg_id(arr, sel("retain"));
        if let Some((old, _)) = cache.replace((arr, at)) {
            msg_void(old, sel("release"));
        }
        arr
    }
}

/// Drop the kept accessibility elements (see [`acc_children`]).
fn clear_ax_elements(win: &MacWindow) {
    if let Some((arr, _)) = win.a11y_elements.borrow_mut().take() {
        unsafe { msg_void(arr, sel("release")) };
    }
}

/// Copy an `NSString` out to a Rust `String` (via `-UTF8String`).
fn nsstring_to_string(s: Id) -> String {
    if s.is_null() {
        return String::new();
    }
    unsafe {
        let f: unsafe extern "C" fn(Id, Sel) -> *const i8 =
            std::mem::transmute(objc_msgSend as *const c_void);
        let p = f(s, sel("UTF8String"));
        if p.is_null() {
            String::new()
        } else {
            std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
}

// ---- The menu bar ------------------------------------------------------------

/// A menu bar command's state, as AppKit asks for it.
#[derive(Clone, Copy, Debug)]
struct MenuState {
    enabled: bool,
    checked: Option<bool>,
    shortcut: Option<crate::platform::Shortcut>,
}

/// The tag of the application menu's Quit item, which ends the event loop.
const MENU_QUIT_TAG: i64 = -1;

/// `stippleMenuAction:` — a menu bar command was picked: report its tag (the
/// command id) to the App, or quit.
extern "C" fn menu_action(_this: Id, _cmd: Sel, sender: Id) {
    let tag = unsafe { msg_i64(sender, sel("tag")) };
    if tag == MENU_QUIT_TAG {
        // The app may ask first (`App::on_quit_requested`).
        CTX.with(|c| c.borrow_mut().pending.push(Event::QuitRequested));
        return;
    }
    // The App matches shortcuts itself, from the key event the loop hands it
    // before AppKit sees it (as on every platform), and gives the editing
    // keys to a focused text field instead. When AppKit then matches the same
    // key to this item's key equivalent, it's a repeat: drop it. (Comparing
    // the App's own match, not the strings: ⌘⌫'s equivalent is "\u{8}" but
    // the key types "\u{7f}".) A match the App couldn't make (a layout whose
    // letters aren't Latin) goes through.
    unsafe {
        let app = msg_id(class("NSApplication"), sel("sharedApplication"));
        let ev = msg_id(app, sel("currentEvent"));
        if !ev.is_null() && msg_u64(ev, sel("type")) == NS_KEY_DOWN {
            let shortcut = CTX.with(|c| c.borrow().menu_states.get(&tag).and_then(|s| s.shortcut));
            if let (
                Some(Event::Key {
                    code, modifiers, ..
                }),
                Some(shortcut),
            ) = (key_event(ev, ButtonState::Pressed), shortcut)
                && shortcut.matches(code, modifiers)
            {
                let key = nsstring_to_string(msg_id(sender, sel("keyEquivalent")));
                menu_check::note(format_args!(
                    "key equivalent {key:?} of tag {tag} left to the app"
                ));
                return;
            }
        }
    }
    CTX.with(|c| c.borrow_mut().pending.push(Event::MenuCommand(tag as u32)));
}

/// `stippleContextAction:` — an item of the context menu being shown was
/// picked: remember it for [`popup_menu`].
extern "C" fn context_action(_this: Id, _cmd: Sel, sender: Id) {
    let tag = unsafe { msg_i64(sender, sel("tag")) };
    CTX.with(|c| c.borrow_mut().context_pick = Some(tag));
}

/// `validateMenuItem:` — AppKit asks before showing (or key-matching) an item
/// whether it is enabled; the check mark is refreshed at the same time.
extern "C" fn validate_menu_item(_this: Id, _cmd: Sel, item: Id) -> Bool {
    let tag = unsafe { msg_i64(item, sel("tag")) };
    if tag == MENU_QUIT_TAG {
        return Bool::YES;
    }
    let state = CTX.with(|c| c.borrow().menu_states.get(&tag).copied());
    let Some(MenuState {
        enabled, checked, ..
    }) = state
    else {
        return Bool::NO;
    };
    let on = i64::from(checked == Some(true)); // NSControlStateValueOn = 1
    unsafe { msg_void_i64(item, sel("setState:"), on) };
    Bool::from(enabled)
}

/// The `NSObject` subclass whose instance is the target of the menu bar's
/// items.
fn menu_target() -> Id {
    let existing = CTX.with(|c| c.borrow().menu_target);
    if !existing.is_null() {
        return existing;
    }
    let name = c"StippleMenuTarget";
    unsafe {
        let mut cls = objc_getClass(name.as_ptr());
        if cls.is_null() {
            cls = objc_allocateClassPair(class("NSObject"), name.as_ptr(), 0);
            class_addMethod(
                cls,
                sel("stippleMenuAction:"),
                menu_action as *const c_void,
                c"v@:@".as_ptr(),
            );
            class_addMethod(
                cls,
                sel("validateMenuItem:"),
                validate_menu_item as *const c_void,
                c"c@:@".as_ptr(),
            );
            class_addMethod(
                cls,
                sel("stippleContextAction:"),
                context_action as *const c_void,
                c"v@:@".as_ptr(),
            );
            class_addMethod(
                cls,
                sel("menuWillOpen:"),
                menu_check::menu_will_open as *const c_void,
                c"v@:@".as_ptr(),
            );
            class_addMethod(
                cls,
                sel("stippleTrayAction:"),
                tray_action as *const c_void,
                c"v@:@".as_ptr(),
            );
            objc_registerClassPair(cls);
        }
        let target = msg_id(msg_id(cls, sel("alloc")), sel("init"));
        CTX.with(|c| c.borrow_mut().menu_target = target);
        target
    }
}

/// A new `NSMenuItem` (retained: add it to a menu, then release it).
unsafe fn menu_item(title: &str, action: Option<Sel>, key: &str, mask: u64) -> Id {
    let init: unsafe extern "C" fn(Id, Sel, Id, Sel, Id) -> Id =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    let item = unsafe {
        init(
            msg_id(class("NSMenuItem"), sel("alloc")),
            sel("initWithTitle:action:keyEquivalent:"),
            nsstring(title),
            action.unwrap_or(std::ptr::null_mut()),
            nsstring(key),
        )
    };
    if mask != 0 {
        unsafe { msg_void_u64(item, sel("setKeyEquivalentModifierMask:"), mask) };
    }
    item
}

/// A new `NSMenu` titled `title` (retained).
unsafe fn ns_menu(title: &str) -> Id {
    unsafe {
        msg_id_id(
            msg_id(class("NSMenu"), sel("alloc")),
            sel("initWithTitle:"),
            nsstring(title),
        )
    }
}

/// Add `item` to `menu`, which retains it, and drop our reference.
unsafe fn add_item(menu: Id, item: Id) {
    unsafe {
        msg_void_id(menu, sel("addItem:"), item);
        msg_void(item, sel("release"));
    }
}

/// Add an item that opens `submenu` (retained; released here).
unsafe fn add_submenu(menu: Id, title: &str, submenu: Id) {
    unsafe {
        let item = menu_item(title, None, "", 0);
        msg_void_id(item, sel("setSubmenu:"), submenu);
        msg_void(submenu, sel("release"));
        add_item(menu, item);
    }
}

/// Fill `menu` with `items`, targeting the menu target. A menu bar's
/// commands record their state for validation; a context menu's (`context`)
/// are enabled or not up front, as it doesn't validate.
unsafe fn fill_menu(menu: Id, items: &[NativeMenuItem], target: Id, context: bool) {
    if context {
        unsafe { msg_void_bool(menu, sel("setAutoenablesItems:"), false) };
    }
    let action = sel(if context {
        "stippleContextAction:"
    } else {
        "stippleMenuAction:"
    });
    for item in items {
        match item {
            NativeMenuItem::Action {
                id,
                label,
                shortcut,
                enabled,
                checked,
            } => {
                let (key, mask) = shortcut
                    .as_ref()
                    .and_then(input::mac_key_equivalent)
                    .unwrap_or_default();
                let tag = i64::from(*id);
                unsafe {
                    let it = menu_item(&mnemonic(label).0, Some(action), &key, mask);
                    msg_void_id(it, sel("setTarget:"), target);
                    msg_void_i64(it, sel("setTag:"), tag);
                    msg_void_i64(it, sel("setState:"), i64::from(*checked == Some(true)));
                    if context {
                        msg_void_bool(it, sel("setEnabled:"), *enabled);
                    }
                    add_item(menu, it);
                }
                if !context {
                    CTX.with(|c| {
                        let state = MenuState {
                            enabled: *enabled,
                            checked: *checked,
                            shortcut: *shortcut,
                        };
                        c.borrow_mut().menu_states.insert(tag, state);
                    });
                }
            }
            NativeMenuItem::Separator => unsafe {
                let sep = msg_id(class("NSMenuItem"), sel("separatorItem"));
                msg_void_id(menu, sel("addItem:"), sep);
            },
            NativeMenuItem::Submenu(sub) => unsafe {
                let title = mnemonic(&sub.label).0;
                let m = ns_menu(&title);
                fill_menu(m, &sub.items, target, context);
                if !context {
                    dock::prepare(m, sub.role);
                    if let Some(role) = sub.role {
                        dock::apply_roles(&[(m, role)]);
                    }
                }
                add_submenu(menu, &title, m);
            },
        }
    }
}

/// Show `menu` as a context menu at `at` (points from the content view's
/// top-left; the view is flipped) and wait while AppKit tracks it.
unsafe fn popup_menu(view: Id, menu: &NativeMenu, at: Point) -> MenuPopup {
    if view.is_null() {
        return MenuPopup::Unsupported;
    }
    let target = menu_target();
    CTX.with(|c| c.borrow_mut().context_pick = None);
    unsafe {
        let m = ns_menu("");
        fill_menu(m, &menu.items, target, true);
        menu_check::watch(m, target);
        let pop: unsafe extern "C" fn(Id, Sel, Id, CgPoint, Id) -> i8 =
            std::mem::transmute(objc_msgSend as *const c_void);
        pop(
            m,
            sel("popUpMenuPositioningItem:atLocation:inView:"),
            std::ptr::null_mut(),
            CgPoint { x: at.x, y: at.y },
            view,
        );
        msg_void(m, sel("release"));
    }
    let picked = CTX.with(|c| c.borrow_mut().context_pick.take());
    menu_check::popup_closed(picked);
    match picked {
        Some(tag) if tag > 0 => MenuPopup::Picked(tag as u32),
        _ => MenuPopup::Dismissed,
    }
}

// ---- The tray icon: NSStatusItem ----------------------------------------------

/// `stippleTrayAction:` — the status item, which has no menu, was clicked.
extern "C" fn tray_action(_this: Id, _cmd: Sel, _sender: Id) {
    CTX.with(|c| c.borrow_mut().pending.push(Event::TrayActivated));
}

/// Show `tray` as an `NSStatusItem` in the menu bar's status area, or remove
/// it. A click opens its menu (or, without one, reports
/// [`Event::TrayActivated`]).
unsafe fn set_status_item(tray: Option<&NativeTray>) -> bool {
    unsafe {
        let bar = msg_id(class("NSStatusBar"), sel("systemStatusBar"));
        let existing = CTX.with(|c| c.borrow().status_item);
        CTX.with(|c| {
            c.borrow_mut().menu_states.retain(|&tag, _| {
                !(i64::from(TRAY_ID_BASE)..i64::from(DOCK_ID_BASE)).contains(&tag)
            })
        });
        let Some(tray) = tray else {
            if !existing.is_null() {
                msg_void_id(bar, sel("removeStatusItem:"), existing);
                msg_void(existing, sel("release"));
                CTX.with(|c| c.borrow_mut().status_item = std::ptr::null_mut());
            }
            return false;
        };
        if bar.is_null() {
            return false;
        }
        let item = if existing.is_null() {
            // NSVariableStatusItemLength.
            let with_length: unsafe extern "C" fn(Id, Sel, f64) -> Id =
                std::mem::transmute(objc_msgSend as *const c_void);
            let item = with_length(bar, sel("statusItemWithLength:"), -1.0);
            if item.is_null() {
                return false;
            }
            msg_id(item, sel("retain"));
            CTX.with(|c| c.borrow_mut().status_item = item);
            item
        } else {
            existing
        };
        let button = msg_id(item, sel("button"));
        if button.is_null() {
            return false;
        }
        match &tray.icon {
            Some(icon) => {
                let image = ns_image(icon);
                if !image.is_null() {
                    // The status bar is 22 points tall; icons are 18.
                    msg_void_size(
                        image,
                        sel("setSize:"),
                        CgSize {
                            width: 18.0,
                            height: 18.0,
                        },
                    );
                    msg_void_id(button, sel("setImage:"), image);
                    msg_void(image, sel("release"));
                }
                msg_void_id(button, sel("setTitle:"), nsstring(""));
            }
            None => {
                msg_void_id(button, sel("setImage:"), std::ptr::null_mut());
                let title = if tray.tooltip.is_empty() {
                    "\u{25CF}"
                } else {
                    &tray.tooltip
                };
                msg_void_id(button, sel("setTitle:"), nsstring(title));
            }
        }
        msg_void_id(button, sel("setToolTip:"), nsstring(&tray.tooltip));
        let target = menu_target();
        if tray.menu.is_empty() {
            msg_void_id(item, sel("setMenu:"), std::ptr::null_mut());
            msg_void_id(button, sel("setTarget:"), target);
            let action: unsafe extern "C" fn(Id, Sel, Sel) =
                std::mem::transmute(objc_msgSend as *const c_void);
            action(button, sel("setAction:"), sel("stippleTrayAction:"));
        } else {
            let menu = ns_menu("");
            fill_menu(menu, &tray.menu, target, false);
            msg_void_id(item, sel("setMenu:"), menu);
            msg_void(menu, sel("release"));
        }
        if std::env::var_os("STIPPLE_DEBUG_SHELL").is_some() {
            let window = msg_id(button, sel("window"));
            eprintln!(
                "stipple shell: NSStatusItem button={:?} in a window={}",
                button,
                !window.is_null()
            );
        }
        true
    }
}

/// Install `bar` as the application's main menu: the standard application
/// menu (About, the app's Services menu if it has one, Hide, Hide Others,
/// Show All, Quit) followed by the app's menus, the Window, Services and Help
/// ones made AppKit's.
unsafe fn install_menu_bar(bar: &NativeMenuBar) {
    let target = menu_target();
    // Keep the tray menu's states.
    CTX.with(|c| {
        c.borrow_mut()
            .menu_states
            .retain(|&tag, _| tag >= i64::from(TRAY_ID_BASE))
    });
    let name = &bar.app_name;
    const CMD: u64 = 1 << 20;
    const OPTION: u64 = 1 << 19;
    unsafe {
        let main = ns_menu("");
        let app_menu = ns_menu(name);
        let about = format!("About {name}");
        add_item(
            app_menu,
            menu_item(&about, Some(sel("orderFrontStandardAboutPanel:")), "", 0),
        );
        msg_void_id(
            app_menu,
            sel("addItem:"),
            msg_id(class("NSMenuItem"), sel("separatorItem")),
        );
        // The roles the bar's menus play, for once the main menu holds them.
        let mut roles = Vec::new();
        // A Services menu goes in the application menu.
        for menu in bar
            .menus
            .iter()
            .filter(|m| m.role == Some(MenuRole::Services))
        {
            let title = mnemonic(&menu.label).0;
            let m = ns_menu(&title);
            fill_menu(m, &menu.items, target, false);
            roles.push((m, MenuRole::Services));
            add_submenu(app_menu, &title, m);
            msg_void_id(
                app_menu,
                sel("addItem:"),
                msg_id(class("NSMenuItem"), sel("separatorItem")),
            );
        }
        let hide = format!("Hide {name}");
        add_item(app_menu, menu_item(&hide, Some(sel("hide:")), "h", CMD));
        add_item(
            app_menu,
            menu_item(
                "Hide Others",
                Some(sel("hideOtherApplications:")),
                "h",
                CMD | OPTION,
            ),
        );
        add_item(
            app_menu,
            menu_item("Show All", Some(sel("unhideAllApplications:")), "", 0),
        );
        msg_void_id(
            app_menu,
            sel("addItem:"),
            msg_id(class("NSMenuItem"), sel("separatorItem")),
        );
        let quit = format!("Quit {name}");
        let quit = menu_item(&quit, Some(sel("stippleMenuAction:")), "q", CMD);
        msg_void_id(quit, sel("setTarget:"), target);
        msg_void_i64(quit, sel("setTag:"), MENU_QUIT_TAG);
        add_item(app_menu, quit);
        add_submenu(main, name, app_menu);

        for menu in &bar.menus {
            if menu.role == Some(MenuRole::Services) {
                continue;
            }
            let title = mnemonic(&menu.label).0;
            let m = ns_menu(&title);
            fill_menu(m, &menu.items, target, false);
            dock::prepare(m, menu.role);
            if let Some(role) = menu.role {
                roles.push((m, role));
            }
            add_submenu(main, &title, m);
        }
        let app = msg_id(class("NSApplication"), sel("sharedApplication"));
        msg_void_id(app, sel("setMainMenu:"), main);
        dock::apply_roles(&roles);
        msg_void(main, sel("release"));
    }
}

fn register_view_class() -> Class {
    let name = c"StippleView";
    unsafe {
        let existing = objc_getClass(name.as_ptr());
        if !existing.is_null() {
            return existing;
        }
        let superclass = class("NSView");
        let cls = objc_allocateClassPair(superclass, name.as_ptr(), 0);
        let draw_types = c"v@:{CGRect={CGPoint=dd}{CGSize=dd}}";
        class_addMethod(
            cls,
            sel("drawRect:"),
            draw_rect as *const c_void,
            draw_types.as_ptr(),
        );
        let flip_types = c"c@:";
        class_addMethod(
            cls,
            sel("isFlipped"),
            is_flipped as *const c_void,
            flip_types.as_ptr(),
        );
        // The window delegate's methods (closing, moves, state changes).
        geometry::add_methods(cls);
        // Notification observer: void return, takes the notification (v@:@).
        let close_types = c"v@:@";
        class_addMethod(
            cls,
            sel("stippleAppearanceChanged:"),
            appearance_changed as *const c_void,
            close_types.as_ptr(),
        );
        class_addMethod(
            cls,
            sel("stippleLocaleChanged:"),
            locale_changed as *const c_void,
            close_types.as_ptr(),
        );
        // NSAccessibility overrides: BOOL (c@:) and id (@@:) returns.
        let bool_types = c"c@:";
        let id_types = c"@@:";
        class_addMethod(
            cls,
            sel("isAccessibilityElement"),
            acc_is_element as *const c_void,
            bool_types.as_ptr(),
        );
        class_addMethod(
            cls,
            sel("accessibilityRole"),
            acc_role as *const c_void,
            id_types.as_ptr(),
        );
        class_addMethod(
            cls,
            sel("accessibilityLabel"),
            acc_label as *const c_void,
            id_types.as_ptr(),
        );
        class_addMethod(
            cls,
            sel("accessibilityChildren"),
            acc_children as *const c_void,
            id_types.as_ptr(),
        );
        class_addMethod(
            cls,
            sel("accessibilityFocusedUIElement"),
            ax_focus::focused_ui_element as *const c_void,
            id_types.as_ptr(),
        );
        text_input::add_methods(cls);
        dnd::add_methods(cls);
        lifecycle::add_window_methods(cls);
        objc_registerClassPair(cls);
        cls
    }
}

/// One `NSWindow` and its `StippleView`, with what the backend keeps for it.
/// Lives in [`WINDOWS`] while open; the view (which is also the window's
/// delegate) finds it again from AppKit's callbacks.
struct MacWindow {
    /// Our id for it (`WindowId`), counting from 1.
    id: u64,
    window: Id,
    view: Id,
    /// The content's size in physical pixels, and the scale.
    size: Cell<PhysicalSize>,
    scale: Cell<f64>,
    fb: RefCell<Framebuffer>,
    /// The `CAMetalLayer` a GPU renderer presents into, once one asked.
    metal: RefCell<Option<super::metal_layer::MetalLayer>>,
    /// Accessible label exposed to NSAccessibility (the window title).
    a11y_label: RefCell<String>,
    /// The current accessibility tree (pushed each frame by the App). The view's
    /// `accessibilityChildren` builds native elements from this on demand.
    a11y_tree: RefCell<Option<crate::platform::access::A11yNode>>,
    /// The native elements vended for `a11y_tree` (a retained `NSArray`) and
    /// the window frame they were placed for; see [`acc_children`].
    a11y_elements: RefCell<Option<(Id, [f64; 4])>>,
    /// Every element made for the tree, by what it stands for, kept for the
    /// next tree (see [`ax_value::Kept`]).
    a11y_kept: RefCell<ax_value::Kept>,
    /// The cursor the app asked for, set again on each mouse move over the
    /// view (AppKit resets it at the window's edges and title bar).
    cursor: Cell<CursorIcon>,
    /// Whether the pointer is locked to this window (see `pointer::lock`).
    pointer_locked: Cell<bool>,
    /// The focused text field, for the input method (see `text_input`).
    ime: RefCell<Option<crate::platform::ImeState>>,
    /// Geometry and state as AppKit last reported them (see `geometry`).
    info: Cell<WindowInfo>,
    /// The frame's top-left and the content size the window last had while
    /// neither zoomed nor fullscreen (its restored bounds), and whether it is
    /// on its way into either (so the frames AppKit animates through aren't
    /// taken for them).
    normal: Cell<Option<(Point, Size)>>,
    leaving_normal: Cell<bool>,
    /// The app closed it (or AppKit did): drop it once the handler returns.
    closing: Cell<bool>,
    /// It asked for HDR output (`WindowAttributes::hdr`): it redraws when
    /// its display's headroom may have changed (see `geometry::headroom`).
    hdr: bool,
}

// Cocoa is single-threaded (main thread); the backend runs there.
thread_local! {
    /// The open windows, in the order they opened.
    static WINDOWS: RefCell<Vec<Rc<MacWindow>>> = const { RefCell::new(Vec::new()) };
    /// The next window's id.
    static NEXT_ID: Cell<u64> = const { Cell::new(1) };
    /// The view that observes appearance changes (the first one), kept alive
    /// for the process.
    static OBSERVER: Cell<Id> = const { Cell::new(std::ptr::null_mut()) };
}

/// The open window whose content view is `view`.
fn window_for_view(view: Id) -> Option<Rc<MacWindow>> {
    WINDOWS.with(|w| w.borrow().iter().find(|w| w.view == view).cloned())
}

/// The open window that is `window`.
fn window_for_ns(window: Id) -> Option<Rc<MacWindow>> {
    WINDOWS.with(|w| w.borrow().iter().find(|w| w.window == window).cloned())
}

/// Every open window (a snapshot: the handler may open or close some).
fn all_windows() -> Vec<Rc<MacWindow>> {
    WINDOWS.with(|w| w.borrow().clone())
}

/// The window the last event came from (whose view the input method and
/// context menus use), else the first open one.
fn active_window() -> Option<Rc<MacWindow>> {
    let view = CTX.with(|c| c.borrow().view);
    window_for_view(view).or_else(|| all_windows().into_iter().next())
}

/// Make `w` the window the input method follows: its view takes the key
/// events, and its focused field is the one composed into.
fn activate(w: &MacWindow) {
    CTX.with(|c| {
        let mut c = c.borrow_mut();
        if c.view != w.view {
            c.view = w.view;
            c.window = w.window;
            c.ime = w.ime.borrow().clone();
            c.marked.clear();
        }
    });
}

impl MacWindow {
    fn wid(&self) -> WindowId {
        WindowId(self.id)
    }
}

impl Window for MacWindow {
    fn request_attention(&self, kind: Option<crate::platform::UserAttention>) {
        lifecycle::request_attention(kind);
    }
    fn beep(&self) {
        lifecycle::beep();
    }
    fn set_badge(&self, label: Option<&str>) {
        lifecycle::set_badge(label);
    }
    fn set_progress(&self, progress: Option<f64>) {
        lifecycle::set_progress(progress);
    }
    fn set_drop_accepted(&self, accepted: bool) {
        CTX.with(|c| c.borrow_mut().drop_accepted = accepted);
    }
    fn start_drag(&self, data: &crate::platform::DropData) -> bool {
        // A dragging session begins from an event: the loop begins it with
        // the mouse-dragged event being handled, once the handler returns.
        if !data.can_leave_app() {
            return false;
        }
        CTX.with(|c| c.borrow_mut().drag_out = Some(data.clone()));
        true
    }
    fn set_ime(&self, state: Option<&crate::platform::ImeState>) {
        *self.ime.borrow_mut() = state.cloned();
        // Only the active window's field is the input method's.
        if CTX.with(|c| c.borrow().view) == self.view {
            text_input::set_state(state);
        }
    }
    fn set_option_as_meta(&self, option: crate::platform::OptionAsMeta) {
        CTX.with(|c| c.borrow_mut().option_as_meta = option);
    }
    fn id(&self) -> WindowId {
        self.wid()
    }
    fn inner_size(&self) -> PhysicalSize {
        self.size.get()
    }
    fn scale_factor(&self) -> ScaleFactor {
        ScaleFactor::new(self.scale.get())
    }
    fn request_redraw(&self) {
        unsafe { msg_void_bool(self.view, sel("setNeedsDisplay:"), true) };
    }
    fn set_title(&self, title: &str) {
        unsafe { msg_void_id(self.window, sel("setTitle:"), nsstring(title)) };
        *self.a11y_label.borrow_mut() = title.to_string();
        debug_window(format_args!("title {:#x} {:?}", self.id, self.title()));
    }
    fn create_surface(&self) -> Box<dyn Surface> {
        Box::new(MacSurface {
            size: self.size.get(),
            view: self.view,
        })
    }
    fn gpu_layer(&self) -> Option<crate::platform::GpuLayer> {
        let mut metal = self.metal.borrow_mut();
        if metal.is_none() {
            unsafe {
                // A layer-backed view, with the Metal layer over its own.
                msg_void_bool(self.view, sel("setWantsLayer:"), true);
                let parent = msg_id(self.view, sel("layer"));
                let opaque = !self.fb.borrow().alpha();
                *metal = super::metal_layer::MetalLayer::attach(parent, opaque);
            }
        }
        let layer = metal.as_mut()?;
        let (size, scale) = (self.size.get(), self.scale.get());
        unsafe { layer.fit(size.width as f64 / scale, size.height as f64 / scale, scale) };
        let live = crate::platform::native::os_views::any_live(self.view);
        unsafe { layer.present_with_transaction(live) };
        Some(crate::platform::GpuLayer::Metal(layer.layer()))
    }
    fn drop_gpu_layer(&self) {
        if let Some(layer) = self.metal.borrow_mut().take() {
            unsafe {
                layer.detach();
                msg_void_bool(self.view, sel("setNeedsDisplay:"), true);
            }
        }
    }
    fn headroom(&self) -> crate::platform::Headroom {
        unsafe { geometry::headroom(self.window) }
    }
    fn clipboard(&self) -> Option<String> {
        crate::platform::clipboard::text()
    }
    fn set_clipboard(&self, text: &str) {
        crate::platform::clipboard::set_text(text);
    }
    fn read_clipboard(
        &self,
        kind: crate::platform::clipboard::ClipboardKind,
        formats: crate::platform::clipboard::ClipboardFormats,
    ) -> crate::platform::clipboard::ClipboardRead {
        // Text, HTML and images; no primary selection here.
        use crate::platform::clipboard::{ClipboardKind, ClipboardRead, read};
        ClipboardRead::Ready(
            (kind == ClipboardKind::Clipboard)
                .then(|| read(formats))
                .flatten(),
        )
    }
    fn write_clipboard(
        &self,
        kind: crate::platform::clipboard::ClipboardKind,
        content: &crate::platform::clipboard::ClipboardContent,
    ) {
        if kind == crate::platform::clipboard::ClipboardKind::Clipboard {
            crate::platform::clipboard::write(content);
        }
    }
    fn set_dark(&self, dark: bool) {
        unsafe { set_window_dark(self.window, dark) };
    }
    fn hosts_native_views(&self) -> bool {
        true
    }
    fn set_native_views(&self, views: &[crate::platform::native::NativeView]) {
        crate::platform::native::os_views::sync(self.view, views);
    }
    fn set_accessibility_tree(&self, root: &crate::platform::access::A11yNode) {
        // Stash the tree; AppKit pulls `accessibilityChildren` lazily, so we just
        // keep the latest one. Adopt the root's name as the view's label too.
        if !root.name.is_empty() {
            *self.a11y_label.borrow_mut() = root.name.clone();
        }
        if self.a11y_tree.borrow().as_ref() == Some(root) {
            return;
        }
        // Focus that moved is announced, once the tree is the view's.
        let moved = root.focus_moved_from(self.a11y_tree.borrow().as_ref());
        // So are alerts (toasts) that appeared.
        let alerts = root.alerts_new_since(self.a11y_tree.borrow().as_ref());
        let old = self.a11y_tree.borrow_mut().replace(root.clone());
        clear_ax_elements(self);
        // And values, selections, expansions and layout that changed.
        ax_value::announce(self.view, old.as_ref(), root);
        if let Some(path) = moved {
            ax_focus::announce(self.view, &path);
        }
        for text in alerts {
            ax_focus::announce_alert(self.view, &text);
        }
    }
    fn set_pointer_lock(&self, locked: bool) -> bool {
        if self.pointer_locked.get() == locked {
            return true;
        }
        let hidden = self.cursor.get() == CursorIcon::Hidden;
        let ok = unsafe { pointer::lock(self.view, locked, hidden) };
        self.pointer_locked.set(locked && ok);
        if locked && !ok {
            unsafe { pointer::lock(self.view, false, hidden) };
        }
        ok
    }
    fn set_cursor(&self, cursor: CursorIcon) {
        self.cursor.set(cursor);
        // The locked pointer stays hidden.
        pointer::set_hidden(cursor == CursorIcon::Hidden || self.pointer_locked.get());
        if cursor != CursorIcon::Hidden {
            unsafe { msg_void(ns_cursor(cursor), sel("set")) };
        }
    }
    fn set_min_size(&self, size: Option<Size>) {
        set_content_limit(self.window, sel("setContentMinSize:"), size, 0.0);
    }
    fn set_max_size(&self, size: Option<Size>) {
        set_content_limit(
            self.window,
            sel("setContentMaxSize:"),
            size,
            f32::MAX as f64,
        );
    }
    fn set_maximized(&self, maximized: bool) {
        if unsafe { msg_bool(self.window, sel("isZoomed")) } != maximized {
            unsafe { msg_void_id(self.window, sel("zoom:"), std::ptr::null_mut()) };
        }
    }
    fn set_fullscreen(&self, fullscreen: bool) {
        let now =
            unsafe { msg_u64(self.window, sel("styleMask")) } & NS_WINDOW_STYLE_FULLSCREEN != 0;
        if now != fullscreen {
            unsafe { msg_void_id(self.window, sel("toggleFullScreen:"), std::ptr::null_mut()) };
        }
    }
    fn set_menu_bar(&self, menu: &NativeMenuBar) -> bool {
        // One menu bar for the app: every window hands the same one over,
        // and only a change is installed.
        thread_local! {
            static INSTALLED: RefCell<Option<NativeMenuBar>> = const { RefCell::new(None) };
        }
        let changed = INSTALLED.with(|i| {
            let mut i = i.borrow_mut();
            let changed = i.as_ref() != Some(menu);
            if changed {
                *i = Some(menu.clone());
            }
            changed
        });
        if changed {
            unsafe { install_menu_bar(menu) };
            debug_window(format_args!("menu app {} menus", menu.menus.len()));
        }
        true
    }
    fn popup_menu(&self, menu: &NativeMenu, at: Point) -> MenuPopup {
        unsafe { popup_menu(self.view, menu, at) }
    }
    fn set_tray(&self, tray: Option<&NativeTray>) -> bool {
        unsafe { set_status_item(tray) }
    }
    fn set_dock_menu(&self, menu: Option<&NativeMenu>) -> bool {
        unsafe { dock::set_dock_menu(menu) };
        true
    }
    fn activate(&self, _token: Option<&str>) {
        unsafe {
            if msg_bool(self.window, sel("isMiniaturized")) {
                msg_void_id(self.window, sel("deminiaturize:"), std::ptr::null_mut());
            }
            let app = msg_id(class("NSApplication"), sel("sharedApplication"));
            msg_void_bool(app, sel("activateIgnoringOtherApps:"), true);
            msg_void_id(
                self.window,
                sel("makeKeyAndOrderFront:"),
                std::ptr::null_mut(),
            );
        }
        debug_window(format_args!("activate {:#x}", self.id));
    }
    fn set_icon(&self, icon: Option<&Pixmap>) {
        // macOS has no per-window icons; this is the app's Dock icon. `nil`
        // restores the bundle's icon.
        unsafe {
            let image = icon.map_or(std::ptr::null_mut(), |i| ns_image(i));
            let app = msg_id(class("NSApplication"), sel("sharedApplication"));
            msg_void_id(app, sel("setApplicationIconImage:"), image);
            if !image.is_null() {
                msg_void(image, sel("release"));
            }
        }
    }
    fn open_window(&self, attrs: WindowAttributes) -> Option<WindowId> {
        let attrs = unsafe { geometry::kept_on_screen(attrs) };
        let w = unsafe { create_window(&attrs) }.ok()?;
        let parent = owned::parent_of(&attrs);
        unsafe {
            if let Some(parent) = parent.filter(|_| attrs.sheet) {
                // A sheet places and shows itself.
                owned::begin_sheet(&w, parent);
            } else {
                // Placed where asked, else centered on its parent, else down
                // and to the right of this one.
                let at = match attrs.position {
                    Some((x, y)) => Some(Point::new(x as f64, y as f64)),
                    None if parent.is_some() => None,
                    None => self
                        .info
                        .get()
                        .position
                        .map(|p| Point::new(p.x + 24.0, p.y + 24.0)),
                };
                match (at, parent) {
                    (Some(p), _) => w.move_to(p),
                    (None, Some(parent)) => owned::center_on(w.window, parent),
                    (None, None) => msg_void_id(w.window, sel("center"), std::ptr::null_mut()),
                }
                if attrs.focus {
                    msg_void_id(w.window, sel("makeKeyAndOrderFront:"), std::ptr::null_mut());
                } else {
                    msg_void_id(w.window, sel("orderFront:"), std::ptr::null_mut());
                }
                if let Some(parent) = parent {
                    owned::add_child(&w, parent);
                }
            }
        }
        unsafe { finish_window(&w, &attrs) };
        // Its first frame comes once the handler returns.
        CTX.with(|c| {
            c.borrow_mut()
                .window_pending
                .push((w.view, Event::RedrawRequested))
        });
        Some(w.wid())
    }
    fn close_window(&self) {
        self.closing.set(true);
    }
    fn set_visible(&self, visible: bool) {
        let s = if visible { "orderFront:" } else { "orderOut:" };
        unsafe { msg_void_id(self.window, sel(s), std::ptr::null_mut()) };
    }
    fn info(&self) -> WindowInfo {
        self.info.get()
    }
    fn set_position(&self, position: Point) {
        self.move_to(position);
        self.debug_frame();
    }
    fn set_inner_size(&self, size: Size) {
        self.resize_content(size);
        self.debug_frame();
    }
    fn set_resize_increments(&self, step: Option<Size>) {
        self.resize_increments(step);
    }
    fn set_minimized(&self, minimized: bool) {
        let s = if minimized {
            "miniaturize:"
        } else {
            "deminiaturize:"
        };
        unsafe { msg_void_id(self.window, sel(s), std::ptr::null_mut()) };
    }
}

/// Set the window's content min or max size (in points); `None` resets it to
/// `unbounded`.
fn set_content_limit(window: Id, setter: Sel, size: Option<Size>, unbounded: f64) {
    let size = size.map_or(
        CgSize {
            width: unbounded,
            height: unbounded,
        },
        // An infinite side is unlimited, too.
        |s| CgSize {
            width: if s.width.is_finite() {
                s.width
            } else {
                unbounded
            },
            height: if s.height.is_finite() {
                s.height
            } else {
                unbounded
            },
        },
    );
    unsafe { msg_void_size(window, setter, size) };
}

#[derive(Debug)]
struct MacSurface {
    size: PhysicalSize,
    /// The content view of the window it presents into.
    view: Id,
}

impl Surface for MacSurface {
    fn resize(&mut self, size: PhysicalSize) {
        self.size = size;
    }
    fn size(&self) -> PhysicalSize {
        self.size
    }
    fn present(&mut self, pixmap: &Pixmap, damage: &[crate::geometry::Rect]) {
        let Some(w) = window_for_view(self.view) else {
            return;
        };
        // Only what changed is copied and redisplayed.
        let (rects, whole) = w.fb.borrow_mut().update(pixmap, damage);
        unsafe { present::invalidate(self.view, &rects, whole, w.scale.get()) };
    }
}

/// `NSWindowStyleMaskMiniaturizable`.
const NS_WINDOW_STYLE_MINIATURIZABLE: u64 = 4;

/// Create an `NSWindow` with a `StippleView` for `attrs`, not yet on screen,
/// and add it to [`WINDOWS`].
///
/// # Safety
/// Main thread, with `NSApplication` set up.
unsafe fn create_window(attrs: &WindowAttributes) -> Result<Rc<MacWindow>, PlatformError> {
    unsafe {
        let content = CgRect {
            origin: CgPoint { x: 0.0, y: 0.0 },
            size: CgSize {
                width: attrs.logical_size.width.max(1.0),
                height: attrs.logical_size.height.max(1.0),
            },
        };
        let mut style =
            NS_WINDOW_STYLE_TITLED | NS_WINDOW_STYLE_CLOSABLE | NS_WINDOW_STYLE_MINIATURIZABLE;
        if attrs.resizable {
            style |= NS_WINDOW_STYLE_RESIZABLE;
        }
        // window = [[NSWindow alloc] initWithContentRect:styleMask:backing:defer:]
        let window: Id = {
            let alloc = msg_id(class("NSWindow"), sel("alloc"));
            let init: unsafe extern "C" fn(Id, Sel, CgRect, u64, u64, bool) -> Id =
                std::mem::transmute(objc_msgSend as *const c_void);
            init(
                alloc,
                sel("initWithContentRect:styleMask:backing:defer:"),
                content,
                style,
                NS_BACKING_BUFFERED,
                false,
            )
        };
        if window.is_null() {
            return Err(PlatformError::Os("NSWindow init failed".into()));
        }

        // view = [[StippleView alloc] initWithFrame:content]
        let view_cls = register_view_class();
        let view: Id = {
            let alloc = msg_id(view_cls, sel("alloc"));
            let init: unsafe extern "C" fn(Id, Sel, CgRect) -> Id =
                std::mem::transmute(objc_msgSend as *const c_void);
            init(alloc, sel("initWithFrame:"), content)
        };
        msg_void_id(window, sel("setContentView:"), view);
        let transparent = attrs.is_transparent();
        if transparent {
            present::make_transparent(window, view, attrs.blur);
        }
        // Take drops of files and text from other applications.
        dnd::register(view);
        // Hear the pointer leave the view, and the user's double-click time.
        pointer::track_exits(view);
        pointer::read_double_click();
        msg_void_id(window, sel("setTitle:"), nsstring(&attrs.title));
        if let Some(dark) = attrs.dark {
            // A window's appearance sets its title bar to match the content.
            set_window_dark(window, dark);
        }
        // One view hears the system's appearance changes for the app; it is
        // kept alive (an extra retain) after its window closes.
        if OBSERVER.with(|o| o.get().is_null()) {
            observe_appearance(view);
            msg_id(view, sel("retain"));
            OBSERVER.with(|o| o.set(view));
        }
        // We close and release windows ourselves (see `close_windows`), so
        // closing must not free them under us.
        msg_void_bool(window, sel("setReleasedWhenClosed:"), false);
        // Deliver NSMouseMoved, not just drags: hover, and the wheel's target
        // (the app scrolls what's under the last pointer position), need it.
        msg_void_bool(window, sel("setAcceptsMouseMovedEvents:"), true);
        // The view is the window's delegate: closing, moves and state changes
        // (see `geometry`).
        msg_void_id(window, sel("setDelegate:"), view);
        // The view takes key events, so its input context is the active one.
        msg_id_id(window, sel("makeFirstResponder:"), view);
        msg_void_u64(
            window,
            sel("setCollectionBehavior:"),
            NS_COLLECTION_FULLSCREEN_PRIMARY,
        );
        // Frames are drawn in sRGB (see `present`).
        present::use_srgb(window);
        // The window is laid out in points; the framebuffer is in physical pixels.
        let scale = msg_f64(window, sel("backingScaleFactor"));
        let size = ScaleFactor::new(scale).to_physical(attrs.logical_size);
        let id = NEXT_ID.with(|n| {
            let id = n.get();
            n.set(id + 1);
            id
        });
        let w = Rc::new(MacWindow {
            id,
            window,
            view,
            size: Cell::new(size),
            scale: Cell::new(scale),
            fb: RefCell::new(Framebuffer::new(transparent)),
            metal: RefCell::new(None),
            a11y_label: RefCell::new(attrs.title.clone()),
            a11y_tree: RefCell::new(None),
            a11y_elements: RefCell::new(None),
            a11y_kept: RefCell::new(Default::default()),
            cursor: Cell::new(CursorIcon::Default),
            pointer_locked: Cell::new(false),
            ime: RefCell::new(None),
            info: Cell::new(WindowInfo::from_size(size, ScaleFactor::new(scale))),
            normal: Cell::new(None),
            leaving_normal: Cell::new(false),
            closing: Cell::new(false),
            hdr: attrs.hdr,
        });
        if attrs.hdr {
            geometry::observe_screens(view);
        }
        w.set_min_size(attrs.min_size);
        w.set_max_size(attrs.max_size);
        if attrs.icon.is_some() {
            w.set_icon(attrs.icon.as_ref());
        }
        if attrs.resize_increments.is_some() {
            w.resize_increments(attrs.resize_increments);
        }
        WINDOWS.with(|ws| ws.borrow_mut().push(w.clone()));
        if CTX.with(|c| c.borrow().view.is_null()) {
            activate(&w);
        }
        Ok(w)
    }
}

/// The last steps for a window on screen: zoom and fullscreen (which act on a
/// window that is shown), then its starting geometry, without reporting what
/// AppKit said while it was being set up.
///
/// # Safety
/// `w` must be a window from [`create_window`].
unsafe fn finish_window(w: &MacWindow, attrs: &WindowAttributes) {
    // The frame it opens with is the one it restores to.
    w.note_normal();
    if attrs.maximized {
        w.set_maximized(true);
    }
    if attrs.fullscreen {
        w.set_fullscreen(true);
    }
    CTX.with(|c| {
        c.borrow_mut()
            .window_pending
            .retain(|(view, e)| *view != w.view || *e != Event::WindowChanged)
    });
    w.info.set(w.read_info());
    debug_window(format_args!("opened {:#x} {:?}", w.id, w.title()));
}

/// Close and forget the windows the app (or AppKit) closed.
///
/// # Safety
/// Main thread, outside AppKit callbacks for these windows.
unsafe fn close_windows() {
    let closed: Vec<Rc<MacWindow>> = WINDOWS.with(|ws| {
        let mut ws = ws.borrow_mut();
        let (closed, open) = std::mem::take(&mut *ws)
            .into_iter()
            .partition(|w| w.closing.get());
        *ws = open;
        closed
    });
    for w in closed {
        clear_ax_elements(&w);
        w.a11y_kept.borrow_mut().clear();
        crate::platform::native::os_views::forget(w.view);
        if let Some(layer) = w.metal.borrow_mut().take() {
            unsafe { layer.detach() };
        }
        unsafe {
            // No more callbacks into a window we no longer know.
            msg_void_id(w.window, sel("setDelegate:"), std::ptr::null_mut());
            if w.hdr {
                geometry::forget_screens(w.view);
            }
            owned::closing(&w);
            msg_void_id(w.window, sel("orderOut:"), std::ptr::null_mut());
            msg_void(w.window, sel("close"));
            msg_void(w.window, sel("release"));
            // The window held the view; this drops our own reference.
            msg_void(w.view, sel("release"));
        }
        CTX.with(|c| {
            let mut c = c.borrow_mut();
            c.window_pending.retain(|(view, _)| *view != w.view);
            if c.view == w.view {
                c.view = std::ptr::null_mut();
                c.window = std::ptr::null_mut();
                c.ime = None;
                c.marked.clear();
            }
        });
        debug_window(format_args!("closed {:#x}", w.id));
    }
    // The input method follows another window.
    if CTX.with(|c| c.borrow().view.is_null())
        && let Some(w) = all_windows().into_iter().next()
    {
        activate(&w);
    }
}

/// Queue `event` for the window whose view is `view`, delivered once
/// AppKit's handling of the current event returns (a live OS control's
/// action, `native::os_views`).
pub(crate) fn queue_event(view: Id, event: Event) {
    CTX.with(|c| c.borrow_mut().window_pending.push((view, event)));
    // The loop delivers it once it turns, which a wait would hold up.
    crate::platform::wake::wake();
}

/// Deliver the events AppKit raised inside its callbacks: a window's (drops,
/// close requests, moves, a new window's first frame) to that window, and the
/// app's (menu and tray picks) to the active one. Returns whether the handler
/// asked to exit.
fn deliver_pending<H>(handler: &mut H) -> bool
where
    H: FnMut(Event, &dyn Window) -> ControlFlow,
{
    loop {
        let (windowed, app) = CTX.with(|c| {
            let mut c = c.borrow_mut();
            (
                std::mem::take(&mut c.window_pending),
                std::mem::take(&mut c.pending),
            )
        });
        if windowed.is_empty() && app.is_empty() {
            return false;
        }
        for (view, event) in windowed {
            if let Some(w) = window_for_view(view)
                && !w.closing.get()
                && handler(event, &*w) == ControlFlow::Exit
            {
                return true;
            }
        }
        for event in app {
            if let Some(w) = active_window()
                && handler(event, &*w) == ControlFlow::Exit
            {
                return true;
            }
        }
    }
}

/// Create the first NSWindow with our drawing view, render the initial frame,
/// and run a hand-rolled Cocoa event loop: each iteration dequeues one
/// `NSEvent`, translates it to a Stipple event for the handler against the
/// window it belongs to, then forwards it to AppKit. More windows open with
/// [`Window::open_window`]. The loop exits when the handler returns
/// [`ControlFlow::Exit`], the last window closes, or the app quits.
pub(crate) fn run<H>(attrs: WindowAttributes, mut handler: H) -> Result<(), PlatformError>
where
    H: FnMut(Event, &dyn Window) -> ControlFlow,
{
    unsafe {
        let app = msg_id(class("NSApplication"), sel("sharedApplication"));
        if app.is_null() {
            return Err(PlatformError::Os("NSApplication unavailable".into()));
        }
        msg_void_i64(app, sel("setActivationPolicy:"), ACTIVATION_REGULAR);
        // Quitting from the Dock or by logging out asks the app first.
        lifecycle::install_app_delegate(app);

        let attrs = geometry::kept_on_screen(attrs);
        let primary = create_window(&attrs)?;
        let (window, view) = (primary.window, primary.view);
        handler(Event::RedrawRequested, &*primary); // populate the framebuffer + a11y tree

        // Self-check the NSAccessibility wiring (real objc dispatch) for CI:
        // cross-process AX reads need TCC approval the runner won't grant, so we
        // query our own view's accessibility attributes and print them. Runs after
        // the first frame so the App has pushed the accessibility tree.
        if std::env::var("STIPPLE_COCOA_A11Y").is_ok() {
            let role = nsstring_to_string(msg_id(view, sel("accessibilityRole")));
            let label = nsstring_to_string(msg_id(view, sel("accessibilityLabel")));
            let is_el = msg_bool(view, sel("isAccessibilityElement"));
            println!("Cocoa a11y: element={is_el} role={role} label={label}");
            // CI captures just this window with `screencapture -l <number>`.
            let number: i64 = {
                let f: unsafe extern "C" fn(Id, Sel) -> i64 =
                    std::mem::transmute(objc_msgSend as *const c_void);
                f(window, sel("windowNumber"))
            };
            println!("Cocoa window number: {number}");
            // Walk the vended element tree the same way an assistive client would
            // — `-accessibilityChildren` recursively, reading each element's role +
            // label through real objc dispatch. Proves the *full* tree is exposed,
            // not just the root.
            let children = msg_id(view, sel("accessibilityChildren"));
            let n = if children.is_null() {
                0
            } else {
                msg_u64(children, sel("count"))
            };
            println!("Cocoa a11y: children={n}");
            println!("Cocoa ime: {}", text_input::self_check(view));
            for i in 0..n {
                let child = msg_id_u64(children, sel("objectAtIndex:"), i);
                dump_ax(child, 1);
            }
        }

        match attrs.position {
            Some((x, y)) => primary.move_to(Point::new(x as f64, y as f64)),
            None => msg_void_id(window, sel("center"), std::ptr::null_mut()),
        }
        msg_void_id(window, sel("makeKeyAndOrderFront:"), std::ptr::null_mut());
        msg_void_bool(app, sel("activateIgnoringOtherApps:"), true);
        // Needed for nextEventMatchingMask to dequeue events.
        msg_void(app, sel("finishLaunching"));
        menu_check::start(window, view);
        lifecycle::self_test(window);
        dock::self_test();
        keys::self_test();
        finish_window(&primary, &attrs);
        drop(primary);

        // Manual event loop: pull each NSEvent, translate it to a Stipple event
        // for the handler, then forward it to AppKit (drawing, window controls).
        // Poll the content views' bounds for live-resize.
        let distant_future = msg_id(class("NSDate"), sel("distantFuture"));
        let mode = nsstring("kCFRunLoopDefaultMode");
        let next_sel = sel("nextEventMatchingMask:untilDate:inMode:dequeue:");
        let next: unsafe extern "C" fn(Id, Sel, u64, Id, Id, bool) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        let pool_cls = class("NSAutoreleasePool");
        let mut self_drop = std::env::var("STIPPLE_COCOA_DROP").ok();
        // Other threads end the wait by posting an application-defined event,
        // which AppKit allows from any thread.
        crate::platform::wake::install(std::sync::Arc::new(post_wake_event), None);
        // Animation frames are paced by the display, through a CVDisplayLink.
        display_link::install();
        loop {
            // Drain autoreleased objects (the dequeued NSEvent, NSStrings, etc.)
            // each iteration. This hand-rolled loop stands in for
            // `-[NSApplication run]`, which would otherwise manage the pool for
            // us — without it autoreleased objects accumulate for the app's life.
            let pool = msg_id(msg_id(pool_cls, sel("alloc")), sel("init"));

            let mut exit = false;
            // Wait for an event, or until the next timer is due.
            let until = match crate::platform::wake::timeout(std::time::Instant::now()) {
                Some(t) => {
                    let secs = t.as_secs_f64();
                    let f: unsafe extern "C" fn(Id, Sel, f64) -> Id =
                        std::mem::transmute(objc_msgSend as *const c_void);
                    f(class("NSDate"), sel("dateWithTimeIntervalSinceNow:"), secs)
                }
                None => distant_future,
            };
            let ev = next(app, next_sel, u64::MAX, until, mode, true);
            // The drop self-test (`STIPPLE_COCOA_DROP=<path>`), once the loop
            // runs.
            if let Some(path) = self_drop.take() {
                let at = Point::new(100.0, 150.0);
                println!("Cocoa drop: {}", dnd::self_drop(view, &path, at));
            }
            if !ev.is_null() && menu_check::step_event(ev) {
                // A step of the menu self-test, not for the app.
            } else if !ev.is_null() {
                let etype = msg_u64(ev, sel("type"));
                // The window the event is for; one without goes to the active
                // window, and one for a window that isn't ours (the status
                // item's, a menu's) only to AppKit.
                let ns_window = msg_id(ev, sel("window"));
                let target = if ns_window.is_null() {
                    active_window()
                } else {
                    let w = window_for_ns(ns_window);
                    if let Some(w) = &w {
                        activate(w);
                    }
                    w
                };
                if let Some(win) = target.as_ref().filter(|w| !w.closing.get())
                    && matches!(etype, NS_KEY_DOWN | NS_KEY_UP | keys::NS_FLAGS_CHANGED)
                    && crate::platform::native::os_views::text_editing(win.view)
                {
                    // A live OS text field is first responder: its keys are
                    // AppKit's (its field editor, input methods, menus), and
                    // what they did is read back from it.
                    msg_void_id(app, sel("sendEvent:"), ev);
                    crate::platform::native::os_views::poll_text(win.view);
                } else if let Some(win) = target.filter(|w| !w.closing.get()) {
                    let view = win.view;
                    // Positions stay in points, which are logical pixels.
                    let view_h = msg_rect(view, sel("bounds")).size.height;
                    // Every key and modifier change is a raw key first (see
                    // `keys`), after the input method had its look. So is a
                    // media key, a system-defined event, while no media
                    // session takes it.
                    let mut raw = match etype {
                        NS_KEY_DOWN | NS_KEY_UP | keys::NS_FLAGS_CHANGED => {
                            keys::raw_event(etype, ev)
                        }
                        keys::NS_SYSTEM_DEFINED => keys::media_key(ev),
                        _ => None,
                    };
                    // A media key the app doesn't take raw is a key next.
                    let media = raw
                        .as_ref()
                        .filter(|_| etype == keys::NS_SYSTEM_DEFINED)
                        .map(|k| Event::Key {
                            code: k.logical,
                            state: k.state,
                            modifiers: k.modifiers,
                        });
                    // With a text field focused, key-downs go through the input
                    // method instead (and not on to AppKit: we've handled them),
                    // unless an Option key held acts as Meta.
                    let ime = if etype == NS_KEY_DOWN
                        && !raw.as_ref().is_some_and(keys::option_is_meta)
                    {
                        text_input::key_down(view, ev)
                    } else {
                        None
                    };
                    if let Some(done) = ime {
                        let route = done.route();
                        // A key that typed its text is a raw key first, as on
                        // the other platforms: an app that consumes it gets
                        // no text.
                        let mut used = false;
                        if route == text_input::Route::Typed
                            && let Some(key) = raw.take()
                        {
                            let (u, flow) =
                                crate::platform::key::deliver_raw(key, |e| handler(e, &*win));
                            used = u;
                            exit |= flow == ControlFlow::Exit;
                        }
                        if !used && !exit {
                            exit = done
                                .events
                                .into_iter()
                                .any(|event| handler(event, &*win) == ControlFlow::Exit);
                        }
                        // Not text: the key itself, raw first.
                        if route == text_input::Route::Command && !exit {
                            if let Some(key) = raw {
                                let (u, flow) =
                                    crate::platform::key::deliver_raw(key, |e| handler(e, &*win));
                                used = u;
                                exit |= flow == ControlFlow::Exit;
                            }
                            if !used
                                && !exit
                                && let Some(key) = key_event(ev, ButtonState::Pressed)
                            {
                                exit = handler(key, &*win) == ControlFlow::Exit;
                            }
                        }
                    } else {
                        // A raw key the app used goes no further: neither the
                        // usual translation nor AppKit (modifier changes still
                        // go to AppKit, which tracks them).
                        let mut used = false;
                        if let Some(key) = raw {
                            let (u, flow) =
                                crate::platform::key::deliver_raw(key, |e| handler(e, &*win));
                            used = u;
                            exit |= flow == ControlFlow::Exit;
                        }
                        // The locked pointer's motion, unaccelerated or not
                        // as the system has it, instead of moves.
                        // A scroll over a live slider: up or down is the
                        // app's, sideways the slider's.
                        let wheel = if etype == NS_SCROLL_WHEEL {
                            let p = msg_point(ev, sel("locationInWindow"));
                            crate::platform::native::os_views::wheel_route(
                                view,
                                crate::platform::native::os_views::CgPoint {
                                    x: p.x,
                                    y: view_h - p.y,
                                },
                                msg_u64(ev, sel("phase")),
                                msg_u64(ev, sel("momentumPhase")),
                                msg_f64(ev, sel("scrollingDeltaX")),
                                msg_f64(ev, sel("scrollingDeltaY")),
                            )
                        } else {
                            crate::platform::native::os_views::WheelRoute::Both
                        };
                        use crate::platform::native::os_views::WheelRoute;
                        let event = if wheel == WheelRoute::Slider {
                            None
                        } else if etype == keys::NS_SYSTEM_DEFINED {
                            media
                        } else if win.pointer_locked.get() && pointer::is_motion(etype) {
                            let (dx, dy) = (msg_f64(ev, sel("deltaX")), msg_f64(ev, sel("deltaY")));
                            (dx != 0.0 || dy != 0.0).then_some(Event::PointerDelta { dx, dy })
                        } else if pointer::is_press(etype)
                            && crate::platform::native::os_views::owns(view, {
                                let p = msg_point(ev, sel("locationInWindow"));
                                crate::platform::native::os_views::CgPoint {
                                    x: p.x,
                                    y: view_h - p.y,
                                }
                            })
                        {
                            // On a live OS control: AppKit's (its click
                            // tracks the mouse until it's let go).
                            None
                        } else {
                            translate_event(etype, ev, view_h)
                        };
                        if !used
                            && !exit
                            && let Some(event) = event
                            && handler(event, &*win) == ControlFlow::Exit
                        {
                            exit = true;
                        }
                        // The app handed a drag out of the window: AppKit runs
                        // it from here.
                        if let Some(data) = CTX.with(|c| c.borrow_mut().drag_out.take())
                            && !exit
                            && etype == NS_LEFT_MOUSE_DRAGGED
                        {
                            dnd::drag_out::begin(view, ev, &data);
                        }
                        // Forward to AppKit (drawing, window controls) unless
                        // we're exiting on this event.
                        if !exit
                            && !(used && etype != keys::NS_FLAGS_CHANGED)
                            && wheel != WheelRoute::App
                        {
                            msg_void_id(app, sel("sendEvent:"), ev);
                            // A click into a live text field, a selection
                            // dragged in one: read back.
                            crate::platform::native::os_views::poll_text(view);
                        }
                    }
                    // Keep the app's cursor over the content: AppKit resets it
                    // at the window's edges and title bar.
                    if !exit && etype == NS_MOUSE_MOVED && !win.pointer_locked.get() {
                        let p = msg_point(ev, sel("locationInWindow"));
                        let b = msg_rect(view, sel("bounds"));
                        let over =
                            p.x >= 0.0 && p.y >= 0.0 && p.x < b.size.width && p.y < b.size.height;
                        let cursor = win.cursor.get();
                        // A hidden cursor shows over the title bar and edges.
                        pointer::set_hidden(over && cursor == CursorIcon::Hidden);
                        if over && !matches!(cursor, CursorIcon::Default | CursorIcon::Hidden) {
                            msg_void(ns_cursor(cursor), sel("set"));
                        }
                    }
                    // Nor does it stay hidden outside the window.
                    if etype == pointer::NS_MOUSE_EXITED && !win.pointer_locked.get() {
                        pointer::set_hidden(false);
                    }
                } else {
                    msg_void_id(app, sel("sendEvent:"), ev);
                }
            }
            // Deliver what AppKit raised while handling the event (menu picks,
            // drags, close and quit requests, focus, moves), which may also
            // have come while waiting, with no event to show for it.
            if !exit {
                exit = deliver_pending(&mut handler);
            }
            // A wake reaches every window in turn, so each can catch up.
            if !exit && crate::platform::wake::take(std::time::Instant::now()) {
                for w in all_windows() {
                    if !w.closing.get() && handler(Event::Wake, &*w) == ControlFlow::Exit {
                        exit = true;
                        break;
                    }
                }
                if !exit {
                    exit = deliver_pending(&mut handler);
                }
            }

            // Quit (the application menu's item, or the menu self-test).
            if CTX.with(|c| c.borrow().should_close) {
                exit = true;
            }
            if !exit {
                close_windows();
                exit = WINDOWS.with(|ws| ws.borrow().is_empty());
            }
            if exit {
                // The app closed its windows (or quit): take them off screen.
                for w in all_windows() {
                    msg_void_id(w.window, sel("orderOut:"), std::ptr::null_mut());
                }
                msg_void(pool, sel("drain"));
                break;
            }

            // Detect live-resize by polling each view's bounds. The scale
            // changes when the window moves to a display of another density,
            // which also changes the physical size.
            for w in all_windows() {
                let b = msg_rect(w.view, sel("bounds"));
                let scale = msg_f64(w.window, sel("backingScaleFactor"));
                let now = PhysicalSize::new(
                    (b.size.width.max(1.0) * scale).round() as u32,
                    (b.size.height.max(1.0) * scale).round() as u32,
                );
                if now != w.size.get() || scale != w.scale.get() {
                    w.size.set(now);
                    w.scale.set(scale);
                    w.refresh_info();
                    if handler(Event::Resized(now), &*w) == ControlFlow::Exit {
                        exit = true;
                        break;
                    }
                }
            }

            msg_void(pool, sel("drain"));
            if exit {
                break;
            }
        }
        WINDOWS.with(|ws| ws.borrow_mut().clear());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::access::{A11yNode, A11yRole};

    /// A field's placeholder reaches its element as `AXPlaceholderValue`,
    /// read back through objc dispatch as an assistive client reads it.
    #[test]
    fn a_placeholder_is_the_fields_placeholder_value() {
        crate::platform::native::objc::with_pool(|| unsafe {
            let read = |node: &A11yNode| {
                let null = std::ptr::null_mut();
                let mut kept = ax_value::Kept::default();
                let el = build_ax_element(&mut kept, node, null, null, None, 1);
                let hint = nsstring_to_string(msg_id(el, sel("accessibilityPlaceholderValue")));
                kept.clear();
                hint
            };
            let field = A11yNode {
                placeholder: Some("Your name".into()),
                ..A11yNode::new(A11yRole::TextField, "", (0.0, 0.0, 100.0, 20.0))
            };
            assert_eq!(read(&field), "Your name");
            let plain = A11yNode::new(A11yRole::TextField, "Ada", (0.0, 0.0, 100.0, 20.0));
            assert_eq!(read(&plain), "");
        });
    }

    /// A field's text is its `AXValue` (and a checkbox's state), with its
    /// text range attributes, read through objc dispatch.
    #[test]
    fn fields_and_checkboxes_have_values() {
        crate::platform::native::objc::with_pool(|| unsafe {
            let null = std::ptr::null_mut();
            let value = |el: Id| {
                let v = msg_id(el, sel("accessibilityValue"));
                if v.is_null() {
                    String::new()
                } else {
                    nsstring_to_string(msg_id(v, sel("description")))
                }
            };
            let field = A11yNode {
                caret: Some(2),
                text_selection: Some((1, 2)),
                ..A11yNode::new(A11yRole::TextField, "abc", (0.0, 0.0, 100.0, 20.0))
            };
            let mut kept = ax_value::Kept::default();
            let el = build_ax_element(&mut kept, &field, null, null, None, 1);
            assert_eq!(value(el), "abc");
            assert_eq!(
                nsstring_to_string(msg_id(el, sel("accessibilityLabel"))),
                "",
                "the text is the value, not the label too"
            );
            assert_eq!(msg_i64(el, sel("accessibilityNumberOfCharacters")), 3);
            assert_eq!(
                nsstring_to_string(msg_id(el, sel("accessibilitySelectedText"))),
                "b"
            );
            let check = A11yNode {
                checked: Some(true),
                ..A11yNode::new(A11yRole::CheckBox, "Bold", (0.0, 0.0, 20.0, 20.0))
            };
            let el = build_ax_element(&mut kept, &check, null, null, None, 2);
            assert_eq!(value(el), "1");
            assert_eq!(
                nsstring_to_string(msg_id(el, sel("accessibilityRole"))),
                "AXCheckBox"
            );
            kept.clear();
        });
    }

    /// A node's element is the same object from one tree to the next while
    /// the node lives, wherever it moved (a row came in above it), saying
    /// what the node says now and nothing it said before; a node's that went
    /// is let go.
    #[test]
    fn a_nodes_element_is_kept_while_the_node_lives() {
        crate::platform::native::objc::with_pool(|| unsafe {
            let null = std::ptr::null_mut();
            let row = |identity, name: &str| A11yNode {
                identity,
                ..A11yNode::new(A11yRole::Button, name, (0.0, 0.0, 100.0, 20.0))
            };
            let list = |rows| A11yNode {
                identity: 5,
                children: rows,
                ..A11yNode::new(A11yRole::List, "", (0.0, 0.0, 100.0, 200.0))
            };
            let label = |el: Id| nsstring_to_string(msg_id(el, sel("accessibilityLabel")));
            let children = |el: Id| {
                let arr = msg_id(el, sel("accessibilityChildren"));
                (0..msg_u64(arr, sel("count")))
                    .map(|i| msg_id_u64(arr, sel("objectAtIndex:"), i))
                    .collect::<Vec<Id>>()
            };
            let mut kept = ax_value::Kept::default();
            let build = |kept: &mut ax_value::Kept, tree: &A11yNode| {
                kept.start();
                let el = build_ax_element(kept, tree, null, null, None, 5);
                kept.finish();
                el
            };
            let first = build(&mut kept, &list(vec![row(10, "Hello"), row(11, "Bye")]));
            let was = children(first);
            let field = A11yNode {
                identity: 11,
                caret: Some(0),
                placeholder: Some("Reply".into()),
                ..A11yNode::new(A11yRole::TextField, "", (0.0, 0.0, 100.0, 20.0))
            };
            // A message arrives at the top; "Bye" became a field.
            let tree = list(vec![row(12, "New"), row(10, "Hello"), field]);
            let second = build(&mut kept, &tree);
            assert_eq!(second, first, "the list's element is kept");
            let now = children(second);
            assert_eq!(now.len(), 3);
            assert_eq!(now[1], was[0], "Hello's element, one row down");
            assert_eq!(label(now[1]), "Hello");
            assert!(!was.contains(&now[0]), "a new row, a new element");
            assert_ne!(now[2], was[1], "another class, another element");
            // A kept element says only what its node says now.
            let back = build(&mut kept, &list(vec![row(10, "Hello"), row(11, "Bye")]));
            let again = children(back);
            assert_eq!(again[0], now[1]);
            assert_eq!(label(again[1]), "Bye");
            let hint = msg_id(again[1], sel("accessibilityPlaceholderValue"));
            assert!(hint.is_null(), "no field's placeholder left on the button");
            assert_eq!(kept.len(), 3, "the list and its two rows");
            kept.clear();
            assert_eq!(kept.len(), 0);
        });
    }
}
