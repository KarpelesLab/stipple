//! Input methods on macOS: `NSTextInputClient` on the view.
//!
//! While a text field has focus, key-downs go through
//! `-interpretKeyEvents:`, which hands them to the input context (the IME, or
//! the keyboard layout's dead keys). It answers by calling the view back:
//! `setMarkedText:selectedRange:replacementRange:` for the composition,
//! `insertText:replacementRange:` for final text, and `doCommandBySelector:`
//! for keys that aren't text (arrows, Return, Backspace), which then take the
//! usual key path. A key that typed its text with no composition under way
//! (no dead key, no IME preedit) is a raw key first, as on the other
//! platforms; see [`Interpreted::route`]. The candidate window asks
//! `firstRectForCharacterRange:actualRange:` where the caret is, which comes
//! from [`Window::set_ime`](crate::platform::Window::set_ime).

use super::{
    CTX, CgPoint, CgRect, Class, Id, Sel, class, class_addMethod, msg_id, msg_id_id, msg_void,
    msg_void_id, nsstring_to_string, objc_msgSend, responds_to, sel,
};
use crate::platform::ImeState;
use crate::platform::event::{Event, Ime};
use crate::platform::input;
use std::ffi::c_void;

/// `NSRange`, two `NSUInteger`s.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(super) struct NsRange {
    location: u64,
    length: u64,
}

/// `NSNotFound` (`NSIntegerMax`).
const NOT_FOUND: u64 = i64::MAX as u64;

#[link(name = "objc", kind = "dylib")]
unsafe extern "C" {
    fn objc_getProtocol(name: *const i8) -> *mut c_void;
    fn class_addProtocol(cls: Class, protocol: *mut c_void) -> bool;
}

/// The number of UTF-16 code units in `s`, as AppKit counts.
fn utf16_len(s: &str) -> u64 {
    s.encode_utf16().count() as u64
}

/// The text of an `NSString` or `NSAttributedString` argument.
unsafe fn string_arg(s: Id) -> String {
    if s.is_null() {
        return String::new();
    }
    let s = if unsafe { responds_to(s, sel("string")) } {
        unsafe { msg_id(s, sel("string")) }
    } else {
        s
    };
    nsstring_to_string(s)
}

/// What the input context made of one key-down, from its calls back.
#[derive(Debug, Default)]
pub(super) struct Interpreted {
    /// The preedits and commits, in order.
    pub(super) events: Vec<Event>,
    /// It passed the key on as a command (`doCommandBySelector:`), or
    /// inserted only control characters (a Tab or Return as "text"): the key
    /// isn't text.
    pub(super) command: bool,
    /// A composition was under way, or the key started, changed or ended
    /// one (a dead key, an IME's preedit): the input method used the key.
    pub(super) composed: bool,
}

/// Where a key-down goes once the input context has had it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    /// The input method used the key: only what it produced (a preedit, a
    /// commit), no raw key.
    Ime,
    /// The key typed its text, with no composition: the raw key first, and
    /// the text only if the app didn't consume it.
    Typed,
    /// Not text: what the input method produced, if anything, then the key
    /// itself (raw first).
    Command,
}

impl Interpreted {
    /// Where the key goes. A command is a key whatever else happened (as
    /// before a composition existed); text with no composition is a key that
    /// types, which a raw key handler (a terminal) sees first, as the other
    /// platforms give it; and a key that produced nothing was kept by the
    /// input method.
    pub(super) fn route(&self) -> Route {
        if self.command {
            Route::Command
        } else if self.composed || self.events.is_empty() {
            Route::Ime
        } else {
            Route::Typed
        }
    }
}

fn queue(event: Ime) {
    CTX.with(|c| c.borrow_mut().ime_out.events.push(Event::Ime(event)));
}

