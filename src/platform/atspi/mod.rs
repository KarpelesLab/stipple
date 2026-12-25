//! The **AT-SPI** bridge for X11 and Wayland windows: what Orca and every
//! other Linux screen reader reads. Built on the hand-written D-Bus client in
//! [`crate::platform::a11y`]; no `libatspi`, `atk` or `zbus`.
//!
//! On the first [`Window::set_accessibility_tree`] a helper thread finds the
//! accessibility bus (`$AT_SPI_BUS_ADDRESS`, the X root window's `AT_SPI_BUS`
//! property, or `org.a11y.Bus.GetAddress` on the session bus, which starts
//! `at-spi-bus-launcher` when needed; see [`address`]), connects
//! to it and registers the app with the registry (`org.a11y.atspi.Socket.Embed`
//! on `org.a11y.atspi.Registry`'s root). With no session bus or no
//! accessibility bus it gives up quietly and the app runs as before; it never
//! holds up startup. `NO_AT_BRIDGE=1` (GTK's switch) turns it off. It watches
//! the registry's name and embeds the app again when the registry restarts,
//! and when the accessibility bus itself goes away it finds it again and
//! re-registers (see [`registry`]).
//!
//! The thread answers the screen reader's calls itself, from the latest tree
//! each window handed over: the app's root (`/org/a11y/atspi/accessible/root`,
//! role application, with the `Application` interface) has the windows'
//! frames as children, and every node of a window's tree is an object whose
//! path is its identity (`…/w{window}_{identity in hex}`, see
//! `access::identity`), so a node keeps its path across rebuilds however
//! the nodes around it change (a row inserted above it), and a path a
//! client holds names that node or none. A swap is a clone of the tree into
//! an `Arc` (skipped when nothing changed), with where each identity is in
//! it; a call on a node that is gone fails (`UnknownObject`). Nodes answer
//! `Accessible`, `Component` (extents in screen,
//! window and parent coordinates, hit testing), `Action` (a click at the
//! node's middle, handed to the UI thread through the loop's wake and
//! delivered as pointer events, as UIA's Invoke does on Windows; where the
//! node is, the UI thread works out as it takes the click, from the frame
//! on screen then, by the node's identity: see `take_actions`; the call
//! waits a moment for that before it answers, so a node gone by then
//! answers `false`: see [`await_taken`]), `Text` and
//! `EditableText` (text fields, with their caret and selection, which a
//! screen reader can move, delivered as
//! [`Ime::SetSelection`](crate::platform::Ime::SetSelection)), and `Value`
//! (a spin button's number). `GetRelationSet` gives labelled-by / label-for
//! between a field and its caption
//! ([`Element::labelled_by`](crate::core::Element::labelled_by)),
//! controller-for / controlled-by ([`Element::controls`](crate::core::Element::controls):
//! a select's open list, a tab's panel), member-of (a radio group) and
//! node-child-of / node-parent-of (a tree item's parent; its depth is its
//! `level` attribute), from `access::relations`. An action or focus on a
//! node scrolled out of view brings it into view first.
//!
//! The UI thread raises the events when it swaps a tree: names, roles,
//! text, carets and selections, checked/selected/expanded states and
//! children that changed, and the focus moving (`object:state-changed:focused`
//! and `focus:`); a window's activation raises `window:activate` /
//! `window:deactivate`.

mod address;
mod attrs;
mod events;
mod marshal;
mod registry;
mod serve;
mod text;

use crate::platform::a11y::{put_field, put_field_sig, put_field_u32};
use crate::platform::access::{A11yNode, A11yRole, Identities};
use crate::platform::{ControlFlow, Event, Window, WindowId};
pub(crate) use address::set_x11_address;
use events::Signal;
use marshal::{Body, Value};
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Once};
use std::time::Duration;

/// The app's root object, where the registry expects it.
pub(crate) const ROOT_PATH: &str = "/org/a11y/atspi/accessible/root";
/// Every window's nodes are under this prefix (`{prefix}{window}` its frame,
/// `{prefix}{window}_{identity in hex}` a node).
const NODE_PREFIX: &str = "/org/a11y/atspi/accessible/w";
/// The AT-SPI null object.
const NULL_PATH: &str = "/org/a11y/atspi/null";
const REGISTRY: &str = "org.a11y.atspi.Registry";

