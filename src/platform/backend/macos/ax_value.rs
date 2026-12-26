//! Values, text ranges, scroll areas and change notifications through
//! NSAccessibility (what [`ax_plan`](super::ax_plan) works out, sent to
//! AppKit).
//!
//! Every element is an instance of a run-time subclass of
//! `NSAccessibilityElement`: `StippleAXElement`, `StippleAXPressElement`
//! (with `AXPress`, see [`ax_press`](super::ax_press)) or
//! `StippleAXScrollBar`. Each remembers its node's identity (an associated
//! object; a scroll bar its container's), finds its window up its parents,
//! and its node in the window's tree by that identity wherever the node is
//! now (a row inserted above it leaves it its own), or not at all once the
//! node is gone, when what a client asks of it fails. On top of the
//! properties `NSAccessibilityElement` stores, they:
//!
//! - answer `accessibilityAttributedStringForRange:` with their text's
//!   runs (see [`ax_attributed`](super::ax_attributed));
//! - forward a client's `setAccessibilityValue:` on a field to the app (its
//!   text replaced through the input-method path, after a click to focus
//!   it), and `setAccessibilitySelectedTextRange:` (the field selects the
//!   range); `isAccessibilitySelectorAllowed:` says only those are settable.
//!   The elements' own values are set through `NSAccessibilityElement`'s
//!   setters directly, so building them forwards nothing;
//! - (no `AXScrollToVisible`: the protocol has no method for it, and
//!   overriding the legacy `accessibilityActionNames` to add it left every
//!   element with no actions at all as AppKit saw them, `AXPress` included;
//!   seen in CI's axprobe);
//! - as a scroll bar (an `AXScrollBar` child of a scroll area, a list, a
//!   tree or a table that scrolls, appended after its content and named as
//!   its `accessibilityVerticalScrollBar` or `…HorizontalScrollBar`; one
//!   each way for a container scrolling both ways), take an `AXValue` of
//!   `0..=1` (scrolling there) and `AXIncrement` / `AXDecrement` (a page on
//!   or back).
//!
//! What a client asks is queued for the window as events (a wheel, a click,
//! input-method edits; see `platform::access`) and delivered by the event
//! loop once AppKit returns.

use std::collections::HashMap;
use std::ffi::c_void;
use std::rc::Rc;

use super::ax_plan;
use super::{
    CTX, CgPoint, CgRect, CgSize, Class, Id, MacWindow, Sel, class, class_addMethod, msg_f64,
    msg_id, msg_void, msg_void_id, nsstring, nsstring_to_string, objc_allocateClassPair,
    objc_getClass, objc_msgSend, objc_registerClassPair, post_wake_event, sel, window_for_view,
};
use crate::platform::access::{A11yChange, A11yNode};
use crate::platform::event::Event;
use crate::platform::native::objc::Bool;

#[link(name = "objc", kind = "dylib")]
unsafe extern "C" {
    fn objc_setAssociatedObject(object: Id, key: *const c_void, value: Id, policy: usize);
    fn objc_getAssociatedObject(object: Id, key: *const c_void) -> Id;
    fn class_getMethodImplementation(cls: Class, name: Sel) -> *const c_void;
    fn object_getClass(object: Id) -> Class;
}

/// Held while one of our element classes is made, so threads making one
/// at once (tests do; the app makes them on the main thread) don't each
/// make a class of the name, or fall back to the plain one.
pub(super) static MAKING_CLASS: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    fn NSAccessibilityPostNotification(element: Id, notification: Id);
}

/// The key of the associated object holding an element's identity.
static PATH_KEY: u8 = 0;
/// `OBJC_ASSOCIATION_RETAIN_NONATOMIC`.
const RETAIN_NONATOMIC: usize = 1;
/// `NSAccessibilityOrientationVertical` / `…Horizontal`.
const ORIENTATION_VERTICAL: i64 = 1;
const ORIENTATION_HORIZONTAL: i64 = 2;

/// `NSRange`.
#[repr(C)]
#[derive(Clone, Copy)]
struct NsRange {
    location: u64,
    length: u64,
}

/// What an element stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    Node,
    /// A scroll container's bar along its own axis (its `scroll`'s).
    Bar,
    /// The sideways bar of a container scrolling both ways (its
    /// `scroll_x`'s).
    SideBar,
}