extern "C" fn insert_text(_this: Id, _cmd: Sel, string: Id, _replace: NsRange) {
    let text = unsafe { string_arg(string) };
    let had_marked = CTX.with(|c| {
        let mut c = c.borrow_mut();
        let had = !std::mem::take(&mut c.marked).is_empty();
        c.ime_out.composed |= had;
        had
    });
    if !text.is_empty() && !text.chars().all(char::is_control) {
        queue(Ime::Commit(text));
    } else if had_marked {
        queue(Ime::Preedit {
            text: String::new(),
            cursor: None,
        });
    } else if !text.is_empty() {
        // A Tab or Return the input context typed: it's a key.
        CTX.with(|c| c.borrow_mut().ime_out.command = true);
    }
}

extern "C" fn set_marked_text(
    _this: Id,
    _cmd: Sel,
    string: Id,
    selected: NsRange,
    _replace: NsRange,
) {
    let text = unsafe { string_arg(string) };
    let start = input::utf16_to_byte(&text, selected.location as usize);
    let end = input::utf16_to_byte(
        &text,
        selected.location.saturating_add(selected.length) as usize,
    );
    CTX.with(|c| {
        let mut c = c.borrow_mut();
        c.marked = text.clone();
        c.ime_out.composed = true;
    });
    queue(Ime::Preedit {
        text,
        cursor: Some((start, end)),
    });
}

extern "C" fn unmark_text(_this: Id, _cmd: Sel) {
    let marked = CTX.with(|c| std::mem::take(&mut c.borrow_mut().marked));
    if !marked.is_empty() {
        CTX.with(|c| c.borrow_mut().ime_out.composed = true);
        queue(Ime::Commit(marked));
    }
}

extern "C" fn has_marked_text(_this: Id, _cmd: Sel) -> bool {
    CTX.with(|c| !c.borrow().marked.is_empty())
}

/// The caret's position in the focused field's text, in UTF-16 units.
fn caret_utf16() -> Option<u64> {
    CTX.with(|c| {
        let c = c.borrow();
        let state = c.ime.as_ref()?;
        let at = state.cursor.min(state.surrounding.len());
        state.surrounding.get(..at).map(utf16_len)
    })
}

extern "C" fn marked_range(_this: Id, _cmd: Sel) -> NsRange {
    let len = CTX.with(|c| utf16_len(&c.borrow().marked));
    if len == 0 {
        return NsRange {
            location: NOT_FOUND,
            length: 0,
        };
    }
    NsRange {
        location: caret_utf16().unwrap_or(0),
        length: len,
    }
}

extern "C" fn selected_range(_this: Id, _cmd: Sel) -> NsRange {
    NsRange {
        location: caret_utf16().unwrap_or(NOT_FOUND),
        length: 0,
    }
}

extern "C" fn valid_attributes(_this: Id, _cmd: Sel) -> Id {
    unsafe { msg_id(class("NSArray"), sel("array")) }
}

extern "C" fn attributed_substring(
    _this: Id,
    _cmd: Sel,
    _range: NsRange,
    _actual: *mut NsRange,
) -> Id {
    std::ptr::null_mut()
}

extern "C" fn character_index(_this: Id, _cmd: Sel, _point: CgPoint) -> u64 {
    NOT_FOUND
}

extern "C" fn first_rect(this: Id, _cmd: Sel, _range: NsRange, _actual: *mut NsRange) -> CgRect {
    let area = CTX.with(|c| c.borrow().ime.as_ref().map(|s| s.cursor_area));
    let (window, r) = match (CTX.with(|c| c.borrow().window), area) {
        (w, Some(r)) if !w.is_null() => (w, r),
        _ => {
            return CgRect {
                origin: CgPoint { x: 0.0, y: 0.0 },
                size: super::CgSize {
                    width: 0.0,
                    height: 0.0,
                },
            };
        }
    };
    // The view is flipped, so its rect is top-left based like ours; AppKit
    // converts it to window and then screen coordinates.
    let in_view = CgRect {
        origin: CgPoint {
            x: r.min_x(),
            y: r.min_y(),
        },
        size: super::CgSize {
            width: r.width(),
            height: r.height(),
        },
    };
    unsafe {
        let to_view: unsafe extern "C" fn(Id, Sel, CgRect, Id) -> CgRect =
            std::mem::transmute(objc_msgSend as *const c_void);
        let in_window = to_view(
            this,
            sel("convertRect:toView:"),
            in_view,
            std::ptr::null_mut(),
        );
        let to_screen: unsafe extern "C" fn(Id, Sel, CgRect) -> CgRect =
            std::mem::transmute(objc_msgSend as *const c_void);
        to_screen(window, sel("convertRectToScreen:"), in_window)
    }
}

