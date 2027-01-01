//! Input methods on iOS: `UITextInput` on the view.
//!
//! The view is the text input the keyboard talks to while a text field has
//! focus (it is first responder then). Its document is the focused field's
//! text around the caret, from [`Window::set_ime`](crate::platform::Window::set_ime),
//! with the composition (marked text) spliced in at the caret. Positions are
//! UTF-16 offsets into that document, carried by `UITextPosition` and
//! `UITextRange` subclasses built at run time (`StippleTextPosition`,
//! `StippleTextRange`), each offset an instance variable.
//!
//! What the keyboard does arrives as [`Event::Ime`] and keys:
//!
//! - `setMarkedText:selectedRange:` is the composition: [`Ime::Preedit`] (an
//!   empty text ends it);
//! - `insertText:` commits it ([`Ime::Commit`]), or, with nothing marked,
//!   types (`Event::Text`, a newline as Enter), as `UIKeyInput` did;
//! - `unmarkText` commits the marked text as it stands;
//! - `replaceRange:withText:` (autocorrect, QuickType, dictation) deletes the
//!   range around the caret ([`Ime::DeleteSurrounding`]) and commits the new
//!   text;
//! - `setSelectedTextRange:` moves the caret or selects a range;
//! - `deleteBackward` is Backspace.
//!
//! Candidate windows, caret and selection rectangles, and point queries
//! use the focused field's text layout in the view's logical pixels.
//! When the field's text or caret changes other
//! than by the keyboard's own edits, the keyboard's `inputDelegate` is told
//! (`textWillChange:` / `textDidChange:`, `selectionWillChange:` /
//! `selectionDidChange:`), so autocorrect reads the new text.

use std::cell::RefCell;
use std::ffi::{CString, c_void};
use std::sync::atomic::{AtomicIsize, Ordering};

use super::doc::{Doc, backspaced, document, replace_events, spliced, utf16_len};
use super::{
    CgPoint, CgRect, CgSize, Class, Id, Sel, call_handler, class, class_addMethod,
    class_addProtocol, current_window, key_tap, msg_bool, msg_id, msg_send, nsstring,
    objc_allocateClassPair, objc_getClass, objc_getProtocol, objc_msgSend, objc_registerClassPair,
    sel, string_of,
};
use crate::platform::event::{Event, Ime, KeyCode, Modifiers};
use crate::platform::input;
use crate::platform::input_hints::ios::{Traits, traits};
use crate::platform::native::objc::Bool;
use crate::platform::{Autofill, ImeState, InputHints};

#[link(name = "objc", kind = "dylib")]
unsafe extern "C" {
    fn class_addIvar(cls: Class, name: *const i8, size: usize, align: u8, types: *const i8) -> i8;
    fn class_getInstanceVariable(cls: Class, name: *const i8) -> *mut c_void;
    fn ivar_getOffset(ivar: *mut c_void) -> isize;
}

/// `NSRange`, two `NSUInteger`s.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(super) struct NsRange {
    pub(super) location: usize,
    pub(super) length: usize,
}

/// `NSNotFound`.
const NOT_FOUND: isize = isize::MAX;

// `UITextLayoutDirection` and `UITextStorageDirection` share one parameter.
const DIRECTION_BACKWARD: isize = 1;
const DIRECTION_LEFT: isize = 3;
const DIRECTION_UP: isize = 4;
const DIRECTION_DOWN: isize = 5;

/// What the keyboard sees: the field's state from `set_ime` (updated in
/// place by the keyboard's own edits until the app reports back) and the
/// composition.
#[derive(Default)]
struct TextState {
    ime: Option<ImeState>,
    /// The marked text (composition), empty when not composing.
    marked: String,
    /// The selection within `marked`, in UTF-16 units.
    marked_sel: (usize, usize),
    /// The keyboard's `UITextInputDelegate` (not retained, as UIKit's
    /// `weak` property).
    delegate: Id,
    /// The view's `UITextInputStringTokenizer`, made on first use.
    tokenizer: Id,
    /// The focused field's keyboard hints, from `Window::set_input_hints`.
    hints: InputHints,
}

thread_local! {
    static STATE: RefCell<TextState> = RefCell::new(TextState::default());
}

fn current_doc() -> Doc {
    STATE.with(|s| {
        let s = s.borrow();
        document(s.ime.as_ref(), &s.marked, s.marked_sel)
    })
}

/// Replace the selection with `text` in the state the keyboard sees.
fn splice_selection(text: &str) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if let Some(ime) = &s.ime {
            let (lo, hi) = (ime.cursor.min(ime.anchor), ime.cursor.max(ime.anchor));
            s.ime = Some(spliced(ime, lo, hi, text));
        }
    });
}

fn send(event: Event) {
    call_handler(event, &current_window());
}

// ---- Positions and ranges ----------------------------------------------------

/// Instance-variable offsets of the position and range classes.
static POSITION_OFFSET: AtomicIsize = AtomicIsize::new(0);
static RANGE_START: AtomicIsize = AtomicIsize::new(0);
static RANGE_END: AtomicIsize = AtomicIsize::new(0);

unsafe fn ivar_at(obj: Id, offset: isize) -> *mut i64 {
    unsafe { obj.cast::<u8>().offset(offset).cast::<i64>() }
}

/// A subclass of `superclass` holding `ivars` (`i64`s), registered once.
unsafe fn ivar_class(name: &std::ffi::CStr, superclass: &str, ivars: &[&std::ffi::CStr]) -> Class {
    unsafe {
        let existing = objc_getClass(name.as_ptr());
        if !existing.is_null() {
            return existing;
        }
        let cls = objc_allocateClassPair(class(superclass), name.as_ptr(), 0);
        for ivar in ivars {
            class_addIvar(cls, ivar.as_ptr(), 8, 3, c"q".as_ptr());
        }
        cls
    }
}