impl Kind {
    /// The scrolling of `node` (its container) a bar of this kind shows;
    /// `None` for a node's own element.
    fn axis(self, node: &A11yNode) -> Option<crate::platform::access::A11yScroll> {
        match self {
            Kind::Node => None,
            Kind::Bar => node.scroll,
            Kind::SideBar => node.scroll_along(true),
        }
    }
}

/// `NSAccessibilityElement`'s own implementation of `name`, to call on one
/// of our elements as `super` would.
fn base(name: &str) -> *const c_void {
    unsafe { class_getMethodImplementation(class("NSAccessibilityElement"), sel(name)) }
}

/// Set a property through `NSAccessibilityElement`'s setter (not ours,
/// which would forward it to the app).
pub(super) unsafe fn store_id(el: Id, setter: &str, value: Id) {
    unsafe {
        let f: unsafe extern "C" fn(Id, Sel, Id) = std::mem::transmute(base(setter));
        f(el, sel(setter), value);
    }
}

pub(super) unsafe fn store_i64(el: Id, setter: &str, value: i64) {
    unsafe {
        let f: unsafe extern "C" fn(Id, Sel, i64) = std::mem::transmute(base(setter));
        f(el, sel(setter), value);
    }
}

pub(super) unsafe fn store_range(el: Id, setter: &str, (location, length): (usize, usize)) {
    unsafe {
        let f: unsafe extern "C" fn(Id, Sel, NsRange) = std::mem::transmute(base(setter));
        let r = NsRange {
            location: location as u64,
            length: length as u64,
        };
        f(el, sel(setter), r);
    }
}

fn number_i64(v: i64) -> Id {
    unsafe {
        let f: unsafe extern "C" fn(Id, Sel, i64) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(class("NSNumber"), sel("numberWithInteger:"), v)
    }
}

fn number_f64(v: f64) -> Id {
    unsafe {
        let f: unsafe extern "C" fn(Id, Sel, f64) -> Id =
            std::mem::transmute(objc_msgSend as *const c_void);
        f(class("NSNumber"), sel("numberWithDouble:"), v)
    }
}

/// The methods every one of our element classes has (see the module docs).
///
/// # Safety
/// `cls` is a class pair still being built.
pub(super) unsafe fn add_common(cls: Class) {
    let methods: [(&str, *const c_void, &std::ffi::CStr); 4] = [
        super::ax_attributed::METHOD,
        (
            "setAccessibilityValue:",
            set_value as *const c_void,
            c"v@:@",
        ),
        (
            "setAccessibilitySelectedTextRange:",
            set_selected_range as *const c_void,
            c"v@:{_NSRange=QQ}",
        ),
        (
            "isAccessibilitySelectorAllowed:",
            selector_allowed as *const c_void,
            c"c@::",
        ),
    ];
    for (name, imp, types) in methods {
        unsafe { class_addMethod(cls, sel(name), imp, types.as_ptr()) };
    }
}

/// A run-time subclass of `NSAccessibilityElement` named `name`, with the
/// common methods and `extra`.
pub(super) fn subclass(
    name: &std::ffi::CStr,
    extra: &[(&str, *const c_void, &std::ffi::CStr)],
) -> Class {
    let _making = MAKING_CLASS.lock().unwrap_or_else(|e| e.into_inner());
    unsafe {
        let existing = objc_getClass(name.as_ptr());
        if !existing.is_null() {
            return existing;
        }
        let cls = objc_allocateClassPair(class("NSAccessibilityElement"), name.as_ptr(), 0);
        if cls.is_null() {
            return class("NSAccessibilityElement");
        }
        add_common(cls);
        for &(sel_name, imp, types) in extra {
            class_addMethod(cls, sel(sel_name), imp, types.as_ptr());
        }
        objc_registerClassPair(cls);
        cls
    }
}

/// `StippleAXElement`: the element of a node nothing presses.
pub(super) fn element_class() -> Class {
    subclass(c"StippleAXElement", &[])
}

/// `StippleAXScrollBar`: a scroll container's scroll bar.
fn bar_class() -> Class {
    subclass(
        c"StippleAXScrollBar",
        &[
            (
                "accessibilityPerformIncrement",
                bar_increment as *const c_void,
                c"c@:",
            ),
            (
                "accessibilityPerformDecrement",
                bar_decrement as *const c_void,
                c"c@:",
            ),
        ],
    )
}