extern "C" fn do_command(_this: Id, _cmd: Sel, _selector: Sel) {
    CTX.with(|c| c.borrow_mut().ime_out.command = true);
}

/// Key-downs reach us through the event loop, so the view's own `keyDown:`
/// does nothing (`NSView`'s would beep).
extern "C" fn key_down_noop(_this: Id, _cmd: Sel, _event: Id) {}

extern "C" fn accepts_first_responder(_this: Id, _cmd: Sel) -> bool {
    true
}

/// Make the view class an `NSTextInputClient`.
///
/// # Safety
/// `cls` must be a class pair still being built (before
/// `objc_registerClassPair`).
pub(super) unsafe fn add_methods(cls: Class) {
    let range = "{_NSRange=QQ}";
    let rect = "{CGRect={CGPoint=dd}{CGSize=dd}}";
    let methods: [(&str, *const c_void, String); 13] = [
        (
            "insertText:replacementRange:",
            insert_text as *const c_void,
            format!("v@:@{range}"),
        ),
        (
            "setMarkedText:selectedRange:replacementRange:",
            set_marked_text as *const c_void,
            format!("v@:@{range}{range}"),
        ),
        ("unmarkText", unmark_text as *const c_void, "v@:".into()),
        (
            "hasMarkedText",
            has_marked_text as *const c_void,
            "c@:".into(),
        ),
        (
            "markedRange",
            marked_range as *const c_void,
            format!("{range}@:"),
        ),
        (
            "selectedRange",
            selected_range as *const c_void,
            format!("{range}@:"),
        ),
        (
            "validAttributesForMarkedText",
            valid_attributes as *const c_void,
            "@@:".into(),
        ),
        (
            "attributedSubstringForProposedRange:actualRange:",
            attributed_substring as *const c_void,
            format!("@@:{range}^{range}"),
        ),
        (
            "characterIndexForPoint:",
            character_index as *const c_void,
            "Q@:{CGPoint=dd}".into(),
        ),
        (
            "firstRectForCharacterRange:actualRange:",
            first_rect as *const c_void,
            format!("{rect}@:{range}^{range}"),
        ),
        (
            "doCommandBySelector:",
            do_command as *const c_void,
            "v@::".into(),
        ),
        ("keyDown:", key_down_noop as *const c_void, "v@:@".into()),
        (
            "acceptsFirstResponder",
            accepts_first_responder as *const c_void,
            "c@:".into(),
        ),
    ];
    for (name, imp, types) in methods {
        let types = std::ffi::CString::new(types).unwrap();
        unsafe { class_addMethod(cls, sel(name), imp, types.as_ptr()) };
    }
    let protocol = unsafe { objc_getProtocol(c"NSTextInputClient".as_ptr()) };
    if !protocol.is_null() {
        unsafe { class_addProtocol(cls, protocol) };
    }
}