fn position_class() -> Class {
    let name = c"StippleTextPosition";
    unsafe {
        let existing = objc_getClass(name.as_ptr());
        if !existing.is_null() {
            return existing;
        }
        let cls = ivar_class(name, "UITextPosition", &[c"offset"]);
        objc_registerClassPair(cls);
        let ivar = class_getInstanceVariable(cls, c"offset".as_ptr());
        POSITION_OFFSET.store(ivar_getOffset(ivar), Ordering::Relaxed);
        cls
    }
}

fn range_class() -> Class {
    let name = c"StippleTextRange";
    unsafe {
        let existing = objc_getClass(name.as_ptr());
        if !existing.is_null() {
            return existing;
        }
        let cls = ivar_class(name, "UITextRange", &[c"start", c"end"]);
        let methods: [(&str, *const c_void, &std::ffi::CStr); 3] = [
            ("start", range_start as *const c_void, c"@@:"),
            ("end", range_end as *const c_void, c"@@:"),
            ("isEmpty", range_is_empty as *const c_void, c"B@:"),
        ];
        for (name, imp, types) in methods {
            class_addMethod(cls, sel(name), imp, types.as_ptr());
        }
        objc_registerClassPair(cls);
        for (ivar, slot) in [(c"start", &RANGE_START), (c"end", &RANGE_END)] {
            let ivar = class_getInstanceVariable(cls, ivar.as_ptr());
            slot.store(ivar_getOffset(ivar), Ordering::Relaxed);
        }
        cls
    }
}

/// A new (autoreleased) `StippleTextPosition` at `offset`.
fn position(offset: usize) -> Id {
    unsafe {
        let p = msg_id(msg_id(position_class(), sel("alloc")), sel("init"));
        *ivar_at(p, POSITION_OFFSET.load(Ordering::Relaxed)) = offset as i64;
        msg_id(p, sel("autorelease"))
    }
}

/// A new (autoreleased) `StippleTextRange` from `a` to `b` (in either order).
fn range(a: usize, b: usize) -> Id {
    let (start, end) = (a.min(b), a.max(b));
    unsafe {
        let r = msg_id(msg_id(range_class(), sel("alloc")), sel("init"));
        *ivar_at(r, RANGE_START.load(Ordering::Relaxed)) = start as i64;
        *ivar_at(r, RANGE_END.load(Ordering::Relaxed)) = end as i64;
        msg_id(r, sel("autorelease"))
    }
}

unsafe fn is_kind(obj: Id, cls: Class) -> bool {
    if obj.is_null() {
        return false;
    }
    let f: unsafe extern "C" fn(Id, Sel, Class) -> i8 =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    unsafe { f(obj, sel("isKindOfClass:"), cls) != 0 }
}

/// The offset a position carries (0 for one that isn't ours).
fn offset_of(p: Id) -> usize {
    unsafe {
        if !is_kind(p, position_class()) {
            return 0;
        }
        (*ivar_at(p, POSITION_OFFSET.load(Ordering::Relaxed))).max(0) as usize
    }
}

/// The offsets a range carries (`None` for one that isn't ours).
fn range_of(r: Id) -> Option<(usize, usize)> {
    unsafe {
        if !is_kind(r, range_class()) {
            return None;
        }
        let start = (*ivar_at(r, RANGE_START.load(Ordering::Relaxed))).max(0) as usize;
        let end = (*ivar_at(r, RANGE_END.load(Ordering::Relaxed))).max(0) as usize;
        Some((start, end.max(start)))
    }
}

extern "C" fn range_start(this: Id, _cmd: Sel) -> Id {
    position(range_of(this).map_or(0, |r| r.0))
}

extern "C" fn range_end(this: Id, _cmd: Sel) -> Id {
    position(range_of(this).map_or(0, |r| r.1))
}

extern "C" fn range_is_empty(this: Id, _cmd: Sel) -> Bool {
    Bool::from(range_of(this).is_none_or(|(a, b)| a == b))
}

// ---- UIKeyInput --------------------------------------------------------------

/// `hasText`: always, so Backspace on an empty-looking field still reaches the
/// app (UIKit only sends `deleteBackward` when there's text).
extern "C" fn has_text(_this: Id, _cmd: Sel) -> Bool {
    Bool::YES
}

/// Commit the marked text: it becomes part of the field's text.
fn commit(text: String) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.marked.clear();
        s.marked_sel = (0, 0);
    });
    splice_selection(&text);
    send(Event::Ime(Ime::Commit(text)));
}

/// `insertText:`, from the on-screen keyboard (and a hardware one): commits a
/// composition, or types. Return arrives as a newline and becomes Enter.
extern "C" fn insert_text(_this: Id, _cmd: Sel, text: Id) {
    let text = unsafe { string_of(text) };
    let composing = STATE.with(|s| !s.borrow().marked.is_empty());
    let mut lines = text.split('\n');
    let first = lines.next().unwrap_or_default().to_string();
    if composing {
        // The commit replaces the composition, even with nothing.
        commit(first);
    } else if !first.is_empty() {
        splice_selection(&first);
        send(Event::Text(first));
    }
    let win = current_window();
    for line in lines {
        key_tap(KeyCode::Enter, Modifiers::default(), &win);
        if !line.is_empty() {
            splice_selection(line);
            send(Event::Text(line.to_string()));
        }
    }
}