/// The elements made for a window's tree, by what they stand for (a node's
/// identity; a scroll area's bar its container's): kept (retained) from one
/// tree to the next, so a node's element is the same object while the node
/// lives, wherever it moves in the tree (a client's reference to it stays
/// good, and VoiceOver's cursor on it), with what it says set again from
/// the node each time.
#[derive(Default)]
pub(super) struct Kept {
    /// The elements of the tree built last.
    now: HashMap<(Kind, u64), Id>,
    /// Those of the one before, while a tree is built: what is left of them
    /// once it is, is gone.
    before: HashMap<(Kind, u64), Id>,
}

impl Kept {
    /// Start building the elements of a new tree.
    pub(super) fn start(&mut self) {
        let now = std::mem::take(&mut self.now);
        for (_, el) in std::mem::replace(&mut self.before, now) {
            unsafe { msg_void(el, sel("release")) };
        }
    }

    /// The tree is built: release the elements of nodes that went.
    pub(super) fn finish(&mut self) {
        for (_, el) in self.before.drain() {
            unsafe { msg_void(el, sel("release")) };
        }
    }

    /// Release them all (the window closed).
    pub(super) fn clear(&mut self) {
        self.start();
        self.finish();
    }

    /// The element of class `cls` standing for `what`, with the role,
    /// frame, label and parent given: the one made for it before (its other
    /// properties cleared), or a new one.
    ///
    /// # Safety
    /// `role` and `label` are `NSString`s, `parent` an accessibility element.
    pub(super) unsafe fn element(
        &mut self,
        what: (Kind, u64),
        cls: Class,
        role: Id,
        frame: CgRect,
        label: Id,
        parent: Id,
    ) -> Id {
        let kept = self
            .before
            .remove(&what)
            .filter(|&el| unsafe { object_getClass(el) } == cls);
        let el = match kept {
            Some(el) => unsafe {
                reset(el);
                set_basics(el, role, frame, label, parent);
                el
            },
            None => unsafe {
                let el = new_element(cls, role, frame, label, parent);
                if el.is_null() {
                    return el;
                }
                msg_id(el, sel("retain"))
            },
        };
        if let Some(old) = self.now.insert(what, el) {
            unsafe { msg_void(old, sel("release")) };
        }
        el
    }

    /// How many elements are kept.
    pub(super) fn len(&self) -> usize {
        self.now.len()
    }
}

/// Clear what a kept element said of its node before (everything an element
/// is given beyond its role, frame, label and parent), so it says only what
/// its node now does.
///
/// # Safety
/// `el` is one of our elements.
unsafe fn reset(el: Id) {
    let null = std::ptr::null_mut();
    unsafe {
        for setter in [
            "setAccessibilityValue:",
            "setAccessibilitySubrole:",
            "setAccessibilityPlaceholderValue:",
            "setAccessibilityChildren:",
            "setAccessibilityContents:",
            "setAccessibilityHorizontalScrollBar:",
            "setAccessibilityVerticalScrollBar:",
            "setAccessibilityMinValue:",
            "setAccessibilityMaxValue:",
            "setAccessibilityValueDescription:",
            "setAccessibilitySelectedText:",
            "setAccessibilityRows:",
            "setAccessibilityColumnHeaderUIElements:",
            "setAccessibilityTitleUIElement:",
            "setAccessibilityServesAsTitleForUIElements:",
            "setAccessibilityLinkedUIElements:",
            "setAccessibilityDisclosedByRow:",
            "setAccessibilityDisclosedRows:",
        ] {
            store_id(el, setter, null);
        }
        for setter in [
            "setAccessibilityNumberOfCharacters:",
            "setAccessibilityInsertionPointLineNumber:",
            "setAccessibilityOrientation:",
            "setAccessibilityRowCount:",
            "setAccessibilityColumnCount:",
            "setAccessibilityIndex:",
            "setAccessibilityDisclosureLevel:",
        ] {
            store_i64(el, setter, 0);
        }
        for setter in [
            "setAccessibilitySelectedTextRange:",
            "setAccessibilityVisibleCharacterRange:",
            "setAccessibilityRowIndexRange:",
            "setAccessibilityColumnIndexRange:",
        ] {
            store_range(el, setter, (0, 0));
        }
        let f: unsafe extern "C" fn(Id, Sel, bool) =
            std::mem::transmute(base("setAccessibilityFocused:"));
        f(el, sel("setAccessibilityFocused:"), false);
    }
}