/// One window's part of the tree.
#[derive(Debug)]
struct Win {
    id: u64,
    title: String,
    /// The content's top-left on the screen, in physical pixels (0,0 on
    /// Wayland, which doesn't tell).
    origin: (i32, i32),
    /// Physical pixels per logical pixel.
    scale: f64,
    /// Whether it is the active (focused) window.
    active: bool,
    root: Option<Arc<A11yNode>>,
    /// Where each node of `root` is, by identity.
    ids: Identities,
}

impl Win {
    /// Make `root` the window's tree.
    fn set_root(&mut self, root: A11yNode) {
        self.ids = Identities::of(&root);
        self.root = Some(Arc::new(root));
    }

    /// Where the node of identity `identity` is in the window's tree (its
    /// chain), if it is there.
    fn chain_of(&self, identity: u64) -> Option<Vec<usize>> {
        let root = self.root.as_deref()?;
        match self.ids.path(identity) {
            Some(chain) if root.identity_at(chain) == Some(identity) => Some(chain.to_vec()),
            // (A tree set without its index.)
            _ => root.path_of(identity),
        }
    }

    /// The object path of the node at `chain` in the window's tree: its
    /// frame for the empty chain, the null object where there is none.
    fn path_at(&self, chain: &[usize]) -> String {
        if chain.is_empty() {
            return node_path(self.id, None);
        }
        match self.root.as_deref().and_then(|r| r.identity_at(chain)) {
            Some(id) => node_path(self.id, Some(id)),
            None => NULL_PATH.to_string(),
        }
    }
}

/// What the bridge serves, shared by the UI thread and the bus thread.
#[derive(Debug)]
struct Bridge {
    /// Our unique name on the accessibility bus; empty until connected.
    bus: String,
    /// The registry's desktop, our root's parent (from `Embed`'s reply).
    desktop: (String, String),
    /// The id the registry gave the application.
    app_id: i32,
    windows: Vec<Win>,
    /// What the UI thread is to deliver to a window: the actions a screen
    /// reader asked for.
    actions: Vec<(u64, Action)>,
    /// The action of the call the bus thread is answering, which it waits
    /// for the UI thread to take (its window and node; see
    /// [`await_taken`]), and once taken, whether the node was in the
    /// window's tree then.
    awaited: Option<(u64, u64)>,
    taken: Option<bool>,
}

/// An action a screen reader asked of a window's node, for the UI thread:
/// what to do (`.1`) to the node of an identity (`.0`). Its events are
/// worked out as the UI thread takes it, from the window's tree then, the
/// frame on screen, wherever the node is in it (see [`take_actions`]).
#[derive(Clone, Debug, PartialEq)]
struct Action(u64, Op);

/// What an [`Action`] does to its node.
#[derive(Clone, Debug, PartialEq)]
enum Op {
    /// Press it (a click, or the focus a click gives), brought into view
    /// first.
    Press,
    /// Scroll it (a scroll container) a page forward or back.
    Page(bool),
    /// Set its `Value` (see [`value_events`]).
    Value(f64),
    /// Select the characters `.0..1` of its text (a field's; a plain caret
    /// when equal).
    Select(i32, i32),
    /// Replace its text (a field's).
    Text(String),
    /// Bring it into view in the scroll containers around it.
    Reveal,
}

impl Op {
    /// The events of doing this to the node at `chain` under `root`.
    fn events(&self, root: &A11yNode, chain: &[usize]) -> Option<Vec<Event>> {
        let node = root.at_path(chain)?;
        match self {
            Op::Press => root.activate_events(chain),
            Op::Page(forward) => Some(node.scroll_page_events(*forward).unwrap_or_default()),
            Op::Value(v) => value_events(node, *v),
            Op::Select(anchor, caret) => {
                let t = &node.name;
                node.select_events(text::byte_offset(t, *anchor), text::byte_offset(t, *caret))
            }
            Op::Text(s) => Some(node.set_text_events(s)),
            Op::Reveal => root.scroll_into_view_events(chain),
        }
    }
}