/// Run a key-down through the input context when a text field has focus,
/// returning what it made of the key (see [`Interpreted::route`] for where
/// the key then goes), or `None` to take the plain key path (no text field,
/// or a Command/Control shortcut).
///
/// # Safety
/// `view` must be the live `StippleView` and `ev` a key-down `NSEvent`.
pub(super) unsafe fn key_down(view: Id, ev: Id) -> Option<Interpreted> {
    let (active, composing) = CTX.with(|c| {
        let c = c.borrow();
        (c.ime.is_some(), !c.marked.is_empty())
    });
    if !active {
        return None;
    }
    let flags = unsafe { super::msg_u64(ev, sel("modifierFlags")) };
    let modifiers = input::mac_modifiers(flags);
    if (modifiers.meta || modifiers.ctrl) && !composing {
        return None;
    }
    Some(interpreting(composing, || unsafe {
        let events = msg_id_id(class("NSArray"), sel("arrayWithObject:"), ev);
        msg_void_id(view, sel("interpretKeyEvents:"), events);
    }))
}

/// Record what the callbacks `run` makes (the input context's, for one
/// key-down) do, `composing` saying whether a composition was under way.
fn interpreting(composing: bool, run: impl FnOnce()) -> Interpreted {
    CTX.with(|c| {
        c.borrow_mut().ime_out = Interpreted {
            composed: composing,
            ..Interpreted::default()
        }
    });
    run();
    CTX.with(|c| std::mem::take(&mut c.borrow_mut().ime_out))
}

/// Record the focused field (or none). Losing it mid-composition drops the
/// marked text; a moved caret makes the input context ask again where to put
/// its candidate window.
pub(super) fn set_state(state: Option<&ImeState>) {
    let (view, composing) = CTX.with(|c| {
        let mut c = c.borrow_mut();
        c.ime = state.cloned();
        (c.view, !c.marked.is_empty())
    });
    if view.is_null() {
        return;
    }
    unsafe {
        let context = msg_id(view, sel("inputContext"));
        if context.is_null() {
            return;
        }
        if state.is_none() && composing {
            CTX.with(|c| c.borrow_mut().marked.clear());
            msg_void(context, sel("discardMarkedText"));
        } else if state.is_some() {
            msg_void(context, sel("invalidateCharacterCoordinates"));
        }
    }
}