/// `deleteBackward`: the keyboard's delete key.
extern "C" fn delete_backward(_this: Id, _cmd: Sel) {
    let composing = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.marked.is_empty() {
            return None;
        }
        let start = crate::render::grapheme::backspace_start(&s.marked, s.marked.len());
        s.marked.truncate(start);
        let len = utf16_len(&s.marked);
        s.marked_sel = (len, len);
        Some(s.marked.clone())
    });
    if let Some(text) = composing {
        let at = text.len();
        let cursor = (!text.is_empty()).then_some((at, at));
        send(Event::Ime(Ime::Preedit { text, cursor }));
        return;
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if let Some(ime) = &s.ime {
            s.ime = Some(backspaced(ime));
        }
    });
    key_tap(KeyCode::Backspace, Modifiers::default(), &current_window());
}

// ---- UITextInput: the composition ---------------------------------------------

/// The text of an `NSString` or `NSAttributedString` argument.
unsafe fn string_arg(s: Id) -> String {
    if s.is_null() {
        return String::new();
    }
    let responds: unsafe extern "C" fn(Id, Sel, Sel) -> i8 =
        unsafe { std::mem::transmute(objc_msgSend as *const c_void) };
    let s = if unsafe { responds(s, sel("respondsToSelector:"), sel("string")) } != 0 {
        unsafe { msg_id(s, sel("string")) }
    } else {
        s
    };
    unsafe { string_of(s) }
}

extern "C" fn set_marked_text(_this: Id, _cmd: Sel, text: Id, selected: NsRange) {
    let text = unsafe { string_arg(text) };
    let len = utf16_len(&text);
    let sel_start = selected.location.min(len);
    let sel_end = selected.location.saturating_add(selected.length).min(len);
    let was = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.marked_sel = (sel_start, sel_end);
        std::mem::replace(&mut s.marked, text.clone())
    });
    if text.is_empty() {
        if !was.is_empty() {
            send(Event::Ime(Ime::Preedit { text, cursor: None }));
        }
        return;
    }
    // The field drops a selection when a preedit begins. Keep UIKit's
    // document in sync before its next query.
    if was.is_empty() {
        splice_selection("");
    }
    let start = input::utf16_to_byte(&text, sel_start);
    let end = input::utf16_to_byte(&text, sel_end);
    send(Event::Ime(Ime::Preedit {
        text,
        cursor: Some((start, end)),
    }));
}

extern "C" fn unmark_text(_this: Id, _cmd: Sel) {
    let marked = STATE.with(|s| s.borrow().marked.clone());
    if !marked.is_empty() {
        commit(marked);
    }
}

extern "C" fn marked_text_range(_this: Id, _cmd: Sel) -> Id {
    match current_doc().marked {
        Some((a, b)) => range(a, b),
        None => std::ptr::null_mut(),
    }
}

extern "C" fn marked_text_style(_this: Id, _cmd: Sel) -> Id {
    std::ptr::null_mut()
}

extern "C" fn set_marked_text_style(_this: Id, _cmd: Sel, _style: Id) {}

// ---- UITextInput: the document -------------------------------------------------

/// The bytes of `doc.text` between UTF-16 offsets `a` and `b`.
fn byte_range(doc: &Doc, a: usize, b: usize) -> (usize, usize) {
    let (a, b) = (a.min(b), a.max(b));
    (
        input::utf16_to_byte(&doc.text, a),
        input::utf16_to_byte(&doc.text, b),
    )
}

extern "C" fn text_in_range(_this: Id, _cmd: Sel, r: Id) -> Id {
    let doc = current_doc();
    let Some((a, b)) = range_of(r) else {
        return std::ptr::null_mut();
    };
    let (a, b) = byte_range(&doc, a, b);
    nsstring(&doc.text[a..b])
}

/// `replaceRange:withText:`: autocorrect, QuickType and dictation replacing
/// a word. Expressed as deleting around the selection and committing (see
/// [`replace_events`]), which only works for a range that touches the caret
/// or covers the selection; others are ignored.
///
/// The range is UIKit's, in UTF-16, made from the positions this document
/// gave it, and it is replaced as given (not widened to grapheme clusters:
/// the range is the system's choice, and what follows from the keyboard
/// counts on it). An end inside a surrogate pair moves to the
/// pair's end, since the text is UTF-8.
extern "C" fn replace_range(_this: Id, _cmd: Sel, r: Id, text: Id) {
    let text = unsafe { string_arg(text) };
    let Some((a, b)) = range_of(r) else {
        return;
    };
    let doc = current_doc();
    if let Some(marked) = doc.marked {
        // Replacing the composition commits the new text in its place.
        if (a, b) == marked {
            commit(text);
        }
        return;
    }
    let (lo, hi) = doc.sel;
    let (a_byte, b_byte) = byte_range(&doc, a, b);
    let Some(events) = replace_events(byte_range(&doc, lo, hi), (a_byte, b_byte), &text) else {
        return;
    };
    for e in events {
        send(Event::Ime(e));
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if let Some(ime) = &s.ime {
            s.ime = Some(spliced(ime, a_byte, b_byte, &text));
        }
    });
}

extern "C" fn selected_text_range(_this: Id, _cmd: Sel) -> Id {
    let (a, b) = current_doc().sel;
    range(a, b)
}

/// A caret move (such as dragging the space bar) or a selection made by
/// the keyboard. Marked text has its own selection, local to the preedit.
extern "C" fn set_selected_text_range(_this: Id, _cmd: Sel, r: Id) {
    let Some((a, b)) = range_of(r) else {
        return;
    };
    let edits = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let TextState {
            ime: Some(ime),
            marked,
            marked_sel,
            ..
        } = &mut *s
        else {
            return Vec::new();
        };
        super::doc::select(ime, marked, marked_sel, (a, b))
    });
    for edit in edits {
        send(Event::Ime(edit));
    }
}