/// Set an element's role, frame, label and parent.
///
/// # Safety
/// As [`new_element`].
unsafe fn set_basics(el: Id, role: Id, frame: CgRect, label: Id, parent: Id) {
    unsafe {
        let set_rect: unsafe extern "C" fn(Id, Sel, CgRect) =
            std::mem::transmute(objc_msgSend as *const c_void);
        msg_void_id(el, sel("setAccessibilityRole:"), role);
        set_rect(el, sel("setAccessibilityFrame:"), frame);
        msg_void_id(el, sel("setAccessibilityLabel:"), label);
        msg_void_id(el, sel("setAccessibilityParent:"), parent);
    }
}

/// A new (autoreleased) element of class `cls`, as
/// `+accessibilityElementWithRole:frame:label:parent:` makes one.
///
/// # Safety
/// `role` and `label` are `NSString`s, `parent` an accessibility element.
pub(super) unsafe fn new_element(cls: Class, role: Id, frame: CgRect, label: Id, parent: Id) -> Id {
    unsafe {
        let el = msg_id(msg_id(cls, sel("alloc")), sel("init"));
        if el.is_null() {
            return el;
        }
        set_basics(el, role, frame, label, parent);
        msg_id(el, sel("autorelease"))
    }
}

/// What an element remembers, as `"n:{identity}"` (a node),
/// `"b:{identity}"` (its scroll bar) or `"x:{identity}"` (its sideways
/// one, when it scrolls both ways), in hex.
fn tag(kind: Kind, identity: u64) -> String {
    let k = match kind {
        Kind::Node => "n",
        Kind::Bar => "b",
        Kind::SideBar => "x",
    };
    format!("{k}:{identity:x}")
}

fn untag(s: &str) -> Option<(Kind, u64)> {
    let (k, id) = s.split_once(':')?;
    let kind = match k {
        "n" => Kind::Node,
        "b" => Kind::Bar,
        "x" => Kind::SideBar,
        _ => return None,
    };
    Some((kind, u64::from_str_radix(id, 16).ok()?))
}

unsafe fn remember(el: Id, kind: Kind, identity: u64) {
    unsafe {
        objc_setAssociatedObject(
            el,
            (&raw const PATH_KEY).cast(),
            nsstring(&tag(kind, identity)),
            RETAIN_NONATOMIC,
        );
    }
}

/// What an element stands for (its kind, and its node's identity), as
/// [`remember`]ed.
pub(super) fn remembered(el: Id) -> Option<(Kind, u64)> {
    let s = unsafe { objc_getAssociatedObject(el, (&raw const PATH_KEY).cast()) };
    if s.is_null() {
        return None;
    }
    untag(&nsstring_to_string(s))
}

/// The window an element is in (up its parents to the view), what it stands
/// for, and its node's identity.
fn owner(el: Id) -> Option<(Rc<MacWindow>, Kind, u64)> {
    let (kind, identity) = remembered(el)?;
    unsafe {
        let mut at = el;
        for _ in 0..256 {
            at = msg_id(at, sel("accessibilityParent"));
            if at.is_null() {
                return None;
            }
            if let Some(w) = window_for_view(at) {
                return Some((w, kind, identity));
            }
        }
        None
    }
}

/// Run `f` with the element's window, kind and node (its window's tree and
/// the node's path in it now, found by its identity); `None` when it isn't
/// in a window's tree any more, or its node is gone.
fn with_node<R>(el: Id, f: impl FnOnce(&MacWindow, Kind, &A11yNode, &[usize]) -> R) -> Option<R> {
    let (win, kind, identity) = owner(el)?;
    let tree = win.a11y_tree.try_borrow().ok()?;
    let root = tree.as_ref()?;
    let path = root.path_of(identity)?;
    Some(f(&win, kind, root, &path))
}