/// The events that set `node`'s `Value` to `v`: a slider's or a spin
/// button's range, how far a scroll container (or its bar) is scrolled, or
/// a spin button's number typed in. `None` when it has no value to set.
fn value_events(node: &A11yNode, v: f64) -> Option<Vec<Event>> {
    if !v.is_finite() {
        return None;
    }
    if node.range.is_some() {
        return node.set_range_events(v);
    }
    if let Some(s) = node.scroll.or(node.scroll_bar) {
        return Some(node.scroll_by_events(s.to(v)).unwrap_or_default());
    }
    (node.role == A11yRole::SpinButton)
        .then(|| node.name.trim().parse::<f64>().ok())
        .flatten()
        .filter(|n| n.is_finite())?;
    let text = crate::platform::access::number_text(v);
    Some(node.set_text_events(&text))
}

impl Bridge {
    const fn new() -> Self {
        Self {
            bus: String::new(),
            desktop: (String::new(), String::new()),
            app_id: 0,
            windows: Vec::new(),
            actions: Vec::new(),
            awaited: None,
            taken: None,
        }
    }

    fn win_mut(&mut self, id: u64) -> &mut Win {
        if let Some(i) = self.windows.iter().position(|w| w.id == id) {
            return &mut self.windows[i];
        }
        self.windows.push(Win {
            id,
            title: String::new(),
            origin: (0, 0),
            scale: 1.0,
            active: false,
            root: None,
            ids: Identities::default(),
        });
        self.windows.last_mut().unwrap()
    }

    /// The windows that have a tree: the root's children, in order.
    fn frames(&self) -> impl Iterator<Item = &Win> {
        self.windows.iter().filter(|w| w.root.is_some())
    }
}

static BRIDGE: Mutex<Bridge> = Mutex::new(Bridge::new());
/// Told when the UI thread took the actions it was woken for (see
/// [`await_taken`]).
static TAKEN: Condvar = Condvar::new();
/// Sends on the accessibility bus, from either thread. `None` until connected.
static WRITER: Mutex<Option<Writer>> = Mutex::new(None);

fn debug(args: std::fmt::Arguments<'_>) {
    if std::env::var_os("STIPPLE_ATSPI_DEBUG").is_some() {
        eprintln!("stipple atspi: {args}");
    }
}

/// Set once the bus thread has given up (no accessibility bus at all): the
/// windows stop handing their trees over.
static STOPPED: AtomicBool = AtomicBool::new(false);

fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    !STOPPED.load(Ordering::Relaxed)
        && *ON.get_or_init(|| std::env::var("NO_AT_BRIDGE").as_deref() != Ok("1"))
}

fn lock() -> std::sync::MutexGuard<'static, Bridge> {
    BRIDGE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The object path of window `win`'s node of identity `identity`; `None`
/// is the window's frame (its tree's root).
pub(super) fn node_path(win: u64, identity: Option<u64>) -> String {
    match identity {
        Some(id) => format!("{NODE_PREFIX}{win}_{id:x}"),
        None => format!("{NODE_PREFIX}{win}"),
    }
}

/// The window and node identity (`None`: its frame) an object path names.
fn parse_path(path: &str) -> Option<(u64, Option<u64>)> {
    let rest = path.strip_prefix(NODE_PREFIX)?;
    let (win, id) = match rest.split_once('_') {
        Some((win, id)) => (win, Some(id)),
        None => (rest, None),
    };
    let ok = |s: &str, radix| !s.is_empty() && s.chars().all(|c| c.is_digit(radix));
    if !ok(win, 10) || id.is_some_and(|id| !ok(id, 16)) {
        return None;
    }
    let id = match id {
        Some(id) => Some(u64::from_str_radix(id, 16).ok()?),
        None => None,
    };
    Some((win.parse().ok()?, id))
}