extern "C" fn beginning_of_document(_this: Id, _cmd: Sel) -> Id {
    position(0)
}

extern "C" fn end_of_document(_this: Id, _cmd: Sel) -> Id {
    position(utf16_len(&current_doc().text))
}

extern "C" fn text_range_from_positions(_this: Id, _cmd: Sel, from: Id, to: Id) -> Id {
    if from.is_null() || to.is_null() {
        return std::ptr::null_mut();
    }
    range(offset_of(from), offset_of(to))
}

/// The position `by` UTF-16 units from `p`, or nil outside the document.
fn moved(p: Id, by: isize) -> Id {
    if p.is_null() {
        return std::ptr::null_mut();
    }
    let len = utf16_len(&current_doc().text) as isize;
    let to = offset_of(p) as isize + by;
    if (0..=len).contains(&to) {
        position(to as usize)
    } else {
        std::ptr::null_mut()
    }
}

extern "C" fn position_from_offset(_this: Id, _cmd: Sel, p: Id, by: isize) -> Id {
    moved(p, by)
}

extern "C" fn position_in_direction(
    _this: Id,
    _cmd: Sel,
    p: Id,
    direction: isize,
    by: isize,
) -> Id {
    match direction {
        // A single line: up is the start, down the end.
        DIRECTION_UP => position(0),
        DIRECTION_DOWN => position(utf16_len(&current_doc().text)),
        DIRECTION_LEFT | DIRECTION_BACKWARD => moved(p, -by),
        _ => moved(p, by),
    }
}

extern "C" fn compare_positions(_this: Id, _cmd: Sel, a: Id, b: Id) -> isize {
    match offset_of(a).cmp(&offset_of(b)) {
        std::cmp::Ordering::Less => -1,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
    }
}

extern "C" fn offset_between(_this: Id, _cmd: Sel, a: Id, b: Id) -> isize {
    offset_of(b) as isize - offset_of(a) as isize
}

extern "C" fn input_delegate(_this: Id, _cmd: Sel) -> Id {
    STATE.with(|s| s.borrow().delegate)
}

extern "C" fn set_input_delegate(_this: Id, _cmd: Sel, delegate: Id) {
    STATE.with(|s| s.borrow_mut().delegate = delegate);
}

extern "C" fn tokenizer(this: Id, _cmd: Sel) -> Id {
    let existing = STATE.with(|s| s.borrow().tokenizer);
    if !existing.is_null() {
        return existing;
    }
    let made = unsafe {
        let alloc = msg_id(class("UITextInputStringTokenizer"), sel("alloc"));
        let init: unsafe extern "C" fn(Id, Sel, Id) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        init(alloc, sel("initWithTextInput:"), this)
    };
    STATE.with(|s| s.borrow_mut().tokenizer = made);
    made
}

extern "C" fn position_within_range(_this: Id, _cmd: Sel, r: Id, direction: isize) -> Id {
    let Some((a, b)) = range_of(r) else {
        return std::ptr::null_mut();
    };
    match direction {
        DIRECTION_LEFT | DIRECTION_UP | DIRECTION_BACKWARD => position(a),
        _ => position(b),
    }
}

extern "C" fn character_range_by_extending(_this: Id, _cmd: Sel, p: Id, direction: isize) -> Id {
    if p.is_null() {
        return std::ptr::null_mut();
    }
    let at = offset_of(p);
    let len = utf16_len(&current_doc().text);
    match direction {
        DIRECTION_LEFT | DIRECTION_UP | DIRECTION_BACKWARD => range(at.saturating_sub(1), at),
        _ => range(at, (at + 1).min(len)),
    }
}

/// `NSWritingDirectionNatural`.
extern "C" fn base_writing_direction(_this: Id, _cmd: Sel, _p: Id, _direction: isize) -> isize {
    -1
}

extern "C" fn set_base_writing_direction(_this: Id, _cmd: Sel, _direction: isize, _r: Id) {}

// ---- UITextInput: geometry ---------------------------------------------------------

/// UIKit may query the current document before the next layout. Use the
/// latest field's font and bounds with the keyboard's own text.
fn geometry() -> Option<(std::sync::Arc<crate::core::ImeGeometry>, Doc)> {
    let layout = STATE.with(|s| s.borrow().ime.as_ref()?.geometry.clone())?;
    Some((layout, current_doc()))
}

fn cg_rect(r: crate::geometry::Rect) -> CgRect {
    CgRect {
        origin: CgPoint {
            x: r.min_x(),
            y: r.min_y(),
        },
        size: CgSize {
            width: r.width(),
            height: r.height(),
        },
    }
}

fn caret_at(index: usize) -> CgRect {
    let rect = geometry()
        .and_then(|(layout, doc)| layout.caret(&doc.text, input::utf16_to_byte(&doc.text, index)))
        .or_else(|| STATE.with(|s| s.borrow().ime.as_ref().map(|i| i.cursor_area)));
    cg_rect(rect.unwrap_or_default())
}

extern "C" fn first_rect_for_range(_this: Id, _cmd: Sel, r: Id) -> CgRect {
    let Some((start, end)) = range_of(r) else {
        return caret_at(current_doc().sel.1);
    };
    if start < end
        && let Some((layout, doc)) = geometry()
    {
        let (lo, hi) = byte_range(&doc, start, end);
        if let Some(first) = layout
            .selection(&doc.text, lo, hi)
            .into_iter()
            .min_by_key(|s| s.range.start)
        {
            return cg_rect(first.rect);
        }
    }
    caret_at(start)
}

