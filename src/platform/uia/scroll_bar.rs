//! Scroll bars under UI Automation: a node of
//! [`A11yRole::ScrollBar`](crate::platform::A11yRole::ScrollBar) is a
//! `ScrollBar` control with its `Orientation`, and the `RangeValue` pattern
//! (`IRangeValueProvider`): its value is the container's offset (logical
//! pixels from its start), from 0 to the largest (`uia_logic::bar_numbers`);
//! setting it scrolls the container there, through the wheel the other
//! scroll actions use (see `platform::access::actions`), and a value
//! outside the range is invalid (`uia_logic::bar_target`). Its value moving
//! raises a `RangeValue.Value` property change (`uia_logic::events`).

use super::patterns::{deliver, iface, iface_qi};
use super::*;
use crate::platform::access::A11yScroll;

pub(super) const UIA_ScrollBarControlTypeId: i32 = 50014;
pub(super) const UIA_RangeValuePatternId: i32 = 10003;
const UIA_OrientationPropertyId: i32 = 30023;
const UIA_IsRangeValuePatternAvailablePropertyId: i32 = 30033;
const UIA_RangeValueValuePropertyId: i32 = 30047;
const UIA_RangeValueIsReadOnlyPropertyId: i32 = 30048;
const UIA_RangeValueMinimumPropertyId: i32 = 30049;
const UIA_RangeValueMaximumPropertyId: i32 = 30050;
const UIA_RangeValueLargeChangePropertyId: i32 = 30051;
const UIA_RangeValueSmallChangePropertyId: i32 = 30052;
/// `OrientationType_Horizontal` / `…Vertical`.
const ORIENTATION_HORIZONTAL: i32 = 1;
const ORIENTATION_VERTICAL: i32 = 2;

const IID_IRangeValueProvider: Guid = Guid(
    0x36dc_7aef,
    0x33e6,
    0x4691,
    [0xaf, 0xe1, 0x2b, 0xe7, 0x27, 0x4b, 0x3d, 0x33],
);

/// The scroll bar state of `p`'s node, if it is a scroll bar.
unsafe fn bar_of(p: *const Provider) -> Option<(&'static A11yNode, A11yScroll)> {
    let n: &'static A11yNode = unsafe { node_of(p) }?;
    Some((n, n.scroll_bar?))
}

/// Answer scroll bar property `id` of `p` into `v`; false when `id` isn't
/// one of them (or `p` isn't a scroll bar).
pub(super) unsafe fn property(p: *const Provider, id: i32, v: &mut Variant) -> bool {
    let Some((_, s)) = (unsafe { bar_of(p) }) else {
        return false;
    };
    let (value, min, max, small, large) = logic::bar_numbers(&s);
    let r8 = |v: &mut Variant, x: f64| {
        v.vt = VT_R8;
        v.val = x.to_bits();
    };
    match id {
        UIA_OrientationPropertyId => {
            v.vt = VT_I4;
            let o = if s.horizontal {
                ORIENTATION_HORIZONTAL
            } else {
                ORIENTATION_VERTICAL
            };
            v.val = o as u32 as u64;
        }
        UIA_IsRangeValuePatternAvailablePropertyId => {
            v.vt = VT_BOOL;
            v.val = VARIANT_TRUE;
        }
        UIA_RangeValueIsReadOnlyPropertyId => {
            v.vt = VT_BOOL;
            v.val = 0;
        }
        UIA_RangeValueValuePropertyId => r8(v, value),
        UIA_RangeValueMinimumPropertyId => r8(v, min),
        UIA_RangeValueMaximumPropertyId => r8(v, max),
        UIA_RangeValueLargeChangePropertyId => r8(v, large),
        UIA_RangeValueSmallChangePropertyId => r8(v, small),
        _ => return false,
    }
    true
}

#[repr(C)]
pub(super) struct RangeVtbl {
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    set_value: unsafe extern "system" fn(*mut c_void, f64) -> Hresult,
    get_value: unsafe extern "system" fn(*mut c_void, *mut f64) -> Hresult,
    get_is_read_only: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hresult,
    get_maximum: unsafe extern "system" fn(*mut c_void, *mut f64) -> Hresult,
    get_minimum: unsafe extern "system" fn(*mut c_void, *mut f64) -> Hresult,
    get_large_change: unsafe extern "system" fn(*mut c_void, *mut f64) -> Hresult,
    get_small_change: unsafe extern "system" fn(*mut c_void, *mut f64) -> Hresult,
}