/// The `AtspiRole` for a role.
pub(super) fn role(role: A11yRole) -> u32 {
    use A11yRole::*;
    match role {
        Window => 23,        // FRAME
        Group => 39,         // PANEL
        Button => 43,        // PUSH_BUTTON
        TextField => 79,     // ENTRY
        Text => 29,          // LABEL
        List => 31,          // LIST
        ListItem => 32,      // LIST_ITEM
        Table => 55,         // TABLE
        Row => 90,           // TABLE_ROW
        Cell => 56,          // TABLE_CELL
        ColumnHeader => 57,  // TABLE_COLUMN_HEADER
        Tree => 65,          // TREE
        TreeItem => 91,      // TREE_ITEM
        MenuBar => 34,       // MENU_BAR
        Menu => 33,          // MENU
        MenuItem => 35,      // MENU_ITEM
        ComboBox => 11,      // COMBO_BOX
        SpinButton => 52,    // SPIN_BUTTON
        CheckBox => 7,       // CHECK_BOX
        RadioButton => 44,   // RADIO_BUTTON
        Switch => 62,        // TOGGLE_BUTTON
        Splitter => 53,      // SPLIT_PANE
        Slider => 51,        // SLIDER
        ProgressBar => 42,   // PROGRESS_BAR
        Toolbar => 63,       // TOOL_BAR
        Separator => 50,     // SEPARATOR
        Alert => 101,        // NOTIFICATION
        TabList => 38,       // PAGE_TAB_LIST
        Tab => 37,           // PAGE_TAB
        PasswordField => 40, // PASSWORD_TEXT
        Dialog => 16,        // DIALOG
        ScrollBar => 48,     // SCROLL_BAR
    }
}

/// The AT-SPI role of node `n`: [`role`]'s, except that a plain group which
/// scrolls is a scroll pane.
pub(super) fn node_role(n: &A11yNode) -> u32 {
    if n.role == A11yRole::Group && n.scroll.is_some() {
        SCROLL_PANE
    } else {
        role(n.role)
    }
}

/// `ATSPI_ROLE_SCROLL_PANE`.
pub(super) const SCROLL_PANE: u32 = 49;

/// The roles whose name is their text (the `Text` interface).
pub(super) fn text_role(role: A11yRole) -> bool {
    use A11yRole::*;
    matches!(role, Text | TextField | PasswordField | SpinButton)
}

/// The roles a screen reader can activate (the `Action` interface's
/// "click"), as UIA's Invoke pattern on Windows.
pub(super) fn clickable(role: A11yRole) -> bool {
    use A11yRole::*;
    matches!(
        role,
        Button
            | MenuItem
            | ComboBox
            | CheckBox
            | RadioButton
            | Switch
            | Tab
            | ColumnHeader
            | ListItem
            | TreeItem
    )
}

/// The roles that take keyboard focus.
pub(super) fn focusable(role: A11yRole) -> bool {
    use A11yRole::*;
    clickable(role)
        || matches!(
            role,
            TextField | PasswordField | SpinButton | Row | Splitter | Slider
        )
}

/// The roles a screen reader may type into.
pub(super) fn editable(role: A11yRole) -> bool {
    use A11yRole::*;
    matches!(role, TextField | PasswordField | SpinButton)
}

// ---- the UI thread's side ---------------------------------------------------

/// Hand a window's new tree to the bridge. `origin` is the content's top-left
/// on the screen in physical pixels, where known. Cheap when nothing changed.
pub(crate) fn set_tree(id: WindowId, root: &A11yNode, origin: Option<(i32, i32)>, scale: f64) {
    if !enabled() {
        return;
    }
    start();
    let signals = {
        let mut b = lock();
        let index = b.frames().count();
        let w = b.win_mut(id.0);
        if let Some(o) = origin {
            w.origin = o;
        }
        w.scale = scale;
        if w.root.as_deref() == Some(root) {
            return;
        }
        let old = w.root.take();
        w.set_root(root.clone());
        match old {
            Some(old) => events::diff(id.0, &old, root),
            None => {
                // A new frame under the app's root.
                let mut out = vec![events::children_changed(
                    ROOT_PATH.to_string(),
                    "add",
                    index,
                    node_path(id.0, None),
                )];
                if w.active {
                    out.extend(activation(w, true));
                }
                out
            }
        }
    };
    send(&signals);
}