extern "C" fn caret_rect_for_position(_this: Id, _cmd: Sel, p: Id) -> CgRect {
    let mut r = caret_at(offset_of(p));
    r.size.width = r.size.width.clamp(1.0, 2.0);
    r
}

fn nearest(point: CgPoint) -> usize {
    if let Some((layout, doc)) = geometry()
        && let Some(i) = layout.nearest(&doc.text, crate::geometry::Point::new(point.x, point.y))
    {
        return utf16_len(&doc.text[..i]);
    }
    current_doc().sel.1
}

extern "C" fn closest_position_to_point(_this: Id, _cmd: Sel, point: CgPoint) -> Id {
    position(nearest(point))
}

extern "C" fn closest_position_within_range(_this: Id, _cmd: Sel, point: CgPoint, r: Id) -> Id {
    let caret = nearest(point);
    position(range_of(r).map_or(caret, |(a, b)| caret.clamp(a, b)))
}

extern "C" fn character_range_at_point(_this: Id, _cmd: Sel, point: CgPoint) -> Id {
    if let Some((layout, doc)) = geometry()
        && let Some(hit) =
            layout.character(&doc.text, crate::geometry::Point::new(point.x, point.y))
    {
        let start = utf16_len(&doc.text[..hit.start]);
        return range(start, start + utf16_len(&doc.text[hit]));
    }
    let caret = nearest(point);
    range(caret, caret)
}

// UITextSelectionRect is abstract. Keep the geometry and three flags
// inline in each autoreleased instance, with no Rust owner to outlive.
#[repr(C)]
#[derive(Clone, Copy)]
struct SelectionData {
    rect: CgRect,
    rtl: u8,
    start: u8,
    end: u8,
}

static SELECTION_OFFSET: AtomicIsize = AtomicIsize::new(0);

fn selection_data(this: Id) -> SelectionData {
    // SAFETY: used only by the methods of StippleSelectionRect, whose
    // value is initialized in selection_rects_for_range before delivery.
    unsafe {
        *this
            .cast::<u8>()
            .offset(SELECTION_OFFSET.load(Ordering::Relaxed))
            .cast::<SelectionData>()
    }
}

extern "C" fn selection_rect(this: Id, _cmd: Sel) -> CgRect {
    selection_data(this).rect
}

extern "C" fn selection_direction(this: Id, _cmd: Sel) -> isize {
    isize::from(selection_data(this).rtl)
}

extern "C" fn selection_starts(this: Id, _cmd: Sel) -> Bool {
    Bool::from(selection_data(this).start != 0)
}

extern "C" fn selection_ends(this: Id, _cmd: Sel) -> Bool {
    Bool::from(selection_data(this).end != 0)
}

extern "C" fn selection_vertical(_this: Id, _cmd: Sel) -> Bool {
    Bool::from(false)
}

fn selection_class() -> Option<Class> {
    let name = c"StippleSelectionRect";
    // SAFETY: UIKit calls the input view on the main thread. Each method
    // matches its UIKit signature, and the ivar contains only plain data.
    unsafe {
        let existing = objc_getClass(name.as_ptr());
        if !existing.is_null() {
            return (SELECTION_OFFSET.load(Ordering::Relaxed) > 0).then_some(existing);
        }
        let cls = objc_allocateClassPair(class("UITextSelectionRect"), name.as_ptr(), 0);
        let ivar = c"_stippleSelection";
        if cls.is_null()
            || class_addIvar(
                cls,
                ivar.as_ptr(),
                size_of::<SelectionData>(),
                align_of::<SelectionData>().trailing_zeros() as u8,
                c"{StippleSelection={CGRect={CGPoint=dd}{CGSize=dd}}CCC}".as_ptr(),
            ) == 0
        {
            return None;
        }
        let methods = [
            (
                "rect",
                selection_rect as *const c_void,
                c"{CGRect={CGPoint=dd}{CGSize=dd}}@:",
            ),
            (
                "writingDirection",
                selection_direction as *const c_void,
                c"q@:",
            ),
            ("containsStart", selection_starts as *const c_void, c"B@:"),
            ("containsEnd", selection_ends as *const c_void, c"B@:"),
            ("isVertical", selection_vertical as *const c_void, c"B@:"),
        ];
        for (name, imp, types) in methods {
            class_addMethod(cls, sel(name), imp, types.as_ptr());
        }
        objc_registerClassPair(cls);
        let field = class_getInstanceVariable(cls, ivar.as_ptr());
        if field.is_null() {
            return None;
        }
        SELECTION_OFFSET.store(ivar_getOffset(field), Ordering::Relaxed);
        Some(cls)
    }
}

extern "C" fn selection_rects_for_range(_this: Id, _cmd: Sel, r: Id) -> Id {
    let array = unsafe { msg_id(class("NSMutableArray"), sel("array")) };
    let Some((start, end)) = range_of(r) else {
        return array;
    };
    if start >= end {
        return array;
    }
    let Some((layout, doc)) = geometry() else {
        return array;
    };
    let Some(cls) = selection_class() else {
        return array;
    };
    let (lo, hi) = byte_range(&doc, start, end);
    let spans = layout.selection(&doc.text, lo, hi);
    // A range can start or end on whitespace consumed by a line wrap.
    let first = spans.iter().map(|s| s.range.start).min();
    let last = spans.iter().map(|s| s.range.end).max();
    for span in spans {
        let value = SelectionData {
            rect: cg_rect(span.rect),
            rtl: span.rtl.into(),
            start: (first == Some(span.range.start)).into(),
            end: (last == Some(span.range.end)).into(),
        };
        // SAFETY: this subclass owns an aligned SelectionData ivar.
        // addObject: retains each object before our reference is released.
        unsafe {
            let obj = msg_id(msg_id(cls, sel("alloc")), sel("init"));
            if obj.is_null() {
                continue;
            }
            obj.cast::<u8>()
                .offset(SELECTION_OFFSET.load(Ordering::Relaxed))
                .cast::<SelectionData>()
                .write(value);
            super::msg_void_id(array, sel("addObject:"), obj);
            super::msg_void(obj, sel("release"));
        }
    }
    array
}