/// Run `f` with the node element `el` stands for (not a scroll bar's);
/// `None` when it isn't in a window's tree any more.
pub(super) fn with_element_node<R>(el: Id, f: impl FnOnce(&A11yNode) -> R) -> Option<R> {
    with_node(el, |_, kind, root, path| {
        (kind == Kind::Node)
            .then(|| root.at_path(path).map(f))
            .flatten()
    })
    .flatten()
}

/// Queue the events `f` makes from the element's window's tree and its
/// node's path (`None` from `f`: nothing to do); whether they were queued,
/// `None` when nothing was.
pub(super) fn act_on_node(
    el: Id,
    f: impl FnOnce(&A11yNode, &[usize]) -> Option<Vec<Event>>,
) -> Option<bool> {
    with_node(el, |win, kind, root, path| {
        if kind != Kind::Node {
            return None;
        }
        Some(queue(win.view, f(root, path)?))
    })
    .flatten()
}

/// Queue `events` for `view`'s window and wake the loop to deliver them.
fn queue(view: Id, events: Vec<Event>) -> bool {
    if events.is_empty() {
        return true;
    }
    let queued = CTX.with(|c| {
        // (AppKit may ask from inside other work; never panic here.)
        let Ok(mut c) = c.try_borrow_mut() else {
            return false;
        };
        c.window_pending
            .extend(events.into_iter().map(|e| (view, e)));
        true
    });
    if queued {
        post_wake_event();
    }
    queued
}

fn debug() -> bool {
    std::env::var_os("STIPPLE_COCOA_A11Y").is_some()
}

/// `setAccessibilityValue:`: a field's new text, or where its scroll bar
/// scrolls to; stored as `NSAccessibilityElement` does for anything else.
extern "C" fn set_value(this: Id, cmd: Sel, value: Id) {
    let done = with_node(this, |win, kind, root, path| {
        let node = root.at_path(path)?;
        let events = match kind {
            Kind::Node if ax_plan::settable_text(node) => {
                let text = if value.is_null() {
                    String::new()
                } else {
                    nsstring_to_string(unsafe { msg_id(value, sel("description")) })
                };
                if debug() {
                    println!("Cocoa a11y: AXValue set to {text:?}");
                }
                node.set_text_events(&text)
            }
            // A slider: pressed where the value lies.
            Kind::Node if ax_plan::range_settable(node) && !value.is_null() => {
                let v = unsafe { msg_f64(value, sel("doubleValue")) };
                if debug() {
                    println!("Cocoa a11y: AXValue set to {v}");
                }
                node.set_range_events(v)?
            }
            Kind::Bar | Kind::SideBar if !value.is_null() => {
                let fraction = unsafe { msg_f64(value, sel("doubleValue")) };
                if debug() {
                    println!("Cocoa a11y: scroll bar set to {fraction:.2}");
                }
                let s = kind.axis(node)?;
                node.scroll_along_to_fraction_events(s.horizontal, fraction)
                    .unwrap_or_default()
            }
            _ => return None,
        };
        Some(queue(win.view, events))
    })
    .flatten();
    if done.is_none() {
        unsafe {
            let f: unsafe extern "C" fn(Id, Sel, Id) =
                std::mem::transmute(base("setAccessibilityValue:"));
            f(this, cmd, value);
        }
    }
}

/// `setAccessibilitySelectedTextRange:`: the field selects the range.
extern "C" fn set_selected_range(this: Id, cmd: Sel, range: NsRange) {
    let done = with_node(this, |win, kind, root, path| {
        let node = root.at_path(path).filter(|_| kind == Kind::Node)?;
        ax_plan::text_value(node)?;
        let (anchor, caret) =
            ax_plan::range_bytes(node, range.location as usize, range.length as usize);
        if debug() {
            println!(
                "Cocoa a11y: AXSelectedTextRange set to {},{}",
                range.location, range.length
            );
        }
        Some(queue(win.view, node.select_events(anchor, caret)?))
    })
    .flatten();
    if done.is_none() {
        unsafe {
            let f: unsafe extern "C" fn(Id, Sel, NsRange) =
                std::mem::transmute(base("setAccessibilitySelectedTextRange:"));
            f(this, cmd, range);
        }
    }
}