/// The window's content moved on the screen.
pub(crate) fn set_origin(id: WindowId, origin: (i32, i32)) {
    if let Some(w) = lock().windows.iter_mut().find(|w| w.id == id.0) {
        w.origin = origin;
    }
}

/// The window's title, the frame's name when its tree names none.
pub(crate) fn set_title(id: WindowId, title: &str) {
    if !enabled() {
        return;
    }
    let signal = {
        let mut b = lock();
        let w = b.win_mut(id.0);
        if w.title == title {
            return;
        }
        w.title = title.to_string();
        let shown = w.root.as_ref().is_some_and(|r| r.name.is_empty());
        shown.then(|| {
            Signal::new(node_path(id.0, None), events::OBJECT, "PropertyChange")
                .kind("accessible-name")
                .any(Value::Str(title.to_string()))
        })
    };
    send(signal.as_slice());
}

/// The window gained or lost the keyboard focus.
fn set_active(id: WindowId, active: bool) {
    let signals = {
        let mut b = lock();
        let w = b.win_mut(id.0);
        if w.active == active {
            return;
        }
        w.active = active;
        if w.root.is_none() {
            return;
        }
        activation(w, active)
    };
    send(&signals);
}

/// The events of `w` becoming active or inactive: its frame's state and
/// `window:activate`, then the focus inside it.
fn activation(w: &Win, active: bool) -> Vec<Signal> {
    let Some(root) = &w.root else {
        return Vec::new();
    };
    let frame = node_path(w.id, None);
    let name = if root.name.is_empty() {
        w.title.clone()
    } else {
        root.name.clone()
    };
    let mut out = vec![
        events::state(frame.clone(), "active", active),
        Signal::new(
            frame,
            events::WINDOW,
            if active { "Activate" } else { "Deactivate" },
        )
        .any(Value::Str(name)),
    ];
    if active && let Some(chain) = events::focused(root) {
        out.extend(events::focus(w.path_at(&chain)));
    }
    out
}

/// The window closed: its frame leaves the app's root.
pub(crate) fn closed(id: WindowId) {
    let signal = {
        let mut b = lock();
        let Some(i) = b.windows.iter().position(|w| w.id == id.0) else {
            return;
        };
        let index = b.windows[..i].iter().filter(|w| w.root.is_some()).count();
        let had_tree = b.windows.remove(i).root.is_some();
        had_tree.then(|| {
            events::children_changed(
                ROOT_PATH.to_string(),
                "remove",
                index,
                node_path(id.0, None),
            )
        })
    };
    send(signal.as_slice());
}

/// The events a screen reader's actions left for window `id`, on the UI
/// thread. Each is worked out now, from the tree the window last handed
/// over (the frame on screen), not from the one the bus thread had when the
/// call came in: the UI thread may have drawn a frame since, and a list an
/// animation moves would be pressed where the node was. The node is the
/// one of the identity the screen reader named, wherever it is now (a row
/// inserted above it leaves it its own): nothing when the tree no longer
/// has it, rather than what is now in its place.
///
/// The call that asked for the action the bus thread waits on is told
/// whether its node was there (see [`await_taken`]).
fn take_actions(id: u64) -> Vec<Event> {
    let events = lock().take_actions(id);
    TAKEN.notify_all();
    events
}

impl Bridge {
    /// See [`take_actions`].
    fn take_actions(&mut self, id: u64) -> Vec<Event> {
        if self.actions.is_empty() {
            return Vec::new();
        }
        let win = self.windows.iter().find(|w| w.id == id);
        let awaited = self.awaited;
        let mut taken = None;
        let mut out = Vec::new();
        self.actions.retain(|(w, Action(node, op))| {
            if *w != id {
                return true;
            }
            let found = win.and_then(|win| Some((win, win.chain_of(*node)?)));
            if taken.is_none() && awaited == Some((*w, *node)) {
                taken = Some(found.is_some());
            }
            let events = found.and_then(|(win, chain)| op.events(win.root.as_deref()?, &chain));
            out.extend(events.unwrap_or_default());
            false
        });
        if taken.is_some() {
            self.awaited = None;
            self.taken = taken;
        }
        out
    }
}

