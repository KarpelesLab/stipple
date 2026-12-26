//! Hand-written **UI Automation** provider — no `windows`/`uiautomation` crate,
//! just COM objects (`IRawElementProviderFragment` + `…FragmentRoot`) we build by
//! hand: each is a struct whose first field is a vtable pointer, matching the
//! "talk to the OS directly" approach of the other backends. Windows-only.
//!
//! UIA is how Windows exposes accessibility. Because Stipple self-draws every
//! control, the window is one opaque `HWND`, so we vend a *tree* of providers —
//! one per [`A11yNode`](crate::platform::access::A11yNode) — that answer UIA property
//! queries (name, control type, bounds) and navigation (parent / sibling /
//! child). The window plugs the root in via `WM_GETOBJECT` →
//! `UiaReturnRawElementProvider`. This is the Windows half of the cross-platform
//! a11y bridge (AT-SPI is Linux, `NSAccessibility` is macOS).
//!
//! **Ownership:** a [`UiaTree`] owns every provider in a `Vec<Provider>`;
//! the providers reference each other by raw pointer (a tree, no cycles to
//! refcount). COM `AddRef`/`Release` adjust each node's count but never free —
//! the `UiaTree` is the sole owner. The window keeps a replaced tree for as
//! long as a client still holds one of its nodes ([`UiaTree::in_use`]), so a
//! client calling an element it got earlier never reaches freed memory.
//! A focus move is signalled to live clients ([`raise_focus_changed`], which
//! screen readers follow), and so is every other change a tree swap brings
//! (`events`): property changes, structure changes where children came or
//! went, a newly selected item, and a notification for each new toast.
//!
//! **Patterns.** Besides Invoke, each provider has an interface (and a
//! vtable) per control pattern, handed out by `GetPatternProvider` where its
//! node has it (`uia_logic::patterns`): Value on fields (a field whose text
//! the tree carries is named by its caption and valued by its text), Toggle
//! on checkboxes and switches, Selection on lists, trees, tables and tab
//! bars, SelectionItem on their items and on radio buttons, ExpandCollapse on
//! what expands and on selects, Scroll on scroll containers (a plain one is a
//! Pane), ScrollItem on whatever a scroll container holds, and Text (with
//! ranges) on fields and labels (`patterns`, `text`). They read their node
//! from the tree the providers were built from, and act through the events a
//! click, typed text or a wheel would deliver, queued for the window.
//!
//! **In a window** ([`UiaTree::build_hosted`]) the root names the window's own
//! provider as its host (`UiaHostProviderFromHwnd`), bounds are screen pixels
//! (the node's logical bounds scaled by the window's DPI and offset by its
//! client origin, worked out when asked, so a moved window reads true), hit
//! testing finds the deepest node under a point, and buttons (and the other
//! activatable roles) have the Invoke pattern, which clicks the middle of the
//! node (a posted `WM_LBUTTONDOWN`/`UP`), as VoiceOver's activation does on
//! iOS. CI walks a running window from another process with the
//! `System.Windows.Automation` client (see `docs/accessibility.md`).

#![allow(unsafe_code, non_snake_case, non_upper_case_globals)]
// Hidden from the docs (public only for the harness examples): its notes
// link the private items they describe.
#![allow(rustdoc::private_intra_doc_links)]

use crate::platform::access::{A11yCell, A11yNode, A11yRole, A11yTable};
use crate::platform::uia_logic::{self as logic, Patterns};
use core::ffi::c_void;

mod events;
mod grid;
mod patterns;
mod relations;
mod scroll_bar;
mod text;

pub(crate) use events::{plan_events, raise_planned};
pub use patterns::selftest_patterns;
pub use relations::{selftest_positions, selftest_relations};
pub use scroll_bar::selftest_scroll_bars;

type Hresult = i32;
const S_OK: Hresult = 0;

// UIA constants.
// (uiautomationcore.h: ClientSideProvider = 0x1, ServerSideProvider = 0x2,
// UseComThreading = 0x20.) A provider served from the app's own window is
// server-side; with COM threading, UIA calls it on the window's (STA)
// thread, which the tree isn't safe to be read from anywhere else.
const ProviderOptions_ServerSideProvider: i32 = 0x2;
const ProviderOptions_UseComThreading: i32 = 0x20;
const UIA_InvokePatternId: i32 = 10000;
const UIA_SelectionPatternId: i32 = 10001;
const UIA_ValuePatternId: i32 = 10002;
const UIA_ScrollPatternId: i32 = 10004;
const UIA_ExpandCollapsePatternId: i32 = 10005;
const UIA_SelectionItemPatternId: i32 = 10010;
const UIA_TextPatternId: i32 = 10014;
const UIA_TogglePatternId: i32 = 10015;
const UIA_ScrollItemPatternId: i32 = 10017;
const UIA_IsPasswordPropertyId: i32 = 30019;
const UIA_IsExpandCollapsePatternAvailablePropertyId: i32 = 30028;
const UIA_IsScrollPatternAvailablePropertyId: i32 = 30034;
const UIA_IsScrollItemPatternAvailablePropertyId: i32 = 30035;
const UIA_IsSelectionItemPatternAvailablePropertyId: i32 = 30036;
const UIA_IsSelectionPatternAvailablePropertyId: i32 = 30037;
const UIA_IsTextPatternAvailablePropertyId: i32 = 30040;
const UIA_IsTogglePatternAvailablePropertyId: i32 = 30041;
const UIA_IsValuePatternAvailablePropertyId: i32 = 30043;
const UIA_ValueIsReadOnlyPropertyId: i32 = 30046;
const UIA_ScrollHorizontalViewSizePropertyId: i32 = 30054;
const UIA_ScrollVerticalViewSizePropertyId: i32 = 30056;
const UIA_ScrollHorizontallyScrollablePropertyId: i32 = 30057;
const UIA_ScrollVerticallyScrollablePropertyId: i32 = 30058;
const UIA_SelectionCanSelectMultiplePropertyId: i32 = 30060;
const UIA_SelectionIsSelectionRequiredPropertyId: i32 = 30061;
const UIA_AutomationFocusChangedEventId: i32 = 20005;
const UIA_HasKeyboardFocusPropertyId: i32 = 30008;
const UIA_IsKeyboardFocusablePropertyId: i32 = 30009;
const UIA_IsEnabledPropertyId: i32 = 30010;
const UIA_IsInvokePatternAvailablePropertyId: i32 = 30031;
const E_FAIL: Hresult = 0x8000_4005_u32 as i32;
const E_NOINTERFACE: Hresult = 0x8000_4002_u32 as i32;
const E_POINTER: Hresult = 0x8000_4003_u32 as i32;
const E_INVALIDARG: Hresult = 0x8007_0057_u32 as i32;
/// `UIA_E_INVALIDOPERATION`: the call doesn't apply to this element now.
const UIA_E_INVALIDOPERATION: Hresult = 0x8013_1509_u32 as i32;
/// `UIA_E_ELEMENTNOTAVAILABLE`: the element's node is gone (what a client
/// holding an element from an earlier tree gets for an action on it).
const UIA_E_ELEMENTNOTAVAILABLE: Hresult = 0x8004_0201_u32 as i32;
const UIA_ControlTypePropertyId: i32 = 30003;
const UIA_NamePropertyId: i32 = 30005;
// What Narrator and NVDA read after an edit control's name and value: an
// empty field's placeholder (Chromium and WinUI put `placeholder` here too).
const UIA_HelpTextPropertyId: i32 = 30013;

// Control-type ids (one per role).
const UIA_ButtonControlTypeId: i32 = 50000;
const UIA_CheckBoxControlTypeId: i32 = 50002;
const UIA_ComboBoxControlTypeId: i32 = 50003;
const UIA_SpinnerControlTypeId: i32 = 50016;
const UIA_SliderControlTypeId: i32 = 50015;
const UIA_ProgressBarControlTypeId: i32 = 50012;
const UIA_ToolBarControlTypeId: i32 = 50021;
const UIA_PaneControlTypeId: i32 = 50033;
const UIA_SeparatorControlTypeId: i32 = 50038;
const UIA_RadioButtonControlTypeId: i32 = 50013;
const UIA_EditControlTypeId: i32 = 50004;
const UIA_TextControlTypeId: i32 = 50020;
const UIA_GroupControlTypeId: i32 = 50026;
const UIA_WindowControlTypeId: i32 = 50032;
const UIA_ListItemControlTypeId: i32 = 50007;
const UIA_ListControlTypeId: i32 = 50008;
const UIA_TreeControlTypeId: i32 = 50023;
const UIA_TreeItemControlTypeId: i32 = 50024;
const UIA_DataGridControlTypeId: i32 = 50028;
const UIA_DataItemControlTypeId: i32 = 50029;
const UIA_HeaderItemControlTypeId: i32 = 50035;
const UIA_CustomControlTypeId: i32 = 50025;
const UIA_MenuControlTypeId: i32 = 50009;
const UIA_MenuBarControlTypeId: i32 = 50010;
const UIA_MenuItemControlTypeId: i32 = 50011;
const UIA_TabControlTypeId: i32 = 50018;
const UIA_TabItemControlTypeId: i32 = 50019;