iface!(
    range_vtable,
    IID_IRangeValueProvider,
    range_owner,
    range_qi,
    range_add_ref,
    range_release
);

/// `SetValue`: scroll the bar's container to that offset (nothing when it
/// is there already); a value outside the range is invalid.
unsafe extern "system" fn set_value(this: *mut c_void, value: f64) -> Hresult {
    unsafe {
        let p = range_owner(this);
        // The bar where it is now (see `live_node`).
        super::patterns::with_live(p, |_, _, n| {
            let Some(s) = n.scroll_bar else {
                return E_FAIL;
            };
            let Some(to) = logic::bar_target(&s, value) else {
                return E_INVALIDARG;
            };
            if let Some(events) = n.scroll_by_events(s.to(to)) {
                deliver(p, events);
            }
            S_OK
        })
    }
}

/// One of the pattern's `double` properties.
unsafe fn double(
    this: *mut c_void,
    ret: *mut f64,
    pick: fn((f64, f64, f64, f64, f64)) -> f64,
) -> Hresult {
    unsafe {
        if ret.is_null() {
            return E_POINTER;
        }
        let p = range_owner(this);
        let Some((_, s)) = bar_of(p) else {
            return missing(p);
        };
        *ret = pick(logic::bar_numbers(&s));
        S_OK
    }
}

unsafe extern "system" fn get_value(this: *mut c_void, r: *mut f64) -> Hresult {
    unsafe { double(this, r, |r| r.0) }
}
unsafe extern "system" fn get_minimum(this: *mut c_void, r: *mut f64) -> Hresult {
    unsafe { double(this, r, |r| r.1) }
}
unsafe extern "system" fn get_maximum(this: *mut c_void, r: *mut f64) -> Hresult {
    unsafe { double(this, r, |r| r.2) }
}
unsafe extern "system" fn get_small_change(this: *mut c_void, r: *mut f64) -> Hresult {
    unsafe { double(this, r, |r| r.3) }
}
unsafe extern "system" fn get_large_change(this: *mut c_void, r: *mut f64) -> Hresult {
    unsafe { double(this, r, |r| r.4) }
}
unsafe extern "system" fn get_is_read_only(this: *mut c_void, r: *mut i32) -> Hresult {
    if r.is_null() {
        return E_POINTER;
    }
    if unsafe { current(range_owner(this)) }.is_none() {
        return UIA_E_ELEMENTNOTAVAILABLE;
    }
    unsafe { *r = 0 };
    S_OK
}

pub(super) static RANGE_VTBL: RangeVtbl = RangeVtbl {
    query_interface: range_qi,
    add_ref: range_add_ref,
    release: range_release,
    set_value,
    get_value,
    get_is_read_only,
    get_maximum,
    get_minimum,
    get_large_change,
    get_small_change,
};

// ---- Self-test --------------------------------------------------------------

/// A double property of the provider behind interface `p` (`NaN` when it
/// isn't one), read through its `…Simple` interface.
pub(super) unsafe fn r8_through(p: *mut c_void, property: i32) -> f64 {
    unsafe {
        let simple = query_through(p, &IID_IRawElementProviderSimple);
        if simple.is_null() {
            return f64::NAN;
        }
        let mut v = Variant::empty();
        (super::patterns::vt::<ProviderVtbl>(simple).get_property_value)(simple, property, &mut v);
        release_through(simple);
        if v.vt == VT_R8 {
            f64::from_bits(v.val)
        } else {
            f64::NAN
        }
    }
}