/// `isAccessibilitySelectorAllowed:`: only a field's value and selection,
/// and a scroll bar's value, are a client's to set.
extern "C" fn selector_allowed(this: Id, cmd: Sel, selector: Sel) -> Bool {
    let value = selector == sel("setAccessibilityValue:");
    let range = selector == sel("setAccessibilitySelectedTextRange:");
    if value || range {
        return Bool::from(
            with_node(this, |_, kind, root, path| {
                let Some(node) = root.at_path(path) else {
                    return false;
                };
                match kind {
                    Kind::Bar | Kind::SideBar => value,
                    Kind::Node if value => {
                        ax_plan::settable_text(node) || ax_plan::range_settable(node)
                    }
                    Kind::Node => ax_plan::text_value(node).is_some(),
                }
            })
            .unwrap_or(false),
        );
    }
    unsafe {
        let f: unsafe extern "C" fn(Id, Sel, Sel) -> Bool =
            std::mem::transmute(base("isAccessibilitySelectorAllowed:"));
        f(this, cmd, selector)
    }
}

/// A page on or back, from a scroll bar.
fn bar_page(this: Id, forward: bool) -> bool {
    with_node(this, |win, kind, root, path| {
        let node = root.at_path(path)?;
        let s = kind.axis(node)?;
        let events = node.scroll_along_page_events(s.horizontal, forward)?;
        Some(queue(win.view, events))
    })
    .flatten()
    .unwrap_or(false)
}

extern "C" fn bar_increment(this: Id, _cmd: Sel) -> Bool {
    Bool::from(bar_page(this, true))
}

extern "C" fn bar_decrement(this: Id, _cmd: Sel) -> Bool {
    Bool::from(bar_page(this, false))
}

/// Give a freshly made element `el` for `node` (of identity `identity`,
/// under `root`) what it says beyond its role and label: its identity,
/// subrole, value, text ranges, and a scroll area's role.
///
/// # Safety
/// `el` is one of our elements (or null).
pub(super) unsafe fn decorate(el: Id, node: &A11yNode, identity: u64, root: Option<&A11yNode>) {
    if el.is_null() {
        return;
    }
    unsafe {
        remember(el, Kind::Node, identity);
        if let Some(role) = ax_plan::role_override(node) {
            msg_void_id(el, sel("setAccessibilityRole:"), nsstring(role));
        }
        if let Some(sub) = ax_plan::subrole(node) {
            msg_void_id(el, sel("setAccessibilitySubrole:"), nsstring(sub));
        }
        if let Some(label) = ax_plan::field_label(node, root) {
            msg_void_id(el, sel("setAccessibilityLabel:"), nsstring(&label));
        }
        if let Some(text) = ax_plan::text_value(node) {
            store_id(el, "setAccessibilityValue:", nsstring(text));
            let len = ax_plan::utf16_len(text);
            store_i64(el, "setAccessibilityNumberOfCharacters:", len as i64);
            store_i64(el, "setAccessibilityInsertionPointLineNumber:", 0);
            store_range(el, "setAccessibilityVisibleCharacterRange:", (0, len));
            if let Some((at, n)) = ax_plan::selected_range(node) {
                store_range(el, "setAccessibilitySelectedTextRange:", (at, n));
                let t: Vec<u16> = text.encode_utf16().skip(at).take(n).collect();
                let selected = String::from_utf16_lossy(&t);
                store_id(el, "setAccessibilitySelectedText:", nsstring(&selected));
            }
        } else if let Some(n) = ax_plan::number_value(node) {
            store_id(el, "setAccessibilityValue:", number_i64(n));
        }
    }
}

/// The scroll bars of `el`, the element of scroll container `node` (of
/// identity `identity`) whose frame is `frame` (screen coordinates): one
/// each way its content overflows (its own axis', and sideways too for a
/// container scrolling both ways), made, named as its vertical or
/// horizontal scroll bar, and returned to be appended to its children.
/// Empty when its content fits.
///
/// # Safety
/// `el` is one of our elements.
pub(super) unsafe fn scroll_bars(
    kept: &mut Kept,
    el: Id,
    node: &A11yNode,
    identity: u64,
    frame: CgRect,
) -> Vec<Id> {
    [Kind::Bar, Kind::SideBar]
        .into_iter()
        .filter_map(|kind| {
            let s = kind.axis(node).filter(|s| s.scrolls())?;
            unsafe { scroll_bar(kept, el, kind, s, identity, frame) }
        })
        .collect()
}