// NavigateDirection.
const NavigateDirection_Parent: i32 = 0;
const NavigateDirection_NextSibling: i32 = 1;
const NavigateDirection_PreviousSibling: i32 = 2;
const NavigateDirection_FirstChild: i32 = 3;
const NavigateDirection_LastChild: i32 = 4;

/// A COM interface id.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);

const IID_IUnknown: Guid = Guid(0, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_IRawElementProviderSimple: Guid = Guid(
    0xd6dd_68d1,
    0x86fd,
    0x4332,
    [0x86, 0x66, 0x9a, 0xbe, 0xde, 0xa2, 0xd2, 0x4c],
);
const IID_IRawElementProviderFragment: Guid = Guid(
    0xf706_3da8,
    0x8359,
    0x439c,
    [0x92, 0x97, 0xbb, 0xc5, 0x29, 0x9a, 0x7d, 0x87],
);
const IID_IRawElementProviderFragmentRoot: Guid = Guid(
    0x620c_e2a5,
    0xab8f,
    0x40a9,
    [0x86, 0xcb, 0xde, 0x3c, 0x75, 0x59, 0x9b, 0x58],
);
const IID_IRawElementProviderHwndOverride: Guid = Guid(
    0x1d5d_f27c,
    0x8947,
    0x4425,
    [0xb8, 0xd9, 0x79, 0x78, 0x7b, 0xb4, 0x60, 0xb8],
);
const IID_IInvokeProvider: Guid = Guid(
    0x54fc_b24b,
    0xe18e,
    0x47a2,
    [0xb4, 0xd3, 0xec, 0xcb, 0xe7, 0x75, 0x99, 0xa2],
);

// VARIANT types.
const VT_EMPTY: u16 = 0;
const VT_I4: u16 = 3;
const VT_R8: u16 = 5;
const VT_UNKNOWN: u16 = 13;
const VT_BSTR: u16 = 8;
const VT_BOOL: u16 = 11;
/// `VARIANT_TRUE` (a `VARIANT_BOOL` of -1).
const VARIANT_TRUE: u64 = 0xFFFF;

const WM_MOUSEMOVE: u32 = 0x0200;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;
const MK_LBUTTON: usize = 0x0001;

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn ClientToScreen(hwnd: *mut c_void, point: *mut Point) -> i32;
    fn GetDpiForWindow(hwnd: *mut c_void) -> u32;
    fn PostMessageW(hwnd: *mut c_void, msg: u32, wp: usize, lp: isize) -> i32;
}

#[link(name = "uiautomationcore")]
unsafe extern "system" {
    fn UiaHostProviderFromHwnd(hwnd: *mut c_void, provider: *mut *mut c_void) -> Hresult;
    fn UiaRaiseAutomationEvent(provider: *mut c_void, id: i32) -> Hresult;
    fn UiaClientsAreListening() -> i32;
}

#[link(name = "oleaut32")]
unsafe extern "system" {
    fn SysAllocString(psz: *const u16) -> *mut u16;
    fn SysFreeString(bstr: *mut u16);
    fn SafeArrayCreateVector(vt: u16, l_lbound: i32, c_elements: u32) -> *mut c_void;
    fn SafeArrayPutElement(psa: *mut c_void, rg_indices: *const i32, pv: *const c_void) -> Hresult;
    fn SafeArrayGetElement(psa: *mut c_void, rg_indices: *const i32, pv: *mut c_void) -> Hresult;
    fn SafeArrayGetUBound(psa: *mut c_void, dim: u32, upper: *mut i32) -> Hresult;
    fn SafeArrayDestroy(psa: *mut c_void) -> Hresult;
}

/// A `VARIANT` (x64 layout: 8-byte header, then a 16-byte value union). We only
/// ever store a VT_I4 or VT_BSTR, both of which fit in the first 8 value bytes.
#[repr(C)]
#[derive(Clone, Copy)]
struct Variant {
    vt: u16,
    r1: u16,
    r2: u16,
    r3: u16,
    val: u64,
    pad: u64,
}

impl Variant {
    fn empty() -> Variant {
        Variant {
            vt: VT_EMPTY,
            r1: 0,
            r2: 0,
            r3: 0,
            val: 0,
            pad: 0,
        }
    }
}

/// `UiaRect` — the bounding rectangle UIA reports: screen pixels for a tree
/// in a window, the node's logical bounds otherwise.
#[repr(C)]
#[derive(Clone, Copy)]
struct UiaRect {
    left: f64,
    top: f64,
    width: f64,
    height: f64,
}

/// `IRawElementProviderSimple`'s vtable: `IUnknown`, then its four methods.
/// The provider's own pointer is this interface. `…Fragment` and
/// `…FragmentRoot` each derive from `IUnknown` alone (not from `…Simple`), so
/// they are separate interfaces with vtables of their own, reached through
/// `QueryInterface`. Method order must match the COM declarations exactly.
#[repr(C)]
struct ProviderVtbl {
    // IUnknown
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    // IRawElementProviderSimple
    get_provider_options: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hresult,
    get_pattern_provider: unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> Hresult,
    get_property_value: unsafe extern "system" fn(*mut c_void, i32, *mut Variant) -> Hresult,
    get_host_raw_element_provider:
        unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult,
}

/// `IRawElementProviderFragment`'s vtable: `IUnknown`, then its six methods.
#[repr(C)]
struct FragmentVtbl {
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    navigate: unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> Hresult,
    get_runtime_id: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult,
    get_bounding_rectangle: unsafe extern "system" fn(*mut c_void, *mut UiaRect) -> Hresult,
    get_embedded_fragment_roots:
        unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult,
    set_focus: unsafe extern "system" fn(*mut c_void) -> Hresult,
    get_fragment_root: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult,
}

/// `IRawElementProviderFragmentRoot`'s vtable: `IUnknown`, then its two
/// methods.
#[repr(C)]
struct RootVtbl {
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    element_provider_from_point:
        unsafe extern "system" fn(*mut c_void, f64, f64, *mut *mut c_void) -> Hresult,
    get_focus: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult,
}

/// `IRawElementProviderHwndOverride`'s vtable: `IUnknown`, then
/// `GetOverrideProviderForHwnd`.
#[repr(C)]
struct HwndOverrideVtbl {
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_override_provider_for_hwnd:
        unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> Hresult,
}

/// `IInvokeProvider`'s vtable: `IUnknown`, then `Invoke`.
#[repr(C)]
struct InvokeVtbl {
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    invoke: unsafe extern "system" fn(*mut c_void) -> Hresult,
}