/// The answer to method call `m`, worked out on the bus thread with the
/// bridge locked, and whether it asked for an action, which is then the
/// one the answer waits for the UI thread to take (see [`await_taken`]).
fn answer_call(b: &mut Bridge, m: &crate::platform::a11y::Message) -> (Reply, bool) {
    let queued = b.actions.len();
    let reply = serve::answer(b, m);
    let asked = (b.actions.len() > queued)
        .then(|| b.actions.last().map(|(w, Action(node, _))| (*w, *node)))
        .flatten();
    b.awaited = asked;
    b.taken = None;
    (reply, asked.is_some())
}

/// How long a screen reader's call that asks for an action waits for the
/// UI thread to take it before answering: a frame or two, well inside the
/// time a client gives a call (libatspi's is 800 ms).
const ACTION_PATIENCE: Duration = Duration::from_millis(250);

/// On the bus thread, having queued the action a call asked for (marked as
/// `bridge`'s `awaited` while it was locked to answer the call) and woken
/// the UI thread: wait, `patience` at most, for the UI thread to take it,
/// and say whether its node was in the window's tree then (`None` when it
/// wasn't taken in time; it still is, later). The wait holds nothing the
/// UI thread takes: `bridge` is free while it waits (the UI thread locks
/// it to take the actions, then tells `taken`), and the writer isn't held
/// (the UI thread sends events through it). The UI thread never waits for
/// the bus thread, so neither can hold the other up past `patience`.
fn await_taken(bridge: &Mutex<Bridge>, taken: &Condvar, patience: Duration) -> Option<bool> {
    let guard = bridge.lock().unwrap_or_else(|e| e.into_inner());
    let (mut b, _) = taken
        .wait_timeout_while(guard, patience, |b| {
            b.taken.is_none() && b.awaited.is_some()
        })
        .unwrap_or_else(|e| e.into_inner());
    b.awaited = None;
    b.taken.take()
}

/// The answer to a call that asked for an action, once the UI thread took
/// it (`taken`, see [`await_taken`]): as worked out when the call came in
/// while the node was still there when the action was taken (or that
/// couldn't be told in time); else, the node gone before its action could
/// be delivered, a failure: `false` for the calls that answer whether they
/// did it (`DoAction`, `GrabFocus`, `SetCaretOffset`, `SetTextContents`…),
/// `UnknownObject` for setting a `Value`, which answers nothing.
fn settled(reply: Reply, taken: Option<bool>) -> Reply {
    match (taken, reply) {
        (Some(false), Reply::Return("b", _)) => serve::ret("b", |r| {
            r.bool(false);
        }),
        (Some(false), Reply::Return(..)) => Reply::Error(serve::UNKNOWN_OBJECT),
        (_, reply) => reply,
    }
}

/// Wrap the event loop's handler: a window's activation reaches the bridge,
/// and on a wake each window takes the actions a screen reader asked of it.
pub(crate) fn wrap<H>(mut inner: H) -> impl FnMut(Event, &dyn Window) -> ControlFlow
where
    H: FnMut(Event, &dyn Window) -> ControlFlow,
{
    move |event, window| {
        match event {
            Event::FocusChanged(focused) if enabled() => set_active(window.id(), focused),
            Event::Wake => {
                for e in take_actions(window.id().0) {
                    debug(format_args!("action for {:#x}: {e:?}", window.id().0));
                    if inner(e, window) == ControlFlow::Exit {
                        return ControlFlow::Exit;
                    }
                }
            }
            _ => {}
        }
        inner(event, window)
    }
}

// ---- the bus -----------------------------------------------------------------