// ---- Wiring ------------------------------------------------------------------------

// ---- UITextInputTraits ----------------------------------------------------------

fn current_traits() -> Traits {
    STATE.with(|s| traits(&s.borrow().hints))
}

extern "C" fn keyboard_type(_this: Id, _cmd: Sel) -> isize {
    current_traits().keyboard
}

extern "C" fn autocapitalization_type(_this: Id, _cmd: Sel) -> isize {
    current_traits().autocapitalization
}

/// `autocorrectionType`, and `spellCheckingType`, which shares its values.
extern "C" fn autocorrection_type(_this: Id, _cmd: Sel) -> isize {
    current_traits().autocorrection
}

extern "C" fn return_key_type(_this: Id, _cmd: Sel) -> isize {
    current_traits().return_key
}

extern "C" fn is_secure_text_entry(_this: Id, _cmd: Sel) -> Bool {
    Bool::from(current_traits().secure)
}

/// `textContentType`: UIKit's constant for what the field holds, or nil.
extern "C" fn text_content_type(_this: Id, _cmd: Sel) -> Id {
    content_type(current_traits().content)
}

/// UIKit's `UITextContentType` constant for `content`, or nil (a live
/// `UITextField`'s too).
pub(crate) fn content_type(content: Option<Autofill>) -> Id {
    #[link(name = "UIKit", kind = "framework")]
    unsafe extern "C" {
        static UITextContentTypeUsername: Id;
        static UITextContentTypePassword: Id;
        static UITextContentTypeNewPassword: Id;
        static UITextContentTypeOneTimeCode: Id;
        static UITextContentTypeEmailAddress: Id;
        static UITextContentTypeTelephoneNumber: Id;
        static UITextContentTypeName: Id;
        static UITextContentTypePostalCode: Id;
        static UITextContentTypeFullStreetAddress: Id;
        static UITextContentTypeURL: Id;
    }
    let Some(content) = content else {
        return std::ptr::null_mut();
    };
    unsafe {
        match content {
            Autofill::Username => UITextContentTypeUsername,
            Autofill::Password => UITextContentTypePassword,
            Autofill::NewPassword => UITextContentTypeNewPassword,
            Autofill::OneTimeCode => UITextContentTypeOneTimeCode,
            Autofill::Email => UITextContentTypeEmailAddress,
            Autofill::Phone => UITextContentTypeTelephoneNumber,
            Autofill::Name => UITextContentTypeName,
            Autofill::PostalCode => UITextContentTypePostalCode,
            Autofill::StreetAddress => UITextContentTypeFullStreetAddress,
            Autofill::Url => UITextContentTypeURL,
        }
    }
}

/// The focused field's keyboard hints changed: the keyboard reloads them
/// (`reloadInputViews`) if the view holds it.
pub(super) fn set_hints(hints: InputHints) {
    let changed = STATE.with(|s| std::mem::replace(&mut s.borrow_mut().hints, hints) != hints);
    let view = super::CTX.with(|c| c.borrow().view);
    if changed && !view.is_null() && unsafe { msg_bool(view, sel("isFirstResponder")) } {
        unsafe { super::msg_void(view, sel("reloadInputViews")) };
    }
}