/// One provider node. The vtable pointer is first, so the object pointer *is* the
/// interface pointer; the Invoke pattern's interface is the second field.
/// Navigation links are raw pointers into the owning [`UiaTree`]'s buffer
/// (stable heap addresses).
#[repr(C)]
struct Provider {
    vtable: *const ProviderVtbl,
    /// The `IRawElementProviderFragment` interface pointer is this field's
    /// address.
    fragment_vtable: *const FragmentVtbl,
    /// The `IRawElementProviderFragmentRoot` interface pointer is this
    /// field's address (answered by the root only).
    root_vtable: *const RootVtbl,
    /// The `IRawElementProviderHwndOverride` interface pointer is this
    /// field's address (answered by a window's root only).
    hwnd_override_vtable: *const HwndOverrideVtbl,
    /// The `IInvokeProvider` interface pointer is this field's address.
    invoke_vtable: *const InvokeVtbl,
    // The other patterns' interface pointers, each its field's address (see
    // `patterns` and `text`).
    value_vtable: *const patterns::ValueVtbl,
    toggle_vtable: *const patterns::ToggleVtbl,
    selection_vtable: *const patterns::SelectionVtbl,
    selection_item_vtable: *const patterns::SelectionItemVtbl,
    expand_vtable: *const patterns::ExpandVtbl,
    scroll_vtable: *const patterns::ScrollVtbl,
    scroll_item_vtable: *const patterns::ScrollItemVtbl,
    range_vtable: *const scroll_bar::RangeVtbl,
    text_vtable: *const text::TextVtbl,
    range_value_vtable: *const grid::RangeValueVtbl,
    grid_vtable: *const grid::GridVtbl,
    grid_item_vtable: *const grid::GridItemVtbl,
    table_vtable: *const grid::TableVtbl,
    table_item_vtable: *const grid::TableItemVtbl,
    refcount: u32,
    /// UTF-16 (NUL-terminated) accessible name, for `SysAllocString`.
    name: Vec<u16>,
    /// UTF-16 (NUL-terminated) `HelpText`, the node's
    /// [`hint`](A11yNode::hint); `None` when it has none.
    help_text: Option<Vec<u16>>,
    control_type: i32,
    /// Who its node is (see `access::identity`): its runtime id, the same
    /// for the node's provider in every tree while the node lives, and what
    /// an action on it acts on in the window's current tree.
    identity: u64,
    /// Logical `(x, y, width, height)` in the window's client area.
    bounds: (f64, f64, f64, f64),
    /// The window the tree is in, or null (a tree outside any window).
    hwnd: *mut c_void,
    /// Whether it has the Invoke pattern.
    invokable: bool,
    /// Whether it can take keyboard focus.
    focusable: bool,
    focused: bool,
    parent: *mut Provider,
    children: Vec<*mut Provider>,
    index_in_parent: usize,
    root: *mut Provider,
    /// The node's place in the tree (child indices from the root).
    path: Vec<usize>,
    /// The control patterns it has.
    patterns: Patterns,
    /// Whether a scroll container holds it (the ScrollItem pattern).
    scroll_item: bool,
    /// The tree the providers were built from (the root's; `None` on the
    /// others), which the patterns read their node's state from.
    source: Option<Box<A11yNode>>,
}

/// `p`'s node as it is now: its provider's in the window's current tree
/// (see [`current`]); `None` once it is gone.
///
/// # Safety
/// `p` is a provider of a live tree.
unsafe fn node_of<'a>(p: *const Provider) -> Option<&'a A11yNode> {
    unsafe {
        let q = current(p)?;
        (*(*q).root).source.as_deref()?.at_path(&(*q).path)
    }
}

/// The provider of `p`'s node in the window's current tree, which a read
/// on `p` answers from: `p` while its tree is the current one, else the
/// provider of its node's identity there (see `logic::current_path`). A
/// client holding `p` across a change (a row inserted above it, a menu
/// opening, which puts the window's content a level down) reads the node
/// as it is now, not as the tree `p` was built from had it; `None` once
/// the node is gone, and the read fails with `UIA_E_ELEMENTNOTAVAILABLE`
/// rather than answering from the node now in its place.
///
/// # Safety
/// `p` is a provider of a tree that is still alive.
unsafe fn current(p: *const Provider) -> Option<*mut Provider> {
    unsafe {
        let own = (*p).root;
        let live = live_root(own);
        if live == own {
            return Some(p as *mut Provider);
        }
        let path = logic::current_path((*live).source.as_deref()?, (*p).identity)?;
        let q = grid::provider_under(live, &path);
        (!q.is_null()).then_some(q)
    }
}

/// What a read on `p` with no answer fails with: `UIA_E_ELEMENTNOTAVAILABLE`
/// once its node is gone, else `E_FAIL` (the node has no such state).
///
/// # Safety
/// `p` is a provider of a tree that is still alive.
unsafe fn missing(p: *const Provider) -> Hresult {
    match unsafe { current(p) } {
        Some(_) => E_FAIL,
        None => UIA_E_ELEMENTNOTAVAILABLE,
    }
}

/// The window's current tree (the one handed over last, which a client
/// holding a provider of an earlier one doesn't see) and the path of `p`'s
/// node in it, found by its identity: what an action on `p` acts on,
/// wherever its node is now (rows may have come in above it since the
/// client read it). `None` when the node is gone: the action fails
/// (`UIA_E_ELEMENTNOTAVAILABLE`) rather than reaching the node now in its
/// place.
///
/// # Safety
/// `p` is a provider of a tree that is still alive.
unsafe fn live_node<'a>(p: *const Provider) -> Option<(&'a A11yNode, Vec<usize>)> {
    unsafe {
        let root = live_root((*p).root);
        let tree = (*root).source.as_deref()?;
        let path = tree.path_of((*p).identity)?;
        Some((tree, path))
    }
}

fn control_type(role: A11yRole) -> i32 {
    match role {
        A11yRole::Window => UIA_WindowControlTypeId,
        A11yRole::Group => UIA_GroupControlTypeId,
        A11yRole::Button => UIA_ButtonControlTypeId,
        A11yRole::TextField => UIA_EditControlTypeId,
        A11yRole::Text => UIA_TextControlTypeId,
        A11yRole::List => UIA_ListControlTypeId,
        A11yRole::ListItem => UIA_ListItemControlTypeId,
        A11yRole::Table => UIA_DataGridControlTypeId,
        A11yRole::Row => UIA_DataItemControlTypeId,
        // A grid cell is exposed as text inside its data item (one holding
        // controls as a custom element, see `UiaTree::build_in`).
        A11yRole::Cell => UIA_TextControlTypeId,
        A11yRole::ColumnHeader => UIA_HeaderItemControlTypeId,
        A11yRole::Tree => UIA_TreeControlTypeId,
        A11yRole::TreeItem => UIA_TreeItemControlTypeId,
        A11yRole::MenuBar => UIA_MenuBarControlTypeId,
        A11yRole::Menu => UIA_MenuControlTypeId,
        A11yRole::MenuItem => UIA_MenuItemControlTypeId,
        A11yRole::ComboBox => UIA_ComboBoxControlTypeId,
        // UIA has no switch: a checkbox toggles the same way (WinUI's
        // ToggleSwitch reports a button with the Toggle pattern).
        A11yRole::CheckBox | A11yRole::Switch => UIA_CheckBoxControlTypeId,
        A11yRole::RadioButton => UIA_RadioButtonControlTypeId,
        A11yRole::SpinButton => UIA_SpinnerControlTypeId,
        A11yRole::Slider => UIA_SliderControlTypeId,
        A11yRole::ProgressBar => UIA_ProgressBarControlTypeId,
        A11yRole::Toolbar => UIA_ToolBarControlTypeId,
        A11yRole::Separator => UIA_SeparatorControlTypeId,
        A11yRole::Splitter | A11yRole::Alert => UIA_GroupControlTypeId,
        A11yRole::TabList => UIA_TabControlTypeId,
        A11yRole::Tab => UIA_TabItemControlTypeId,
        // UIA marks a password edit with `IsPassword`, not a control type.
        A11yRole::PasswordField => UIA_EditControlTypeId,
        A11yRole::Dialog => UIA_WindowControlTypeId,
        A11yRole::ScrollBar => scroll_bar::UIA_ScrollBarControlTypeId,
    }
}

/// The roles UIA can activate through the Invoke pattern.
fn invokable(role: A11yRole) -> bool {
    use A11yRole::*;
    matches!(
        role,
        Button | MenuItem | ComboBox | CheckBox | RadioButton | Switch | Tab | ColumnHeader
    )
}

/// The roles that take keyboard focus.
fn focusable(role: A11yRole) -> bool {
    use A11yRole::*;
    invokable(role)
        || matches!(
            role,
            TextField | PasswordField | SpinButton | ListItem | TreeItem | Row | Splitter | Slider
        )
}

/// The provider a `…Fragment` interface pointer belongs to.
unsafe fn fragment_owner(this: *mut c_void) -> *mut Provider {
    unsafe {
        (this as *mut u8).sub(core::mem::offset_of!(Provider, fragment_vtable)) as *mut Provider
    }
}

/// The provider a `…FragmentRoot` interface pointer belongs to.
unsafe fn root_owner(this: *mut c_void) -> *mut Provider {
    unsafe { (this as *mut u8).sub(core::mem::offset_of!(Provider, root_vtable)) as *mut Provider }
}

/// `p`'s `IRawElementProviderFragment` interface.
unsafe fn fragment_of(p: *mut Provider) -> *mut c_void {
    unsafe { &raw mut (*p).fragment_vtable as *mut c_void }
}

/// `p`'s `IRawElementProviderFragmentRoot` interface.
unsafe fn root_of(p: *mut Provider) -> *mut c_void {
    unsafe { &raw mut (*p).root_vtable as *mut c_void }
}