/// Exercise the scroll bars of a provider tree through their COM
/// interfaces, as a client does: a list's vertical bar and a strip's
/// sideways one, their `Orientation` and RangeValue numbers (through the
/// pattern's interface and as properties), `SetValue` to the end, the
/// middle, where it is and past the end; the container's Scroll pattern
/// beside them, and the RangeValue change a scroll plans. The scrolls (a
/// tree outside a window has nowhere to send them) are recorded and
/// checked: a wheel at the bar, by what reaches the value asked for.
pub fn selftest_scroll_bars() -> Result<(), String> {
    use super::patterns::{find_through, pattern_through, take_recorded, vt};
    use crate::platform::event::{Event, ScrollDelta};
    let at = |offset, max, horizontal| A11yScroll {
        offset,
        max,
        viewport: 100.0,
        horizontal,
        rtl: false,
    };
    let node = |role, name: &str, bounds| A11yNode::new(role, name, bounds);
    let list = A11yNode {
        scroll: Some(at(40.0, 160.0, false)),
        children: (0..9)
            .map(|i| {
                let y = 30.0 * f64::from(i) - 40.0;
                node(A11yRole::Button, &format!("Row {i}"), (0.0, y, 188.0, 30.0))
            })
            .chain([A11yNode {
                scroll_bar: Some(at(40.0, 160.0, false)),
                ..node(A11yRole::ScrollBar, "", (188.0, 0.0, 12.0, 100.0))
            }])
            .collect(),
        ..node(A11yRole::Group, "", (0.0, 0.0, 200.0, 100.0))
    };
    let strip = A11yNode {
        scroll: Some(at(0.0, 300.0, true)),
        children: (0..4)
            .map(|i| {
                let x = 100.0 * f64::from(i);
                node(
                    A11yRole::Button,
                    &format!("Chip {i}"),
                    (x, 120.0, 100.0, 30.0),
                )
            })
            .chain([A11yNode {
                scroll_bar: Some(at(0.0, 300.0, true)),
                ..node(A11yRole::ScrollBar, "", (0.0, 150.0, 100.0, 12.0))
            }])
            .collect(),
        ..node(A11yRole::Group, "Chips", (0.0, 120.0, 100.0, 42.0))
    };
    let root = A11yNode {
        children: vec![list, strip],
        ..node(A11yRole::Window, "Scroll bars", (0.0, 0.0, 400.0, 300.0))
    };
    let tree = UiaTree::build(&root);
    let check = |ok: bool, what: &str| -> Result<(), String> {
        if ok {
            println!("UIA scroll bars: ok: {what}");
            Ok(())
        } else {
            Err(format!("UIA scroll bars: {what}"))
        }
    };
    take_recorded();
    unsafe {
        let frag = query_through(tree.root_provider(), &IID_IRawElementProviderFragment);
        let found = |f: *mut c_void, what: &str| {
            if f.is_null() {
                Err(format!("UIA scroll bars: no {what}"))
            } else {
                Ok(f)
            }
        };

        // The list's bar (the first ScrollBar, depth first).
        let bar = found(
            find_through(frag, UIA_ScrollBarControlTypeId, ""),
            "ScrollBar element",
        )?;
        let orientation = int_through(bar, UIA_OrientationPropertyId);
        let available = int_through(bar, UIA_IsRangeValuePatternAvailablePropertyId) != 0;
        check(
            orientation == ORIENTATION_VERTICAL && available,
            &format!("the list's ScrollBar is vertical ({orientation}), with RangeValue"),
        )?;
        let scroll = pattern_through(bar, UIA_ScrollPatternId);
        let item = pattern_through(bar, UIA_ScrollItemPatternId);
        check(
            scroll.is_null() && item.is_null(),
            "the bar has neither the Scroll pattern (its container has) nor ScrollItem",
        )?;
        let rv = found(pattern_through(bar, UIA_RangeValuePatternId), "RangeValue")?;
        let rvt = vt::<RangeVtbl>(rv);
        let (mut value, mut min, mut max, mut small, mut large) = (-1.0, -1.0, -1.0, -1.0, -1.0);
        let mut ro = 1;
        (rvt.get_value)(rv, &mut value);
        (rvt.get_minimum)(rv, &mut min);
        (rvt.get_maximum)(rv, &mut max);
        (rvt.get_small_change)(rv, &mut small);
        (rvt.get_large_change)(rv, &mut large);
        (rvt.get_is_read_only)(rv, &mut ro);
        let line = crate::platform::event::SCROLL_LINE_PX;
        check(
            value == 40.0
                && min == 0.0
                && max == 160.0
                && small == line
                && large == 80.0
                && ro == 0,
            &format!(
                "RangeValue {value} in {min}..{max}, a line {small}, a page {large}, read-only {ro}"
            ),
        )?;
        let props = [
            r8_through(bar, UIA_RangeValueValuePropertyId),
            r8_through(bar, UIA_RangeValueMinimumPropertyId),
            r8_through(bar, UIA_RangeValueMaximumPropertyId),
            r8_through(bar, UIA_RangeValueSmallChangePropertyId),
            r8_through(bar, UIA_RangeValueLargeChangePropertyId),
        ];
        check(
            props == [value, min, max, small, large],
            &format!("its properties read the same: {props:?}"),
        )?;
        let wheel = |dx: f64, dy: f64| Event::Scroll {
            delta: ScrollDelta::pixels(dx, dy),
        };
        let mid = Event::PointerMoved {
            position: crate::geometry::Point::new(194.0, 50.0),
        };
        let hr = (rvt.set_value)(rv, 160.0);
        let got = take_recorded();
        check(
            hr == S_OK && got == [mid.clone(), wheel(0.0, 120.0)],
            &format!("SetValue(160) wheels the list to its end, at the bar: {got:?}"),
        )?;
        let hr = (rvt.set_value)(rv, 80.0);
        let got = take_recorded();
        check(
            hr == S_OK && got == [mid.clone(), wheel(0.0, 40.0)],
            &format!("SetValue(80) wheels it to the middle: {got:?}"),
        )?;
        let hr = (rvt.set_value)(rv, 40.0);
        check(
            hr == S_OK && take_recorded().is_empty(),
            "SetValue where it is already moves nothing",
        )?;
        let past = (rvt.set_value)(rv, 161.0);
        let nan = (rvt.set_value)(rv, f64::NAN);
        check(
            past == E_INVALIDARG && nan == E_INVALIDARG && take_recorded().is_empty(),
            "SetValue past the end (or NaN) is refused",
        )?;
        release_through(rv);
        release_through(bar);

        // The list itself: a Pane with the Scroll pattern, at a quarter.
        let pane = found(
            find_through(frag, UIA_PaneControlTypeId, ""),
            "Pane (the list)",
        )?;
        let sc = found(pattern_through(pane, UIA_ScrollPatternId), "Scroll pattern")?;
        let vp = r8_through(pane, logic::SCROLL_VERTICAL_PERCENT);
        let range = pattern_through(pane, UIA_RangeValuePatternId);
        check(
            vp == 25.0 && range.is_null(),
            &format!("the list is a Pane scrolled {vp}% (its bar's 40 of 160), no RangeValue"),
        )?;
        release_through(sc);
        release_through(pane);

        // The strip's bar: sideways, SetValue wheels sideways.
        let chips = found(
            find_through(frag, UIA_PaneControlTypeId, "Chips"),
            "Pane \"Chips\"",
        )?;
        let hbar = found(
            find_through(chips, UIA_ScrollBarControlTypeId, ""),
            "ScrollBar in the strip",
        )?;
        let orientation = int_through(hbar, UIA_OrientationPropertyId);
        let rv = found(pattern_through(hbar, UIA_RangeValuePatternId), "RangeValue")?;
        let hr = (vt::<RangeVtbl>(rv).set_value)(rv, 300.0);
        let got = take_recorded();
        check(
            orientation == ORIENTATION_HORIZONTAL
                && hr == S_OK
                && got.last() == Some(&wheel(300.0, 0.0)),
            &format!(
                "the strip's bar is horizontal ({orientation}); SetValue(300) wheels sideways: {got:?}"
            ),
        )?;
        release_through(rv);
        release_through(hbar);
        release_through(chips);
        release_through(frag);
    }

    // What a swap raises when the list scrolls to the end: its Scroll
    // percent, and its bar's RangeValue.
    let mut after = root.clone();
    let end = at(160.0, 160.0, false);
    after.children[0].scroll = Some(end);
    if let Some(b) = after.children[0].children.last_mut() {
        b.scroll_bar = Some(end);
    }
    let planned = logic::events(&root, &after);
    let bar_event = planned.iter().any(|e| {
        matches!(e, logic::UiaEvent::Property { path, property, new, .. }
            if path == &[0, 9]
                && *property == logic::RANGE_VALUE_VALUE
                && *new == logic::Val::R8(160.0))
    });
    check(
        planned.len() == 2 && bar_event,
        &format!("a scroll to the end plans the Scroll percent and the bar's Value: {planned:?}"),
    )?;
    if tree.in_use() {
        return Err("UIA scroll bars: a pattern kept a reference".into());
    }
    println!("UIA scroll bars: all checks passed");
    Ok(())
}
