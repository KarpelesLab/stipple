//! Pressing a control through NSAccessibility: `AXPress`, which VoiceOver
//! sends for VO-Space and an assistive app with `AXUIElementPerformAction`.
//!
//! The elements of the controls a click activates (buttons, menu items,
//! checkboxes, switches, selects, tabs, column headers) are instances of
//! `StippleAXPressElement`, an `NSAccessibilityElement` subclass made at run
//! time whose `accessibilityPerformPress` clicks the middle of the element's
//! node, wherever its identity is in the tree of the frame on screen: a
//! pointer move, press and release at that point of the view, queued for
//! the window and delivered by the event loop once AppKit returns (as iOS's
//! `accessibilityActivate` taps its node). An element whose node is gone
//! fails the press. AppKit lists `AXPress`
//! among an element's actions when it implements the method, so the other
//! elements, which have nothing to press, don't get the class (they are
//! `StippleAXElement`s; both have the methods of
//! [`ax_value`](super::ax_value)).

use std::ffi::c_void;

use super::{
    Class, Id, Sel, class, class_addMethod, msg_id, objc_allocateClassPair, objc_getClass,
    objc_registerClassPair, sel,
};
use crate::platform::access::A11yRole;
use crate::platform::event::Event;
use crate::platform::native::objc::Bool;

/// Whether a click activates a node of `role`, so its element has `AXPress`.
pub(super) fn pressable(role: A11yRole) -> bool {
    use A11yRole::*;
    matches!(
        role,
        Button | MenuItem | CheckBox | RadioButton | Switch | ComboBox | Tab | ColumnHeader
    )
}

/// `StippleAXPressElement`, made on first use.
pub(super) fn press_class() -> Class {
    let name = c"StippleAXPressElement";
    let _making = super::ax_value::MAKING_CLASS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    unsafe {
        let existing = objc_getClass(name.as_ptr());
        if !existing.is_null() {
            return existing;
        }
        let cls = objc_allocateClassPair(class("NSAccessibilityElement"), name.as_ptr(), 0);
        if cls.is_null() {
            return class("NSAccessibilityElement");
        }
        // The value, selection and scroll-to-visible methods every
        // element has (see `ax_value`).
        super::ax_value::add_common(cls);
        class_addMethod(
            cls,
            sel("accessibilityPerformPress"),
            perform_press as *const c_void,
            c"c@:".as_ptr(),
        );
        objc_registerClassPair(cls);
        cls
    }
}

/// `accessibilityPerformPress`: click the middle of the element's node, in
/// the window whose view it is under, where the node is in the tree of the
/// frame on screen (found by its identity: a row inserted above it since
/// VoiceOver read it leaves it its own), brought into view first when a
/// scroll container hides it (see `access::reveal`). `NO` when it isn't
/// under a window any more or its node is gone, rather than pressing
/// what is now where it was.
extern "C" fn perform_press(this: Id, _cmd: Sel) -> Bool {
    let label = super::nsstring_to_string(unsafe { msg_id(this, sel("accessibilityLabel")) });
    let pressed = super::ax_value::act_on_node(this, |root, path| {
        if root.scroll_into_view_events(path).is_some() {
            println!("Cocoa a11y: AXPress on a node out of view: scrolled to it first");
        }
        let events = root.activate_events(path)?;
        if let Some(Event::PointerButton { position, .. }) = events.last() {
            println!(
                "Cocoa a11y: AXPress {label:?} at {:.0},{:.0}",
                position.x, position.y
            );
        }
        Some(events)
    });
    match pressed {
        Some(true) => Bool::YES,
        Some(false) => {
            println!("Cocoa a11y: AXPress {label:?} came while the event state was in use");
            Bool::NO
        }
        None => {
            println!("Cocoa a11y: AXPress {label:?} on an element whose node is gone");
            Bool::NO
        }
    }
}