/// `QueryInterface` for any of a provider's interfaces, given the provider:
/// `IUnknown` and `…Simple` are the provider pointer itself, `…Fragment` and
/// (on the root) `…FragmentRoot` their own fields. Every other interface is
/// refused: UIA and COM probe for many (IMarshal,
/// IRawElementProviderHwndOverride, …AdviseEvents, …Simple2, IAccessible, …)
/// and call their methods through whatever comes back.
unsafe fn query(p: *mut Provider, iid: *const Guid, ppv: *mut *mut c_void) -> Hresult {
    unsafe {
        if ppv.is_null() {
            return E_POINTER;
        }
        *ppv = core::ptr::null_mut();
        if iid.is_null() {
            return E_NOINTERFACE;
        }
        let out = match *iid {
            IID_IUnknown | IID_IRawElementProviderSimple => p as *mut c_void,
            IID_IRawElementProviderFragment => fragment_of(p),
            IID_IRawElementProviderFragmentRoot if (*p).parent.is_null() => root_of(p),
            IID_IRawElementProviderHwndOverride if is_hosted_root(p) => {
                &raw mut (*p).hwnd_override_vtable as *mut c_void
            }
            _ => return E_NOINTERFACE,
        };
        add_ref(p as *mut c_void);
        *ppv = out;
    }
    S_OK
}

unsafe extern "system" fn qi(
    this: *mut c_void,
    iid: *const Guid,
    ppv: *mut *mut c_void,
) -> Hresult {
    unsafe { query(this as *mut Provider, iid, ppv) }
}

unsafe extern "system" fn fragment_qi(
    this: *mut c_void,
    iid: *const Guid,
    ppv: *mut *mut c_void,
) -> Hresult {
    unsafe { query(fragment_owner(this), iid, ppv) }
}

unsafe extern "system" fn fragment_add_ref(this: *mut c_void) -> u32 {
    unsafe { add_ref(fragment_owner(this) as *mut c_void) }
}

unsafe extern "system" fn fragment_release(this: *mut c_void) -> u32 {
    unsafe { release(fragment_owner(this) as *mut c_void) }
}

unsafe extern "system" fn root_qi(
    this: *mut c_void,
    iid: *const Guid,
    ppv: *mut *mut c_void,
) -> Hresult {
    unsafe { query(root_owner(this), iid, ppv) }
}

unsafe extern "system" fn root_add_ref(this: *mut c_void) -> u32 {
    unsafe { add_ref(root_owner(this) as *mut c_void) }
}

unsafe extern "system" fn root_release(this: *mut c_void) -> u32 {
    unsafe { release(root_owner(this) as *mut c_void) }
}

/// The provider an `IRawElementProviderHwndOverride` pointer belongs to.
unsafe fn override_owner(this: *mut c_void) -> *mut Provider {
    unsafe {
        (this as *mut u8).sub(core::mem::offset_of!(Provider, hwnd_override_vtable))
            as *mut Provider
    }
}

unsafe extern "system" fn override_qi(
    this: *mut c_void,
    iid: *const Guid,
    ppv: *mut *mut c_void,
) -> Hresult {
    unsafe { query(override_owner(this), iid, ppv) }
}

unsafe extern "system" fn override_add_ref(this: *mut c_void) -> u32 {
    unsafe { add_ref(override_owner(this) as *mut c_void) }
}

unsafe extern "system" fn override_release(this: *mut c_void) -> u32 {
    unsafe { release(override_owner(this) as *mut c_void) }
}

/// The child window a live OS control is shown in, for the node `p` it
/// stands for (`A11yNode::native_view`), if it is shown now.
unsafe fn native_child(p: *const Provider) -> *mut c_void {
    unsafe {
        let hwnd = (*p).hwnd;
        if hwnd.is_null() || (*p).parent.is_null() {
            return core::ptr::null_mut();
        }
        node_of(p)
            .and_then(|n| n.native_view)
            .and_then(|id| crate::platform::native::os_views::handle_of(hwnd, id))
            .unwrap_or(core::ptr::null_mut())
    }
}

/// The node of the tree under `p` that the live control in child window
/// `child` stands for.
unsafe fn find_native(p: *mut Provider, child: *mut c_void) -> *mut Provider {
    unsafe {
        if native_child(p) == child {
            return p;
        }
        let children: &[*mut Provider] = &(*p).children;
        for &c in children {
            let f = find_native(c, child);
            if !f.is_null() {
                return f;
            }
        }
        core::ptr::null_mut()
    }
}

/// `GetOverrideProviderForHwnd`: a live OS control's child window is the
/// node it stands for, where that node is in the tree. UIA would otherwise
/// list each child window by itself, ahead of the app's tree, read through
/// whatever proxy its class has (the .NET client's reads a pane, with no
/// Invoke), and a screen reader walking the tree couldn't get from those to
/// the rest of the window. The node stays a plain fragment (no host
/// provider of its own): hosting it by the child window made UIA walk the
/// child windows as siblings again from there, and the .NET client's
/// walk of the window never ended.
unsafe extern "system" fn get_override_provider_for_hwnd(
    this: *mut c_void,
    child: *mut c_void,
    ret: *mut *mut c_void,
) -> Hresult {
    unsafe {
        if ret.is_null() {
            return E_POINTER;
        }
        let root = live_root((*override_owner(this)).root);
        let found = if child.is_null() {
            core::ptr::null_mut()
        } else {
            find_native(root, child)
        };
        yield_provider(found, |p| p as *mut c_void, ret);
    }
    S_OK
}

static HWND_OVERRIDE_VTBL: HwndOverrideVtbl = HwndOverrideVtbl {
    query_interface: override_qi,
    add_ref: override_add_ref,
    release: override_release,
    get_override_provider_for_hwnd,
};

unsafe extern "system" fn add_ref(this: *mut c_void) -> u32 {
    unsafe {
        let p = this as *mut Provider;
        (*p).refcount += 1;
        (*p).refcount
    }
}

unsafe extern "system" fn release(this: *mut c_void) -> u32 {
    // The owning `UiaTree` frees the node; Release only decrements (never drops),
    // so an over-release by a client can't dangle a still-linked sibling.
    unsafe {
        let p = this as *mut Provider;
        if (*p).refcount > 0 {
            (*p).refcount -= 1;
        }
        (*p).refcount
    }
}

unsafe extern "system" fn get_provider_options(_this: *mut c_void, opts: *mut i32) -> Hresult {
    unsafe {
        *opts = ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading;
    }
    S_OK
}

unsafe extern "system" fn get_pattern_provider(
    this: *mut c_void,
    pattern: i32,
    ret: *mut *mut c_void,
) -> Hresult {
    unsafe {
        let p = this as *mut Provider;
        // Which patterns it has now (its own interfaces answer from its
        // node where it is now too).
        let Some(q) = current(p) else {
            *ret = core::ptr::null_mut();
            return UIA_E_ELEMENTNOTAVAILABLE;
        };
        let has = (*q).patterns;
        let iface: *mut c_void = match pattern {
            UIA_InvokePatternId if (*q).invokable && !(*q).hwnd.is_null() => {
                &raw mut (*p).invoke_vtable as *mut c_void
            }
            UIA_ValuePatternId if has.value => &raw mut (*p).value_vtable as *mut c_void,
            UIA_TogglePatternId if has.toggle => &raw mut (*p).toggle_vtable as *mut c_void,
            UIA_SelectionPatternId if has.selection => {
                &raw mut (*p).selection_vtable as *mut c_void
            }
            UIA_SelectionItemPatternId if has.selection_item => {
                &raw mut (*p).selection_item_vtable as *mut c_void
            }
            UIA_ExpandCollapsePatternId if has.expand_collapse => {
                &raw mut (*p).expand_vtable as *mut c_void
            }
            UIA_ScrollPatternId if has.scroll => &raw mut (*p).scroll_vtable as *mut c_void,
            UIA_ScrollItemPatternId if (*q).scroll_item => {
                &raw mut (*p).scroll_item_vtable as *mut c_void
            }
            UIA_TextPatternId if has.text => &raw mut (*p).text_vtable as *mut c_void,
            scroll_bar::UIA_RangeValuePatternId
                if node_of(q).is_some_and(|n| n.scroll_bar.is_some()) =>
            {
                &raw mut (*p).range_vtable as *mut c_void
            }
            grid::UIA_RangeValuePatternId if has.range_value => {
                &raw mut (*p).range_value_vtable as *mut c_void
            }
            grid::UIA_GridPatternId if has.grid => &raw mut (*p).grid_vtable as *mut c_void,
            grid::UIA_TablePatternId if has.grid => &raw mut (*p).table_vtable as *mut c_void,
            grid::UIA_GridItemPatternId if has.grid_item => {
                &raw mut (*p).grid_item_vtable as *mut c_void
            }
            grid::UIA_TableItemPatternId if has.grid_item => {
                &raw mut (*p).table_item_vtable as *mut c_void
            }
            _ => core::ptr::null_mut(),
        };
        if !iface.is_null() {
            add_ref(this);
        }
        *ret = iface;
    }
    S_OK
}