/// Make the view class a `UITextInput` (which includes `UIKeyInput`).
///
/// # Safety
/// `cls` must be a class pair still being built (before
/// `objc_registerClassPair`).
pub(super) unsafe fn add_methods(cls: Class) {
    let rect = "{CGRect={CGPoint=dd}{CGSize=dd}}";
    let point = "{CGPoint=dd}";
    let methods: Vec<(&str, *const c_void, String)> = vec![
        ("hasText", has_text as *const c_void, "B@:".into()),
        ("insertText:", insert_text as *const c_void, "v@:@".into()),
        (
            "deleteBackward",
            delete_backward as *const c_void,
            "v@:".into(),
        ),
        (
            "setMarkedText:selectedRange:",
            set_marked_text as *const c_void,
            "v@:@{_NSRange=QQ}".into(),
        ),
        ("unmarkText", unmark_text as *const c_void, "v@:".into()),
        (
            "markedTextRange",
            marked_text_range as *const c_void,
            "@@:".into(),
        ),
        (
            "markedTextStyle",
            marked_text_style as *const c_void,
            "@@:".into(),
        ),
        (
            "setMarkedTextStyle:",
            set_marked_text_style as *const c_void,
            "v@:@".into(),
        ),
        (
            "textInRange:",
            text_in_range as *const c_void,
            "@@:@".into(),
        ),
        (
            "replaceRange:withText:",
            replace_range as *const c_void,
            "v@:@@".into(),
        ),
        (
            "selectedTextRange",
            selected_text_range as *const c_void,
            "@@:".into(),
        ),
        (
            "setSelectedTextRange:",
            set_selected_text_range as *const c_void,
            "v@:@".into(),
        ),
        (
            "beginningOfDocument",
            beginning_of_document as *const c_void,
            "@@:".into(),
        ),
        (
            "endOfDocument",
            end_of_document as *const c_void,
            "@@:".into(),
        ),
        (
            "textRangeFromPosition:toPosition:",
            text_range_from_positions as *const c_void,
            "@@:@@".into(),
        ),
        (
            "positionFromPosition:offset:",
            position_from_offset as *const c_void,
            "@@:@q".into(),
        ),
        (
            "positionFromPosition:inDirection:offset:",
            position_in_direction as *const c_void,
            "@@:@qq".into(),
        ),
        (
            "comparePosition:toPosition:",
            compare_positions as *const c_void,
            "q@:@@".into(),
        ),
        (
            "offsetFromPosition:toPosition:",
            offset_between as *const c_void,
            "q@:@@".into(),
        ),
        (
            "inputDelegate",
            input_delegate as *const c_void,
            "@@:".into(),
        ),
        (
            "setInputDelegate:",
            set_input_delegate as *const c_void,
            "v@:@".into(),
        ),
        ("tokenizer", tokenizer as *const c_void, "@@:".into()),
        (
            "positionWithinRange:farthestInDirection:",
            position_within_range as *const c_void,
            "@@:@q".into(),
        ),
        (
            "characterRangeByExtendingPosition:inDirection:",
            character_range_by_extending as *const c_void,
            "@@:@q".into(),
        ),
        (
            "baseWritingDirectionForPosition:inDirection:",
            base_writing_direction as *const c_void,
            "q@:@q".into(),
        ),
        (
            "setBaseWritingDirection:forRange:",
            set_base_writing_direction as *const c_void,
            "v@:q@".into(),
        ),
        (
            "firstRectForRange:",
            first_rect_for_range as *const c_void,
            format!("{rect}@:@"),
        ),
        (
            "caretRectForPosition:",
            caret_rect_for_position as *const c_void,
            format!("{rect}@:@"),
        ),
        (
            "selectionRectsForRange:",
            selection_rects_for_range as *const c_void,
            "@@:@".into(),
        ),
        (
            "closestPositionToPoint:",
            closest_position_to_point as *const c_void,
            format!("@@:{point}"),
        ),
        (
            "closestPositionToPoint:withinRange:",
            closest_position_within_range as *const c_void,
            format!("@@:{point}@"),
        ),
        (
            "characterRangeAtPoint:",
            character_range_at_point as *const c_void,
            format!("@@:{point}"),
        ),
        // UITextInputTraits, from the focused field's hints.
        ("keyboardType", keyboard_type as *const c_void, "q@:".into()),
        (
            "autocapitalizationType",
            autocapitalization_type as *const c_void,
            "q@:".into(),
        ),
        (
            "autocorrectionType",
            autocorrection_type as *const c_void,
            "q@:".into(),
        ),
        (
            "spellCheckingType",
            autocorrection_type as *const c_void,
            "q@:".into(),
        ),
        (
            "returnKeyType",
            return_key_type as *const c_void,
            "q@:".into(),
        ),
        (
            "isSecureTextEntry",
            is_secure_text_entry as *const c_void,
            "B@:".into(),
        ),
        (
            "secureTextEntry",
            is_secure_text_entry as *const c_void,
            "B@:".into(),
        ),
        (
            "textContentType",
            text_content_type as *const c_void,
            "@@:".into(),
        ),
    ];
    for (name, imp, types) in methods {
        let types = CString::new(types).unwrap();
        unsafe { class_addMethod(cls, sel(name), imp, types.as_ptr()) };
    }
    // The position and range classes, before the keyboard asks for one.
    position_class();
    range_class();
    for protocol in [c"UIKeyInput", c"UITextInput"] {
        let p = unsafe { objc_getProtocol(protocol.as_ptr()) };
        if !p.is_null() {
            unsafe { class_addProtocol(cls, p) };
        }
    }
}

/// Tell the keyboard's input delegate about a change it didn't make.
fn notify_delegate(text: bool) {
    let (delegate, view) = (
        STATE.with(|s| s.borrow().delegate),
        super::CTX.with(|c| c.borrow().view),
    );
    if delegate.is_null() || view.is_null() {
        return;
    }
    let (will, did) = if text {
        ("textWillChange:", "textDidChange:")
    } else {
        ("selectionWillChange:", "selectionDidChange:")
    };
    unsafe {
        super::msg_void_id(delegate, sel(will), view);
        super::msg_void_id(delegate, sel(did), view);
    }
}

/// Record the focused field (or none), from `Window::set_ime`. Losing it
/// mid-composition drops the marked text (the app drops its preedit); a
/// change the keyboard didn't make itself is passed on to its delegate.
pub(super) fn set_state(state: Option<&ImeState>) {
    let (text_changed, selection_changed, dropped) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let old = s.ime.take();
        s.ime = state.cloned();
        let dropped = state.is_none() && !s.marked.is_empty();
        if dropped {
            s.marked.clear();
            s.marked_sel = (0, 0);
        }
        let composing = !s.marked.is_empty();
        let text = old.as_ref().map(|o| &o.surrounding) != state.map(|n| &n.surrounding);
        let selection =
            old.as_ref().map(|o| (o.cursor, o.anchor)) != state.map(|n| (n.cursor, n.anchor));
        (text && !composing, selection && !composing, dropped)
    });
    if text_changed || dropped {
        notify_delegate(true);
    } else if selection_changed {
        notify_delegate(false);
    }
}