/// Start the bus thread, once.
fn start() {
    static START: Once = Once::new();
    START.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("stipple-atspi".into())
            .spawn(bus_thread);
        if let Err(e) = spawned {
            debug(format_args!("no bridge thread: {e}"));
        }
    });
}

/// The bus thread: connect and serve; when the accessibility bus goes away
/// after it was reached (its launcher restarted), find it again and
/// re-register, waiting longer between tries (up to half a minute). When no
/// bus is there at first, give up: the app has no accessibility bus.
fn bus_thread() {
    let mut delay = std::time::Duration::from_secs(1);
    let mut ever = false;
    loop {
        let mut connected = false;
        if let Err(e) = run(&mut connected) {
            debug(format_args!("bridge stopped: {e}"));
        }
        *WRITER.lock().unwrap_or_else(|e| e.into_inner()) = None;
        {
            let mut b = lock();
            b.bus.clear();
            b.desktop = (String::new(), String::new());
            b.actions.clear();
            b.awaited = None;
            b.taken = None;
            if !(ever || connected) {
                STOPPED.store(true, Ordering::Relaxed);
                b.windows.clear();
                return;
            }
        }
        if connected {
            ever = true;
            delay = std::time::Duration::from_secs(1);
        }
        debug(format_args!("reconnecting in {delay:?}"));
        std::thread::sleep(delay);
        delay = (delay * 2).min(std::time::Duration::from_secs(30));
    }
}

/// Ask the registry to embed our root (`Socket.Embed`); the serial of the
/// call, whose reply names the desktop.
fn embed(writer: &mut Writer, name: &str) -> Result<u32, String> {
    let mut body = Body::new();
    body.obj(name, ROOT_PATH);
    writer.call(
        REGISTRY,
        ROOT_PATH,
        "org.a11y.atspi.Socket",
        "Embed",
        "(so)",
        &body.0,
    )
}

/// Connect, register with the registry, then answer calls until the
/// connection drops; `connected` is set once the bus is reached. The
/// registry restarting (its name changing owner) registers the app again.
fn run(connected: &mut bool) -> Result<(), String> {
    let (mut bus, addr) = address::connect()?;
    debug(format_args!("accessibility bus at {addr}"));
    *connected = true;
    let name = bus.unique_name().to_string();
    if let Err(e) = bus.add_match(registry::OWNER_RULE) {
        debug(format_args!("can't watch the registry: {e}"));
    }
    let stream = bus.clone_stream().map_err(|e| format!("socket: {e}"))?;
    // A stuck bus mustn't stall the UI thread raising an event.
    let _ = stream.set_write_timeout(Some(std::time::Duration::from_millis(500)));
    let mut writer = Writer {
        stream,
        serial: bus.serial() + 1,
    };
    let mut registration = registry::Registration::default();
    registration.sent(embed(&mut writer, &name)?);
    lock().bus = name.clone();
    *WRITER.lock().unwrap_or_else(|e| e.into_inner()) = Some(writer);
    debug(format_args!("connected as {name}; embedding"));
    loop {
        let m = bus.read_message()?;
        match m.mtype {
            1 => {
                let (reply, wake, asked) = {
                    let mut b = lock();
                    let (reply, asked) = answer_call(&mut b, &m);
                    (reply, !b.actions.is_empty(), asked)
                };
                if wake {
                    crate::platform::wake::wake();
                }
                let reply = if asked {
                    settled(reply, await_taken(&BRIDGE, &TAKEN, ACTION_PATIENCE))
                } else {
                    reply
                };
                if let Some(w) = WRITER.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                    w.answer(&m, &reply)?;
                }
            }
            2 | 3 => {
                let ok = m.mtype == 2;
                let Some(again) = registration.answered(m.reply_serial, &m.sender, ok) else {
                    continue;
                };
                let mut args = marshal::Args::new(&m.body);
                if !ok {
                    debug(format_args!("Embed failed: {}", m.sender));
                } else if let (Some(bus), Some(path)) = (args.str(), args.str()) {
                    debug(format_args!("embedded; the desktop is {bus} {path}"));
                    lock().desktop = (bus, path);
                }
                if again {
                    reembed(&mut registration, &name)?;
                }
            }
            4 => {
                if let Some(owner) = registry::owner_change(&m) {
                    debug(format_args!("the registry's owner is now '{owner}'"));
                    if registration.owner_changed(&owner) {
                        reembed(&mut registration, &name)?;
                    }
                }
            }
            _ => {}
        }
    }
}