/// The provider an `IInvokeProvider` pointer belongs to.
unsafe fn invoke_owner(this: *mut c_void) -> *mut Provider {
    unsafe {
        (this as *mut u8).sub(core::mem::offset_of!(Provider, invoke_vtable)) as *mut Provider
    }
}

unsafe extern "system" fn invoke_qi(
    this: *mut c_void,
    iid: *const Guid,
    ppv: *mut *mut c_void,
) -> Hresult {
    // IUnknown and IInvokeProvider answer with this interface; anything else
    // is refused, as the provider does.
    unsafe {
        if ppv.is_null() {
            return E_POINTER;
        }
        let id = if iid.is_null() { None } else { Some(*iid) };
        if !matches!(id, Some(IID_IUnknown | IID_IInvokeProvider)) {
            *ppv = core::ptr::null_mut();
            return E_NOINTERFACE;
        }
        *ppv = this;
        invoke_add_ref(this);
    }
    S_OK
}

unsafe extern "system" fn invoke_add_ref(this: *mut c_void) -> u32 {
    unsafe { add_ref(invoke_owner(this) as *mut c_void) }
}

unsafe extern "system" fn invoke_release(this: *mut c_void) -> u32 {
    unsafe { release(invoke_owner(this) as *mut c_void) }
}

/// `IInvokeProvider::Invoke`: click the middle of the node, through the
/// window's own mouse messages (posted, so the click lands after UIA's call
/// returns).
unsafe extern "system" fn invoke(this: *mut c_void) -> Hresult {
    unsafe {
        let p = invoke_owner(this);
        let hwnd = (*p).hwnd;
        if hwnd.is_null() {
            return E_FAIL;
        }
        // Where its node is in the window's current tree (gone: nothing to
        // press).
        let Some((tree, path)) = live_node(p) else {
            return UIA_E_ELEMENTNOTAVAILABLE;
        };
        // Scrolled out of view: the scroll that brings it back, then the
        // click where it lands (see `access::reveal`).
        if tree.scroll_into_view_events(&path).is_some()
            && let Some(events) = tree.activate_events(&path)
        {
            patterns::deliver(p, events);
            return S_OK;
        }
        let Some(node) = tree.at_path(&path) else {
            return UIA_E_ELEMENTNOTAVAILABLE;
        };
        let scale = window_scale(hwnd);
        let (x, y, w, h) = node.bounds;
        let cx = ((x + w / 2.0) * scale).round() as i32;
        let cy = ((y + h / 2.0) * scale).round() as i32;
        let lp = (((cy as u32 & 0xFFFF) << 16) | (cx as u32 & 0xFFFF)) as isize;
        PostMessageW(hwnd, WM_MOUSEMOVE, 0, lp);
        PostMessageW(hwnd, WM_LBUTTONDOWN, MK_LBUTTON, lp);
        PostMessageW(hwnd, WM_LBUTTONUP, 0, lp);
    }
    S_OK
}

static INVOKE_VTBL: InvokeVtbl = InvokeVtbl {
    query_interface: invoke_qi,
    add_ref: invoke_add_ref,
    release: invoke_release,
    invoke,
};

/// Physical pixels per logical pixel for `hwnd`'s display.
fn window_scale(hwnd: *mut c_void) -> f64 {
    match unsafe { GetDpiForWindow(hwnd) } {
        0 => 1.0,
        dpi => dpi as f64 / 96.0,
    }
}

/// `p`'s bounds as UIA reports them, where its node is now (see
/// [`current`]; its last ones once it is gone): screen pixels in a window,
/// its logical bounds otherwise.
unsafe fn screen_rect(p: *const Provider) -> UiaRect {
    unsafe {
        let p = current(p).unwrap_or(p as *mut Provider);
        let (x, y, w, h) = (*p).bounds;
        let hwnd = (*p).hwnd;
        if hwnd.is_null() {
            return UiaRect {
                left: x,
                top: y,
                width: w,
                height: h,
            };
        }
        let scale = window_scale(hwnd);
        let mut origin = Point { x: 0, y: 0 };
        ClientToScreen(hwnd, &mut origin);
        UiaRect {
            left: origin.x as f64 + x * scale,
            top: origin.y as f64 + y * scale,
            width: w * scale,
            height: h * scale,
        }
    }
}

unsafe extern "system" fn get_property_value(
    this: *mut c_void,
    property_id: i32,
    ret: *mut Variant,
) -> Hresult {
    unsafe {
        // Its node as it is now, where it is now.
        let Some(p) = current(this as *mut Provider) else {
            *ret = Variant::empty();
            return UIA_E_ELEMENTNOTAVAILABLE;
        };
        let mut v = Variant::empty();
        match property_id {
            UIA_ControlTypePropertyId => {
                v.vt = VT_I4;
                v.val = (*p).control_type as u32 as u64;
            }
            // A window's root with no name of its own says nothing, so UIA
            // asks its host, the window's own provider: the root reads as
            // the window's title ("Stipple Touch window", not "window").
            UIA_NamePropertyId if (*p).name.len() <= 1 && is_hosted_root(p) => {}
            UIA_NamePropertyId => {
                v.vt = VT_BSTR;
                v.val = SysAllocString((*p).name.as_ptr()) as u64;
            }
            UIA_HelpTextPropertyId => {
                if let Some(text) = &(*p).help_text {
                    v.vt = VT_BSTR;
                    v.val = SysAllocString(text.as_ptr()) as u64;
                }
            }
            UIA_HasKeyboardFocusPropertyId => {
                v.vt = VT_BOOL;
                v.val = if (*p).focused { VARIANT_TRUE } else { 0 };
            }
            UIA_IsKeyboardFocusablePropertyId => {
                v.vt = VT_BOOL;
                v.val = if (*p).focusable { VARIANT_TRUE } else { 0 };
            }
            UIA_IsEnabledPropertyId => {
                v.vt = VT_BOOL;
                v.val = VARIANT_TRUE;
            }
            UIA_IsPasswordPropertyId => {
                v.vt = VT_BOOL;
                v.val = if (*p).control_type == UIA_EditControlTypeId
                    && node_of(p).is_some_and(|n| n.role == A11yRole::PasswordField)
                {
                    VARIANT_TRUE
                } else {
                    0
                };
            }
            id if relations::property(p, id, &mut v) => {}
            id if patterns::property(p, id, &mut v) => {}
            id if scroll_bar::property(p, id, &mut v) => {}
            id if grid::property(p, id, &mut v) => {}
            UIA_IsInvokePatternAvailablePropertyId => {
                v.vt = VT_BOOL;
                v.val = if (*p).invokable && !(*p).hwnd.is_null() {
                    VARIANT_TRUE
                } else {
                    0
                };
            }
            _ => {} // VT_EMPTY → "property not supported"
        }
        *ret = v;
    }
    S_OK
}

/// Whether `p` is the root of a tree in a window, hosted by the window's
/// own provider.
unsafe fn is_hosted_root(p: *const Provider) -> bool {
    unsafe { (*p).parent.is_null() && !(*p).hwnd.is_null() }
}

unsafe extern "system" fn get_host_raw_element_provider(
    this: *mut c_void,
    ret: *mut *mut c_void,
) -> Hresult {
    unsafe {
        let p = this as *mut Provider;
        // The root of a tree in a window is hosted by the window's own
        // provider, which places it in the desktop's tree; the rest have none.
        if is_hosted_root(p) {
            return UiaHostProviderFromHwnd((*p).hwnd, ret);
        }
        *ret = core::ptr::null_mut();
    }
    S_OK
}

/// Set `*ret` to `target`'s interface picked by `iface` (or null),
/// `AddRef`-ing it as COM requires of an out-parameter the caller will
/// `Release`.
unsafe fn yield_provider(
    target: *mut Provider,
    iface: unsafe fn(*mut Provider) -> *mut c_void,
    ret: *mut *mut c_void,
) {
    unsafe {
        if target.is_null() {
            *ret = core::ptr::null_mut();
        } else {
            *ret = iface(target);
            add_ref(target as *mut c_void);
        }
    }
}