/// For self-tests: the text input as the keyboard sees it, read through objc
/// dispatch on `view`.
///
/// # Safety
/// `view` must be the live `StippleUIView`.
pub(super) unsafe fn status(view: Id) -> String {
    unsafe {
        let protocol = objc_getProtocol(c"UITextInput".as_ptr());
        let conforms = {
            let f: unsafe extern "C" fn(Id, Sel, *mut c_void) -> i8 =
                std::mem::transmute(objc_msgSend as *const c_void);
            !protocol.is_null() && f(view, sel("conformsToProtocol:"), protocol) != 0
        };
        let two: unsafe extern "C" fn(Id, Sel, Id, Id) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        let offset: unsafe extern "C" fn(Id, Sel, Id, Id) -> isize =
            std::mem::transmute(objc_msgSend as *const c_void);
        let one: unsafe extern "C" fn(Id, Sel, Id) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        let rect_of: unsafe extern "C" fn(Id, Sel, Id) -> CgRect = msg_send();
        let begin = msg_id(view, sel("beginningOfDocument"));
        let end = msg_id(view, sel("endOfDocument"));
        let all = two(view, sel("textRangeFromPosition:toPosition:"), begin, end);
        let doc = string_of(one(view, sel("textInRange:"), all));
        let selected = msg_id(view, sel("selectedTextRange"));
        let (s0, s1) = if selected.is_null() {
            (NOT_FOUND, NOT_FOUND)
        } else {
            (
                offset(
                    view,
                    sel("offsetFromPosition:toPosition:"),
                    begin,
                    msg_id(selected, sel("start")),
                ),
                offset(
                    view,
                    sel("offsetFromPosition:toPosition:"),
                    begin,
                    msg_id(selected, sel("end")),
                ),
            )
        };
        let marked_range = msg_id(view, sel("markedTextRange"));
        let marked = if marked_range.is_null() {
            "none".to_string()
        } else {
            format!(
                "{:?}",
                string_of(one(view, sel("textInRange:"), marked_range))
            )
        };
        let r = rect_of(
            view,
            sel("firstRectForRange:"),
            if marked_range.is_null() {
                selected
            } else {
                marked_range
            },
        );
        let caret = rect_of(
            view,
            sel("caretRectForPosition:"),
            if selected.is_null() {
                end
            } else {
                msg_id(selected, sel("end"))
            },
        );
        let int: unsafe extern "C" fn(Id, Sel) -> isize =
            std::mem::transmute(objc_msgSend as *const c_void);
        // Exercise UIKit's real dispatch on the marked range in the
        // simulator, including the abstract selection rectangle subclass.
        let geometry_ok = if marked_range.is_null() {
            false
        } else {
            let rects = one(view, sel("selectionRectsForRange:"), marked_range);
            let first = msg_id(rects, sel("firstObject"));
            let last = msg_id(rects, sel("lastObject"));
            if first.is_null() || last.is_null() {
                false
            } else {
                let read: unsafe extern "C" fn(Id, Sel) -> CgRect = msg_send();
                let rect = read(first, sel("rect"));
                let point = CgPoint {
                    x: rect.origin.x + 0.5,
                    y: rect.origin.y + rect.size.height / 2.0,
                };
                let hit: unsafe extern "C" fn(Id, Sel, CgPoint) -> Id = msg_send();
                let glyph = hit(view, sel("characterRangeAtPoint:"), point);
                let pos = hit(view, sel("closestPositionToPoint:"), point);
                rect.size.width > 0.0
                    && rect.size.height > 0.0
                    && msg_bool(first, sel("containsStart"))
                    && msg_bool(last, sel("containsEnd"))
                    && range_of(glyph).is_some_and(|(a, b)| a < b && offset_of(pos) == a)
            }
        };
        let content = msg_id(view, sel("textContentType"));
        format!(
            "text_input={conforms} doc={doc:?} selected={s0}..{s1} marked={marked} has_text={} \
             first_rect=({:.0},{:.0},{:.0},{:.0}) caret=({:.0},{:.0},{:.0},{:.0}) \
             keyboard_type={} return_key={} autocapitalization={} autocorrection={} \
             secure={} content={:?} geometry={geometry_ok}",
            msg_bool(view, sel("hasText")),
            r.origin.x,
            r.origin.y,
            r.size.width,
            r.size.height,
            caret.origin.x,
            caret.origin.y,
            caret.size.width,
            caret.size.height,
            int(view, sel("keyboardType")),
            int(view, sel("returnKeyType")),
            int(view, sel("autocapitalizationType")),
            int(view, sel("autocorrectionType")),
            msg_bool(view, sel("isSecureTextEntry")),
            if content.is_null() {
                None
            } else {
                Some(string_of(content))
            },
        )
    }
}

/// Build a range through the view's own position methods for self-tests.
unsafe fn test_range(view: Id, start: usize, end: usize) -> Id {
    unsafe {
        let from: unsafe extern "C" fn(Id, Sel, Id, isize) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        let two: unsafe extern "C" fn(Id, Sel, Id, Id) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        let begin = msg_id(view, sel("beginningOfDocument"));
        let a = from(
            view,
            sel("positionFromPosition:offset:"),
            begin,
            start as isize,
        );
        let b = from(
            view,
            sel("positionFromPosition:offset:"),
            begin,
            end as isize,
        );
        two(view, sel("textRangeFromPosition:toPosition:"), a, b)
    }
}

/// For self-tests. The view must be the live StippleUIView.
pub(super) unsafe fn select(view: Id, start: usize, end: usize) {
    unsafe {
        let r = test_range(view, start, end);
        if !r.is_null() {
            super::msg_void_id(view, sel("setSelectedTextRange:"), r);
        }
    }
}

/// For self-tests. The view must be the live StippleUIView.
pub(super) unsafe fn replace(view: Id, start: usize, end: usize, text: &str) {
    unsafe {
        let r = test_range(view, start, end);
        let replace: unsafe extern "C" fn(Id, Sel, Id, Id) =
            std::mem::transmute(objc_msgSend as *const c_void);
        if !r.is_null() {
            replace(view, sel("replaceRange:withText:"), r, nsstring(text));
        }
    }
}