/// The scroll bar of kind `kind` (showing `s`) of `el`, the element of
/// scroll container of identity `identity` whose frame is `frame`.
///
/// # Safety
/// `el` is one of our elements.
unsafe fn scroll_bar(
    kept: &mut Kept,
    el: Id,
    kind: Kind,
    s: crate::platform::access::A11yScroll,
    identity: u64,
    frame: CgRect,
) -> Option<Id> {
    let f = (
        frame.origin.x,
        frame.origin.y,
        frame.size.width,
        frame.size.height,
    );
    let [x, y, w, h] = ax_plan::bar_frame(f, s.horizontal, s.rtl);
    let bar_frame = CgRect {
        origin: CgPoint { x, y },
        size: CgSize {
            width: w,
            height: h,
        },
    };
    unsafe {
        let bar = kept.element(
            (kind, identity),
            bar_class(),
            nsstring("AXScrollBar"),
            bar_frame,
            nsstring(""),
            el,
        );
        if bar.is_null() {
            return None;
        }
        remember(bar, kind, identity);
        let orientation = if s.horizontal {
            ORIENTATION_HORIZONTAL
        } else {
            ORIENTATION_VERTICAL
        };
        store_i64(bar, "setAccessibilityOrientation:", orientation);
        store_id(bar, "setAccessibilityValue:", number_f64(s.fraction()));
        store_id(bar, "setAccessibilityMinValue:", number_f64(0.0));
        store_id(bar, "setAccessibilityMaxValue:", number_f64(1.0));
        let which = if s.horizontal {
            "setAccessibilityHorizontalScrollBar:"
        } else {
            "setAccessibilityVerticalScrollBar:"
        };
        msg_void_id(el, sel(which), bar);
        Some(bar)
    }
}

/// A [`ScrollBar`](crate::platform::A11yRole::ScrollBar) node of the
/// tree that no scroll area's own bar stands for: its orientation and its
/// value, `0..=1`.
///
/// # Safety
/// `el` is one of our elements.
pub(super) unsafe fn scroll_bar_node(el: Id, node: &A11yNode) {
    let Some(s) = node.scroll_bar else {
        return;
    };
    unsafe {
        let orientation = if s.horizontal {
            ORIENTATION_HORIZONTAL
        } else {
            ORIENTATION_VERTICAL
        };
        store_i64(el, "setAccessibilityOrientation:", orientation);
        store_id(el, "setAccessibilityValue:", number_f64(s.fraction()));
        store_id(el, "setAccessibilityMinValue:", number_f64(0.0));
        store_id(el, "setAccessibilityMaxValue:", number_f64(1.0));
    }
}

/// What an element says of its value, for the in-process dump: `value=…`
/// (and `subrole=…`), or nothing.
pub(super) fn describe(el: Id) -> String {
    let mut out = String::new();
    unsafe {
        let v = msg_id(el, sel("accessibilityValue"));
        if !v.is_null() {
            let s = nsstring_to_string(msg_id(v, sel("description")));
            out.push_str(&format!(" value={s}"));
        }
        let sub = nsstring_to_string(msg_id(el, sel("accessibilitySubrole")));
        if !sub.is_empty() {
            out.push_str(&format!(" subrole={sub}"));
        }
    }
    out
}

/// The tree went from `old` to `new` under `view` (its elements made again):
/// post the notifications for what changed on the new elements.
pub(super) fn announce(view: Id, old: Option<&A11yNode>, new: &A11yNode) {
    let Some(old) = old else {
        return;
    };
    let changes: Vec<A11yChange> = crate::platform::access::changes(old, new);
    for post in ax_plan::plan(new, &changes) {
        let el = if post.path.is_empty() {
            Some(view)
        } else {
            super::ax_focus::element_at(view, &post.path)
        };
        let Some(mut el) = el else {
            continue;
        };
        if let Some(sideways) = post.bar {
            let which = if sideways {
                "accessibilityHorizontalScrollBar"
            } else {
                "accessibilityVerticalScrollBar"
            };
            el = unsafe { msg_id(el, sel(which)) };
            if el.is_null() {
                continue;
            }
        }
        unsafe { NSAccessibilityPostNotification(el, nsstring(post.name)) };
        if debug() {
            println!("Cocoa a11y: posted {} at {:?}", post.name, post.path);
        }
    }
}