unsafe extern "system" fn navigate(
    this: *mut c_void,
    direction: i32,
    ret: *mut *mut c_void,
) -> Hresult {
    unsafe {
        // From its node where it is now, among the nodes around it now.
        let Some(p) = current(fragment_owner(this)) else {
            *ret = core::ptr::null_mut();
            return UIA_E_ELEMENTNOTAVAILABLE;
        };
        // A window's root answers with its current tree's children: a client
        // keeps the root it got first while the app rebuilds the tree.
        let live = if (*p).parent.is_null() {
            live_root(p)
        } else {
            p
        };
        let children: &[*mut Provider] = &(*live).children;
        let target = match direction {
            NavigateDirection_Parent => (*p).parent,
            NavigateDirection_FirstChild => {
                children.first().copied().unwrap_or(core::ptr::null_mut())
            }
            NavigateDirection_LastChild => {
                children.last().copied().unwrap_or(core::ptr::null_mut())
            }
            NavigateDirection_NextSibling => sibling(p, 1),
            NavigateDirection_PreviousSibling => sibling(p, -1),
            _ => core::ptr::null_mut(),
        };
        yield_provider(target, fragment_of, ret);
    }
    S_OK
}

/// The sibling `offset` positions from `p` among its parent's children.
unsafe fn sibling(p: *mut Provider, offset: isize) -> *mut Provider {
    unsafe {
        let parent = (*p).parent;
        if parent.is_null() {
            return core::ptr::null_mut();
        }
        let i = (*p).index_in_parent as isize + offset;
        if i < 0 {
            return core::ptr::null_mut();
        }
        let siblings: &[*mut Provider] = &(*parent).children;
        siblings
            .get(i as usize)
            .copied()
            .unwrap_or(core::ptr::null_mut())
    }
}

/// `p`'s runtime id, as `GetRuntimeId` gives it: `[UiaAppendRuntimeId,
/// high, low]`, the halves of its node's identity (UIA prepends the host's
/// runtime id, so it need only be unique within our fragment; see
/// `logic::runtime_id`); `None` for a window's root, which takes its
/// window's (UIA asks the host for it).
///
/// # Safety
/// `p` is a live provider.
unsafe fn runtime_id(p: *const Provider) -> Option<[i32; 3]> {
    if unsafe { is_hosted_root(p) } {
        return None;
    }
    Some(logic::runtime_id(unsafe { (*p).identity }))
}

unsafe extern "system" fn get_runtime_id(this: *mut c_void, ret: *mut *mut c_void) -> Hresult {
    // A SAFEARRAY<i4> of `runtime_id`.
    unsafe {
        let p = fragment_owner(this);
        // A hosted root takes its window's runtime id.
        let Some(parts) = runtime_id(p) else {
            *ret = core::ptr::null_mut();
            return S_OK;
        };
        // Its node's identity, in two halves: the same element in every
        // tree while the node lives (see `access::identity`).
        let sa = SafeArrayCreateVector(VT_I4, 0, parts.len() as u32);
        if !sa.is_null() {
            for (i, v) in parts.iter().enumerate() {
                let idx = i as i32;
                SafeArrayPutElement(sa, &idx, v as *const i32 as *const c_void);
            }
        }
        *ret = sa;
    }
    S_OK
}

unsafe extern "system" fn get_bounding_rectangle(this: *mut c_void, ret: *mut UiaRect) -> Hresult {
    unsafe {
        let p = fragment_owner(this);
        if current(p).is_none() {
            *ret = UiaRect {
                left: 0.0,
                top: 0.0,
                width: 0.0,
                height: 0.0,
            };
            return UIA_E_ELEMENTNOTAVAILABLE;
        }
        *ret = screen_rect(p);
    }
    S_OK
}

unsafe extern "system" fn get_embedded_fragment_roots(
    _this: *mut c_void,
    ret: *mut *mut c_void,
) -> Hresult {
    unsafe {
        *ret = core::ptr::null_mut(); // no nested fragment roots
    }
    S_OK
}

unsafe extern "system" fn set_focus(_this: *mut c_void) -> Hresult {
    S_OK // Stipple owns focus internally; nothing to do for UIA
}

unsafe extern "system" fn get_fragment_root(this: *mut c_void, ret: *mut *mut c_void) -> Hresult {
    unsafe {
        yield_provider((*fragment_owner(this)).root, root_of, ret);
    }
    S_OK
}

unsafe extern "system" fn element_provider_from_point(
    this: *mut c_void,
    x: f64,
    y: f64,
    ret: *mut *mut c_void,
) -> Hresult {
    // The deepest node whose bounds hold the point (screen pixels), the last
    // child first as it paints on top; the root if none does.
    unsafe fn hit(p: *mut Provider, x: f64, y: f64) -> Option<*mut Provider> {
        unsafe {
            let children: &[*mut Provider] = &(*p).children;
            for &c in children.iter().rev() {
                if let Some(found) = hit(c, x, y) {
                    return Some(found);
                }
            }
            let r = screen_rect(p);
            let inside = x >= r.left && y >= r.top && x < r.left + r.width && y < r.top + r.height;
            inside.then_some(p)
        }
    }
    unsafe {
        let root = live_root((*root_owner(this)).root);
        yield_provider(hit(root, x, y).unwrap_or(root), fragment_of, ret);
    }
    S_OK
}

unsafe extern "system" fn get_focus(this: *mut c_void, ret: *mut *mut c_void) -> Hresult {
    // Walk the fragment for the node Stipple marked focused.
    unsafe {
        let root = live_root((*root_owner(this)).root);
        yield_provider(find_focused(root), fragment_of, ret);
    }
    S_OK
}

unsafe fn find_focused(p: *mut Provider) -> *mut Provider {
    unsafe {
        if p.is_null() {
            return core::ptr::null_mut();
        }
        if (*p).focused {
            return p;
        }
        let children: &[*mut Provider] = &(*p).children;
        for &c in children {
            let f = find_focused(c);
            if !f.is_null() {
                return f;
            }
        }
        core::ptr::null_mut()
    }
}

static PROVIDER_VTBL: ProviderVtbl = ProviderVtbl {
    query_interface: qi,
    add_ref,
    release,
    get_provider_options,
    get_pattern_provider,
    get_property_value,
    get_host_raw_element_provider,
};

static FRAGMENT_VTBL: FragmentVtbl = FragmentVtbl {
    query_interface: fragment_qi,
    add_ref: fragment_add_ref,
    release: fragment_release,
    navigate,
    get_runtime_id,
    get_bounding_rectangle,
    get_embedded_fragment_roots,
    set_focus,
    get_fragment_root,
};

static ROOT_VTBL: RootVtbl = RootVtbl {
    query_interface: root_qi,
    add_ref: root_add_ref,
    release: root_release,
    element_provider_from_point,
    get_focus,
};

thread_local! {
    /// Each window's current tree root, by window handle. UIA calls the
    /// providers on the window's thread (COM threading), where the trees
    /// are built.
    static CURRENT: core::cell::RefCell<Vec<(usize, *mut Provider)>> =
        const { core::cell::RefCell::new(Vec::new()) };
}

/// The current tree's root for `root`'s window, or `root` itself (a tree
/// outside any window, or none registered).
unsafe fn live_root(root: *mut Provider) -> *mut Provider {
    unsafe {
        let hwnd = (*root).hwnd as usize;
        if hwnd == 0 {
            return root;
        }
        CURRENT.with(|c| {
            c.borrow()
                .iter()
                .find(|(h, _)| *h == hwnd)
                .map(|&(_, r)| r)
                .unwrap_or(root)
        })
    }
}

/// A UIA provider tree built from an [`A11yNode`] hierarchy. Owns every provider;
/// hand the root to UIA via [`UiaTree::root_provider`].
pub(crate) struct UiaTree {
    // Element addresses are stable: the Vec is built once (never pushed to again),
    // and the raw navigation pointers index its heap buffer, which a later move of
    // the Vec into this struct does not relocate.
    nodes: Vec<Provider>,
}

impl core::fmt::Debug for UiaTree {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("UiaTree")
            .field("nodes", &self.nodes.len())
            .finish()
    }
}

impl Drop for UiaTree {
    fn drop(&mut self) {
        // No longer the window's current tree.
        if let Some(root) = self.nodes.first_mut() {
            let r = root as *mut Provider;
            // `try_with`: a window dropped while its thread exits finds the
            // registry already gone, which is fine.
            let _ = CURRENT.try_with(|c| c.borrow_mut().retain(|&(_, cur)| cur != r));
        }
    }
}