/// For CI: drive the `NSTextInputClient` methods through real Objective-C
/// dispatch, as an input method would, and report what came out.
///
/// # Safety
/// `view` must be the live `StippleView`.
pub(super) unsafe fn self_check(view: Id) -> String {
    unsafe {
        let protocol = objc_getProtocol(c"NSTextInputClient".as_ptr());
        let conforms = {
            let f: unsafe extern "C" fn(Id, Sel, *mut c_void) -> i8 =
                std::mem::transmute(objc_msgSend as *const c_void);
            !protocol.is_null() && f(view, sel("conformsToProtocol:"), protocol) != 0
        };
        let context = !msg_id(view, sel("inputContext")).is_null();
        CTX.with(|c| c.borrow_mut().ime_out = Interpreted::default());
        let set: unsafe extern "C" fn(Id, Sel, Id, NsRange, NsRange) =
            std::mem::transmute(objc_msgSend as *const c_void);
        let none = NsRange {
            location: NOT_FOUND,
            length: 0,
        };
        set(
            view,
            sel("setMarkedText:selectedRange:replacementRange:"),
            super::nsstring("にほん"),
            NsRange {
                location: 3,
                length: 0,
            },
            none,
        );
        let has: unsafe extern "C" fn(Id, Sel) -> i8 =
            std::mem::transmute(objc_msgSend as *const c_void);
        let marked = has(view, sel("hasMarkedText")) != 0;
        let insert: unsafe extern "C" fn(Id, Sel, Id, NsRange) =
            std::mem::transmute(objc_msgSend as *const c_void);
        insert(
            view,
            sel("insertText:replacementRange:"),
            super::nsstring("日本"),
            none,
        );
        let events = CTX.with(|c| std::mem::take(&mut c.borrow_mut().ime_out).events);
        format!("conforms={conforms} context={context} marked={marked} events={events:?}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: NsRange = NsRange {
        location: NOT_FOUND,
        length: 0,
    };

    fn insert(text: &str) {
        insert_text(
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            super::super::nsstring(text),
            NONE,
        );
    }

    fn mark(text: &str) {
        set_marked_text(
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            super::super::nsstring(text),
            NsRange {
                location: utf16_len(text),
                length: 0,
            },
            NONE,
        );
    }

    fn command(name: &str) {
        do_command(std::ptr::null_mut(), std::ptr::null_mut(), sel(name));
    }

    fn commits(done: &Interpreted) -> Vec<String> {
        done.events
            .iter()
            .filter_map(|e| match e {
                Event::Ime(Ime::Commit(t)) => Some(t.clone()),
                _ => None,
            })
            .collect()
    }

    /// Shift+A on a plain layout: `insertText:` with no composition. It's a
    /// raw key first (a terminal's handler sees `Pressed Char('A')` with its
    /// text), the commit only if the handler passes it on.
    #[test]
    fn a_key_that_types_its_text_is_a_raw_key_first() {
        crate::platform::native::objc::with_pool(|| {
            CTX.with(|c| c.borrow_mut().marked.clear());
            let done = interpreting(false, || insert("A"));
            assert_eq!(done.route(), Route::Typed);
            assert_eq!(commits(&done), ["A"]);
        });
    }

    /// Tab, Return, the arrows: `doCommandBySelector:`, or a Tab the input
    /// context inserts as "text". Either way a key, raw first.
    #[test]
    fn tab_is_a_key_whether_a_command_or_inserted() {
        crate::platform::native::objc::with_pool(|| {
            CTX.with(|c| c.borrow_mut().marked.clear());
            let done = interpreting(false, || command("insertTab:"));
            assert_eq!(done.route(), Route::Command);
            assert!(done.events.is_empty());
            let done = interpreting(false, || insert("\t"));
            assert_eq!(done.route(), Route::Command);
            assert!(done.events.is_empty(), "no control character is typed");
        });
    }

    /// A dead key (Option+E) marks `´`, and the next key commits `é`: both
    /// are the input method's, never raw keys.
    #[test]
    fn a_dead_key_and_the_key_it_composes_with_are_the_input_methods() {
        crate::platform::native::objc::with_pool(|| {
            CTX.with(|c| c.borrow_mut().marked.clear());
            let dead = interpreting(false, || mark("´"));
            assert_eq!(dead.route(), Route::Ime);
            assert!(matches!(
                dead.events.as_slice(),
                [Event::Ime(Ime::Preedit { text, .. })] if text == "´"
            ));
            let composing = CTX.with(|c| !c.borrow().marked.is_empty());
            let done = interpreting(composing, || insert("é"));
            assert_eq!(done.route(), Route::Ime);
            assert_eq!(commits(&done), ["é"]);
            assert!(CTX.with(|c| c.borrow().marked.is_empty()));
        });
    }

    /// An IME's romaji: each letter changes the preedit; Return commits it
    /// (with marked text, so not a raw key either).
    #[test]
    fn ime_composition_keys_are_never_raw() {
        crate::platform::native::objc::with_pool(|| {
            CTX.with(|c| c.borrow_mut().marked.clear());
            assert_eq!(interpreting(false, || mark("n")).route(), Route::Ime);
            assert_eq!(interpreting(true, || mark("に")).route(), Route::Ime);
            let done = interpreting(true, || insert("日本"));
            assert_eq!(done.route(), Route::Ime);
            assert_eq!(commits(&done), ["日本"]);
        });
    }

    /// A key the input method kept without a word (a mode key), and a
    /// command it passed on mid-composition.
    #[test]
    fn kept_keys_stay_kept_and_commands_stay_keys() {
        crate::platform::native::objc::with_pool(|| {
            CTX.with(|c| c.borrow_mut().marked.clear());
            assert_eq!(interpreting(false, || {}).route(), Route::Ime);
            assert_eq!(
                interpreting(true, || command("moveLeft:")).route(),
                Route::Command
            );
        });
    }
}