/// Embed the app with the registry again (it was restarted).
fn reembed(registration: &mut registry::Registration, name: &str) -> Result<(), String> {
    debug(format_args!("embedding again"));
    lock().desktop = (String::new(), String::new());
    if let Some(w) = WRITER.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        registration.sent(embed(w, name)?);
    }
    Ok(())
}

/// Send `signals` (once connected).
fn send(signals: &[Signal]) {
    if signals.is_empty() {
        return;
    }
    let bus = lock().bus.clone();
    let mut writer = WRITER.lock().unwrap_or_else(|e| e.into_inner());
    let Some(w) = writer.as_mut() else {
        return;
    };
    for s in signals {
        debug(format_args!(
            "event {}.{}:{} {} {} on {}",
            s.interface, s.member, s.kind, s.detail1, s.detail2, s.path
        ));
        let mut body = Body::new();
        body.str(&s.kind).i32(s.detail1).i32(s.detail2);
        match &s.any {
            Value::Obj(_, path) => body.variant(&Value::Obj(bus.clone(), path.clone())),
            any => body.variant(any),
        };
        body.empty_dict();
        if w.signal(&s.path, s.interface, s.member, "siiva{sv}", &body.0)
            .is_err()
        {
            return;
        }
    }
}

/// A method call's answer.
#[derive(Debug, PartialEq)]
pub(super) enum Reply {
    Return(&'static str, Vec<u8>),
    Error(&'static str),
}

/// The sending half of the connection.
struct Writer {
    stream: UnixStream,
    serial: u32,
}

impl Writer {
    fn next(&mut self) -> u32 {
        self.serial = self.serial.wrapping_add(1).max(1);
        self.serial
    }

    fn write(&mut self, mtype: u8, fields: &[u8], body: &[u8]) -> Result<u32, String> {
        let serial = self.next();
        let msg = crate::platform::a11y::build_message(mtype, serial, fields, body);
        self.stream
            .write_all(&msg)
            .map_err(|e| format!("write: {e}"))?;
        Ok(serial)
    }

    fn call(
        &mut self,
        dest: &str,
        path: &str,
        iface: &str,
        member: &str,
        sig: &str,
        body: &[u8],
    ) -> Result<u32, String> {
        let mut f = Vec::new();
        put_field(&mut f, 1, b'o', path);
        put_field(&mut f, 6, b's', dest);
        put_field(&mut f, 2, b's', iface);
        put_field(&mut f, 3, b's', member);
        put_field_sig(&mut f, 8, sig);
        self.write(1, &f, body)
    }

    fn signal(
        &mut self,
        path: &str,
        iface: &str,
        member: &str,
        sig: &str,
        body: &[u8],
    ) -> Result<u32, String> {
        let mut f = Vec::new();
        put_field(&mut f, 1, b'o', path);
        put_field(&mut f, 2, b's', iface);
        put_field(&mut f, 3, b's', member);
        put_field_sig(&mut f, 8, sig);
        self.write(4, &f, body)
    }

    fn answer(
        &mut self,
        req: &crate::platform::a11y::Message,
        reply: &Reply,
    ) -> Result<(), String> {
        let mut f = Vec::new();
        put_field_u32(&mut f, 5, req.serial);
        if !req.sender.is_empty() {
            put_field(&mut f, 6, b's', &req.sender);
        }
        match reply {
            Reply::Return(sig, body) => {
                if !sig.is_empty() {
                    put_field_sig(&mut f, 8, sig);
                }
                self.write(2, &f, body)?;
            }
            Reply::Error(name) => {
                put_field(&mut f, 4, b's', name);
                self.write(3, &f, &[])?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