impl UiaTree {
    /// Build a provider per node in `root`'s subtree, linking parent/child/sibling
    /// pointers so UIA can navigate the whole hierarchy.
    pub(crate) fn build(root: &A11yNode) -> UiaTree {
        Self::build_in(root, core::ptr::null_mut())
    }

    /// [`build`](Self::build) for the window `hwnd`: the root is hosted by
    /// the window's provider, bounds are reported in screen pixels, and the
    /// activatable nodes have the Invoke pattern.
    ///
    /// The window's root providers handed out earlier answer with this
    /// tree's children from now on (see [`live_root`]).
    pub(crate) fn build_hosted(root: &A11yNode, hwnd: *mut c_void) -> UiaTree {
        let tree = Self::build_in(root, hwnd);
        if !hwnd.is_null() {
            let r = tree.root_provider() as *mut Provider;
            CURRENT.with(|c| {
                let mut c = c.borrow_mut();
                c.retain(|(h, _)| *h != hwnd as usize);
                c.push((hwnd as usize, r));
            });
        }
        tree
    }

    /// Whether a client still holds one of the tree's nodes (each starts
    /// with the tree's own reference).
    pub(crate) fn in_use(&self) -> bool {
        self.nodes.iter().any(|p| p.refcount > 1)
    }

    fn build_in(root: &A11yNode, hwnd: *mut c_void) -> UiaTree {
        // Flatten depth-first: (node, parent flat-index, index among siblings).
        let mut flat: Vec<(&A11yNode, Option<usize>, usize)> = Vec::new();
        fn walk<'a>(
            n: &'a A11yNode,
            parent: Option<usize>,
            sib: usize,
            flat: &mut Vec<(&'a A11yNode, Option<usize>, usize)>,
        ) {
            let me = flat.len();
            flat.push((n, parent, sib));
            for (i, c) in n.children.iter().enumerate() {
                walk(c, Some(me), i, flat);
            }
        }
        walk(root, None, 0, &mut flat);

        // Each node's identity, from its parent's for a node built without one.
        let mut identities: Vec<u64> = Vec::with_capacity(flat.len());
        for (n, parent, sib) in &flat {
            identities.push(match parent {
                Some(pi) => crate::platform::access::identity::of_child(identities[*pi], *sib, n),
                None => n.root_identity(),
            });
        }
        // Fill the Vec once (so its buffer never reallocates), then link by raw
        // pointer into that stable buffer.
        // Each node's path, and whether a scroll container is above it (a
        // container's own scroll bar stays in its view: it is a scroll item
        // only of a container around that one).
        let mut paths: Vec<(Vec<usize>, bool)> = Vec::with_capacity(flat.len());
        for (n, parent, sib) in &flat {
            let entry = match parent {
                Some(pi) => {
                    let (pp, under) = &paths[*pi];
                    let mut path = pp.clone();
                    path.push(*sib);
                    let scrolls = flat[*pi].0.scroll.is_some() && n.scroll_bar.is_none();
                    (path, *under || scrolls)
                }
                None => (Vec::new(), false),
            };
            paths.push(entry);
        }
        let mut nodes: Vec<Provider> = flat
            .iter()
            .enumerate()
            .map(|(i, (n, _, _))| {
                let mut name: Vec<u16> = logic::uia_name(root, n).encode_utf16().collect();
                name.push(0);
                let help_text = n.hint().map(|h| h.encode_utf16().chain([0]).collect());
                Provider {
                    vtable: &PROVIDER_VTBL,
                    fragment_vtable: &FRAGMENT_VTBL,
                    root_vtable: &ROOT_VTBL,
                    hwnd_override_vtable: &HWND_OVERRIDE_VTBL,
                    invoke_vtable: &INVOKE_VTBL,
                    value_vtable: &patterns::VALUE_VTBL,
                    toggle_vtable: &patterns::TOGGLE_VTBL,
                    selection_vtable: &patterns::SELECTION_VTBL,
                    selection_item_vtable: &patterns::SELECTION_ITEM_VTBL,
                    expand_vtable: &patterns::EXPAND_VTBL,
                    scroll_vtable: &patterns::SCROLL_VTBL,
                    scroll_item_vtable: &patterns::SCROLL_ITEM_VTBL,
                    range_vtable: &scroll_bar::RANGE_VTBL,
                    text_vtable: &text::TEXT_VTBL,
                    range_value_vtable: &grid::RANGE_VALUE_VTBL,
                    grid_vtable: &grid::GRID_VTBL,
                    grid_item_vtable: &grid::GRID_ITEM_VTBL,
                    table_vtable: &grid::TABLE_VTBL,
                    table_item_vtable: &grid::TABLE_ITEM_VTBL,
                    refcount: 1,
                    name,
                    help_text,
                    // A plain scroll container is a pane (with the Scroll pattern).
                    control_type: if n.role == A11yRole::Group && n.scroll.is_some() {
                        UIA_PaneControlTypeId
                    } else if n.role == A11yRole::Cell && !n.children.is_empty() {
                        // A cell holding controls of its own (its children)
                        // isn't text: a custom element around them, as a
                        // WPF data grid's cell is.
                        UIA_CustomControlTypeId
                    } else {
                        control_type(n.role)
                    },
                    identity: identities[i],
                    bounds: n.bounds,
                    hwnd,
                    invokable: invokable(n.role),
                    focusable: focusable(n.role),
                    focused: n.focused,
                    parent: core::ptr::null_mut(),
                    children: Vec::new(),
                    index_in_parent: 0,
                    root: core::ptr::null_mut(),
                    path: paths[i].0.clone(),
                    patterns: logic::patterns(n),
                    scroll_item: paths[i].1,
                    source: (i == 0).then(|| Box::new(root.clone())),
                }
            })
            .collect();

        let ptrs: Vec<*mut Provider> = nodes.iter_mut().map(|p| p as *mut Provider).collect();
        let root_ptr = ptrs[0];
        for (i, (_, parent, sib)) in flat.iter().enumerate() {
            let p = ptrs[i];
            unsafe {
                (*p).root = root_ptr;
                (*p).index_in_parent = *sib;
                (*p).parent = parent.map(|pi| ptrs[pi]).unwrap_or(core::ptr::null_mut());
                // children of i, in DFS (sibling) order.
                (*p).children = flat
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, par, _))| *par == Some(i))
                    .map(|(j, _)| ptrs[j])
                    .collect();
            }
        }
        UiaTree { nodes }
    }

    /// The provider of the node at `path` (child indices from the root, as
    /// [`A11yNode::focused_path`] gives them), or null.
    pub(crate) fn provider_at(&self, path: &[usize]) -> *mut c_void {
        let Some(root) = self.nodes.first() else {
            return core::ptr::null_mut();
        };
        let mut p = root as *const Provider as *mut Provider;
        for &i in path {
            let children: &[*mut Provider] = unsafe { &(*p).children };
            match children.get(i) {
                Some(&c) => p = c,
                None => return core::ptr::null_mut(),
            }
        }
        p as *mut c_void
    }

    /// The root `IRawElementProviderFragmentRoot*` to return from `WM_GETOBJECT`
    /// via `UiaReturnRawElementProvider`. Null only if the tree is empty.
    pub(crate) fn root_provider(&self) -> *mut c_void {
        self.nodes
            .first()
            .map(|p| p as *const Provider as *mut c_void)
            .unwrap_or(core::ptr::null_mut())
    }
}

/// Tell UIA's clients that keyboard focus moved to `provider` (from
/// [`UiaTree::provider_at`] on the window's current tree), as a screen
/// reader follows focus: NVDA and Narrator listen for
/// `UIA_AutomationFocusChangedEventId` and speak the element it names, and
/// otherwise only learn of a Tab when they ask again. Does nothing when no
/// client listens. Call it on the window's thread, outside any borrow of
/// the window's state (UIA may call the providers back from inside).
///
/// # Safety
///
/// `provider` is null or a provider of a tree that is still alive.
pub(crate) unsafe fn raise_focus_changed(provider: *mut c_void) -> bool {
    if provider.is_null() || unsafe { UiaClientsAreListening() } == 0 {
        return false;
    }
    unsafe { UiaRaiseAutomationEvent(provider, UIA_AutomationFocusChangedEventId) == S_OK }
}

/// `QueryInterface` through `p`'s own vtable (any of its interfaces: each
/// starts with `IUnknown`), as a client does. Null if refused.
unsafe fn query_through(p: *mut c_void, iid: &Guid) -> *mut c_void {
    unsafe {
        let unknown = &**(p as *mut *const InvokeVtbl);
        let mut out: *mut c_void = core::ptr::null_mut();
        if (unknown.query_interface)(p, iid, &mut out) != S_OK {
            return core::ptr::null_mut();
        }
        out
    }
}

/// Release an interface pointer through its own vtable.
unsafe fn release_through(p: *mut c_void) {
    unsafe {
        let unknown = &**(p as *mut *const InvokeVtbl);
        (unknown.release)(p);
    }
}

/// A string property of the provider behind interface `p`, read through its
/// `…Simple` interface.
unsafe fn name_through(p: *mut c_void, property: i32) -> String {
    unsafe {
        let simple = query_through(p, &IID_IRawElementProviderSimple);
        if simple.is_null() {
            return String::from("<no IRawElementProviderSimple>");
        }
        let vt = &**(simple as *mut *const ProviderVtbl);
        let mut v = Variant::empty();
        (vt.get_property_value)(simple, property, &mut v);
        release_through(simple);
        if v.vt == VT_BSTR {
            let s = bstr_to_string(v.val as *const u16);
            SysFreeString(v.val as *mut u16);
            s
        } else {
            String::new()
        }
    }
}

/// An `i32` property of the provider behind interface `p`.
unsafe fn int_through(p: *mut c_void, property: i32) -> i32 {
    unsafe {
        let simple = query_through(p, &IID_IRawElementProviderSimple);
        if simple.is_null() {
            return 0;
        }
        let vt = &**(simple as *mut *const ProviderVtbl);
        let mut v = Variant::empty();
        (vt.get_property_value)(simple, property, &mut v);
        release_through(simple);
        v.val as i32
    }
}

/// `Navigate` from the fragment `frag`, through its `…Fragment` vtable.
unsafe fn navigate_through(frag: *mut c_void, direction: i32) -> *mut c_void {
    unsafe {
        let vt = &**(frag as *mut *const FragmentVtbl);
        let mut out: *mut c_void = core::ptr::null_mut();
        (vt.navigate)(frag, direction, &mut out);
        out
    }
}

/// Print the fragment `frag` and its descendants, walked as a client walks
/// them: `Navigate` (FirstChild / NextSibling) on each node's `…Fragment`
/// interface, properties through `…Simple` from `QueryInterface` — the CI
/// self-check that the whole hierarchy is navigable through the interfaces
/// COM hands out, not only through our own layout.
unsafe fn dump(frag: *mut c_void, depth: usize) {
    unsafe {
        let indent = "  ".repeat(depth);
        let help = name_through(frag, UIA_HelpTextPropertyId);
        let help = if help.is_empty() {
            String::new()
        } else {
            format!(" helptext={help:?}")
        };
        println!(
            "UIA provider:{indent} controltype={} name={:?}{help}",
            int_through(frag, UIA_ControlTypePropertyId),
            name_through(frag, UIA_NamePropertyId)
        );
        let mut child = navigate_through(frag, NavigateDirection_FirstChild);
        while !child.is_null() {
            dump(child, depth + 1);
            let next = navigate_through(child, NavigateDirection_NextSibling);
            release_through(child);
            child = next;
        }
    }
}

/// Exercise a provider *tree* through its COM interfaces (real COM dispatch,
/// each interface through its own vtable as `QueryInterface` hands it out)
/// and print what it returns — the in-process CI self-check (CI also walks a
/// live window from another process; see `docs/accessibility.md`). Builds a
/// small representative UI rooted at a window named `name`, then verifies the
/// root answers `ProviderOptions`/`ControlType`/`Name` and that `Navigate`
/// walks the full descendant tree.
pub fn selftest(name: &str) -> Result<(), String> {
    fn leaf(role: A11yRole, name: &str, focused: bool) -> A11yNode {
        A11yNode {
            focused,
            ..A11yNode::new(role, name, (0.0, 0.0, 0.0, 0.0))
        }
    }
    let root = A11yNode {
        children: vec![
            leaf(A11yRole::Text, "Welcome to Stipple", false),
            A11yNode {
                placeholder: Some("Your name".into()),
                ..leaf(A11yRole::TextField, "Name", true)
            },
            A11yNode {
                children: vec![leaf(A11yRole::Button, "OK", false)],
                ..leaf(A11yRole::Group, "", false)
            },
        ],
        ..A11yNode::new(A11yRole::Window, name, (0.0, 0.0, 360.0, 240.0))
    };
    let tree = UiaTree::build(&root);
    let p = tree.root_provider();

    unsafe {
        let vt = &*(*(p as *mut Provider)).vtable;
        let mut opts: i32 = 0;
        (vt.get_provider_options)(p, &mut opts);
        println!(
            "UIA provider: options={} controltype={} name={:?}",
            opts,
            int_through(p, UIA_ControlTypePropertyId),
            name_through(p, UIA_NamePropertyId)
        );

        // The full element tree, walked via the fragment interface's
        // Navigate.
        let frag = query_through(p, &IID_IRawElementProviderFragment);
        if frag.is_null() {
            return Err("QueryInterface refused IRawElementProviderFragment".into());
        }
        let mut child = navigate_through(frag, NavigateDirection_FirstChild);
        while !child.is_null() {
            dump(child, 1);
            let next = navigate_through(child, NavigateDirection_NextSibling);
            release_through(child);
            child = next;
        }
        // A child's parent is the root, and the root's fragment root is the
        // root, through the interfaces they hand out.
        let first = navigate_through(frag, NavigateDirection_FirstChild);
        let parent = navigate_through(first, NavigateDirection_Parent);
        if parent != frag {
            return Err("Navigate(Parent) didn't lead back to the root's fragment".into());
        }
        release_through(parent);
        release_through(first);

        // Focus query, through the fragment root interface: the tree reports
        // the focused TextField ("Name").
        let root_iface = query_through(p, &IID_IRawElementProviderFragmentRoot);
        if root_iface.is_null() {
            return Err("QueryInterface refused IRawElementProviderFragmentRoot".into());
        }
        let rvt = &**(root_iface as *mut *const RootVtbl);
        let mut focus: *mut c_void = core::ptr::null_mut();
        (rvt.get_focus)(root_iface, &mut focus);
        if !focus.is_null() {
            println!(
                "UIA provider: focus={:?}",
                name_through(focus, UIA_NamePropertyId)
            );
            // The field's placeholder is its HelpText, what Narrator and
            // NVDA read after an empty edit control.
            let help = name_through(focus, UIA_HelpTextPropertyId);
            release_through(focus);
            if help != "Your name" {
                return Err(format!(
                    "the field's HelpText is {help:?}, not its placeholder"
                ));
            }
            println!("UIA provider: focus helptext={help:?}");
        }
        let fvt = &**(frag as *mut *const FragmentVtbl);
        let mut froot: *mut c_void = core::ptr::null_mut();
        (fvt.get_fragment_root)(frag, &mut froot);
        if froot != root_iface {
            return Err("get_FragmentRoot isn't the root's FragmentRoot interface".into());
        }
        release_through(froot);
        release_through(root_iface);
        release_through(frag);

        // QueryInterface answers only the interfaces the provider implements;
        // IMarshal (one of the many COM and UIA probe for) is refused, and a
        // node below the root isn't a fragment root.
        const IID_IMarshal: Guid = Guid(0x3, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
        let mut out: *mut c_void = core::ptr::null_mut();
        if (vt.query_interface)(p, &IID_IMarshal, &mut out) != E_NOINTERFACE || !out.is_null() {
            return Err("QueryInterface answered IMarshal".into());
        }
        let frag = query_through(p, &IID_IRawElementProviderFragment);
        let child = navigate_through(frag, NavigateDirection_FirstChild);
        release_through(frag);
        let child_root = query_through(child, &IID_IRawElementProviderFragmentRoot);
        release_through(child);
        if !child_root.is_null() {
            return Err("a child answered IRawElementProviderFragmentRoot".into());
        }
        println!("UIA provider: QueryInterface refuses interfaces it doesn't implement");
        println!("UIA provider: each interface has its own vtable");
    }
    Ok(())
}

/// Read a NUL-terminated UTF-16 BSTR into a `String`.
unsafe fn bstr_to_string(bstr: *const u16) -> String {
    if bstr.is_null() {
        return String::new();
    }
    unsafe {
        let mut len = 0usize;
        while *bstr.add(len) != 0 {
            len += 1;
        }
        let slice = core::slice::from_raw_parts(bstr, len);
        String::from_utf16_lossy(slice)
    }
}
