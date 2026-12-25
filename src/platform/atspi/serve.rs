//! Answering a screen reader's calls: `org.a11y.atspi.Accessible`,
//! `Application`, `Component`, `Action`, `Text`, `EditableText` and `Value`
//! on the app's root and every node of every window's tree, plus the
//! standard `Properties`, `Introspectable` and `Peer` interfaces.

use super::marshal::{Args, Body, Value};
use super::text::{self, Which};
use super::{
    Action, Bridge, NULL_PATH, Op, ROOT_PATH, Reply, SCROLL_PANE, Win, clickable, editable,
    focusable, node_path, node_role, parse_path, text_role, value_events,
};
use crate::platform::a11y::Message;
use crate::platform::access::identity::of_child;
use crate::platform::access::{A11yNode, A11yRole};

const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const APPLICATION: &str = "org.a11y.atspi.Application";
const COMPONENT: &str = "org.a11y.atspi.Component";
const ACTION: &str = "org.a11y.atspi.Action";
const TEXT: &str = "org.a11y.atspi.Text";
const EDITABLE_TEXT: &str = "org.a11y.atspi.EditableText";
const VALUE: &str = "org.a11y.atspi.Value";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
use table::{TABLE, TABLE_CELL};

mod table;

const UNKNOWN_METHOD: &str = "org.freedesktop.DBus.Error.UnknownMethod";
pub(super) const UNKNOWN_OBJECT: &str = "org.freedesktop.DBus.Error.UnknownObject";
const UNKNOWN_PROPERTY: &str = "org.freedesktop.DBus.Error.UnknownProperty";
const INVALID_ARGS: &str = "org.freedesktop.DBus.Error.InvalidArgs";

/// `AtspiCoordType`.
const COORD_SCREEN: u32 = 0;
const COORD_WINDOW: u32 = 1;

/// `AtspiStateType` bits.
mod state {
    pub const ACTIVE: u32 = 1;
    pub const CHECKED: u32 = 4;
    pub const COLLAPSED: u32 = 5;
    pub const EDITABLE: u32 = 7;
    pub const ENABLED: u32 = 8;
    pub const EXPANDABLE: u32 = 9;
    pub const EXPANDED: u32 = 10;
    pub const FOCUSABLE: u32 = 11;
    pub const FOCUSED: u32 = 12;
    pub const HORIZONTAL: u32 = 14;
    pub const MODAL: u32 = 16;
    pub const RESIZABLE: u32 = 21;
    pub const SELECTABLE: u32 = 22;
    pub const SELECTED: u32 = 23;
    pub const SENSITIVE: u32 = 24;
    pub const SHOWING: u32 = 25;
    pub const SINGLE_LINE: u32 = 26;
    pub const VERTICAL: u32 = 29;
    pub const VISIBLE: u32 = 30;
    pub const CHECKABLE: u32 = 41;
    pub const HAS_POPUP: u32 = 42;
}

/// What a path names.
enum Target<'a> {
    /// The application's root.
    App,
    /// A node of a window's tree (the frame for the empty chain).
    Node(Node<'a>),
}

struct Node<'a> {
    win: &'a Win,
    /// Where the window's frame is among the root's children.
    frame_index: usize,
    /// Who it is (what its object path names), and where it is now.
    identity: u64,
    chain: Vec<usize>,
    node: &'a A11yNode,
    /// The nodes from the frame down to the node's parent.
    ancestors: Vec<&'a A11yNode>,
}

impl Node<'_> {
    fn child_path(&self, i: usize) -> String {
        match self.node.children.get(i) {
            Some(c) => node_path(self.win.id, Some(of_child(self.identity, i, c))),
            None => NULL_PATH.to_string(),
        }
    }

    /// `op` on this node, for the UI thread to work out as it takes it.
    fn act(&self, op: Op) -> Action {
        Action(self.identity, op)
    }

    fn name(&self) -> &str {
        if self.chain.is_empty() && self.node.name.is_empty() {
            &self.win.title
        } else {
            &self.node.name
        }
    }

    fn role(&self) -> A11yRole {
        self.node.role
    }

    /// The node's rectangle in window pixels.
    fn window_rect(&self) -> (i32, i32, i32, i32) {
        rect(self.node, self.win.scale)
    }

    /// The node's rectangle in `coord` coordinates.
    fn extents(&self, coord: u32) -> (i32, i32, i32, i32) {
        let (x, y, w, h) = self.window_rect();
        let (ox, oy) = self.offset(coord);
        (x + ox, y + oy, w, h)
    }

    /// What to add to window pixels for `coord` coordinates.
    fn offset(&self, coord: u32) -> (i32, i32) {
        let (sx, sy) = self.win.origin;
        match coord {
            COORD_SCREEN => (sx, sy),
            COORD_WINDOW => (0, 0),
            // Relative to the parent (the frame's parent is the desktop).
            _ => match self.ancestors.last() {
                Some(p) => {
                    let (px, py, _, _) = rect(p, self.win.scale);
                    (-px, -py)
                }
                None => (sx, sy),
            },
        }
    }

    /// The text of a text node.
    fn text(&self) -> Option<&str> {
        text_role(self.role()).then_some(self.node.name.as_str())
    }

    /// A spin button's number.
    fn value(&self) -> Option<f64> {
        (self.role() == A11yRole::SpinButton)
            .then(|| self.node.name.trim().parse::<f64>().ok())
            .flatten()
            .filter(|v| v.is_finite())
    }

    /// The node's `Value`: a spin button's number, or how far a scroll
    /// container is scrolled (logical pixels from its start), with its range
    /// and step.
    fn value_range(&self) -> Option<ValueRange> {
        if let Some(r) = self.node.range {
            return Some(ValueRange {
                current: r.value,
                min: r.min,
                max: r.max,
                step: r.step,
                text: r.text(),
            });
        }
        if let Some(s) = self.node.scroll.or(self.node.scroll_bar) {
            return Some(ValueRange {
                current: s.offset,
                min: 0.0,
                max: s.max,
                step: crate::platform::event::SCROLL_LINE_PX,
                text: format!("{:.0}%", s.fraction() * 100.0),
            });
        }
        let v = self.value()?;
        Some(ValueRange {
            current: v,
            min: f64::MIN,
            max: f64::MAX,
            step: 1.0,
            text: self.node.name.clone(),
        })
    }

    /// The node's actions, as `(name, description)`: "click" for the
    /// controls a click activates, else a page forward and back for a
    /// scroll container.
    fn actions(&self) -> &'static [(&'static str, &'static str)] {
        if clickable(self.role()) {
            &[("click", "Click")]
        } else if self.node.scroll.is_some() {
            &[
                ("scroll forward", "Scroll forward a page"),
                ("scroll backward", "Scroll back a page"),
            ]
        } else {
            &[]
        }
    }

    /// What action `i` does.
    fn do_action(&self, i: i32) -> Option<Action> {
        let (name, _) = self.actions().get(usize::try_from(i).ok()?)?;
        match *name {
            "click" => Some(self.click()),
            // At an end there's nothing to do, which still succeeds.
            "scroll forward" => Some(self.act(Op::Page(true))),
            "scroll backward" => Some(self.act(Op::Page(false))),
            _ => None,
        }
    }

    /// Set the node's `Value` to `v`: a slider's or spin button's range,
    /// scroll a scroll container there, or type the number into a spin
    /// button. `None` when it can't be set so.
    fn set_value(&self, v: f64) -> Option<Action> {
        value_events(self.node, v)?;
        Some(self.act(Op::Value(v)))
    }

    fn interfaces(&self) -> Vec<&'static str> {
        let mut out = vec![ACCESSIBLE, COMPONENT];
        if !self.actions().is_empty() {
            out.push(ACTION);
        }
        if text_role(self.role()) {
            out.push(TEXT);
        }
        if editable(self.role()) {
            out.push(EDITABLE_TEXT);
        }
        if self.value_range().is_some() {
            out.push(VALUE);
        }
        if table::is_table(self.node) {
            out.push(TABLE);
        }
        if table::is_cell(self.node) {
            out.push(TABLE_CELL);
        }
        out
    }

    fn states(&self) -> [u32; 2] {
        let n = self.node;
        let mut bits = vec![state::ENABLED, state::SENSITIVE, state::VISIBLE];
        let (_, _, w, h) = n.bounds;
        if self.chain.is_empty() || (w > 0.0 && h > 0.0) {
            bits.push(state::SHOWING);
        }
        if self.chain.is_empty() {
            bits.push(state::RESIZABLE);
            if self.win.active {
                bits.push(state::ACTIVE);
            }
        }
        if focusable(n.role) {
            bits.push(state::FOCUSABLE);
        }
        if n.focused {
            bits.extend([state::FOCUSABLE, state::FOCUSED]);
        }
        use A11yRole::*;
        if matches!(n.role, ListItem | Row | Cell | TreeItem | Tab) {
            bits.push(state::SELECTABLE);
        }
        if n.selected {
            bits.push(state::SELECTED);
        }
        match n.expanded {
            Some(true) => bits.extend([state::EXPANDABLE, state::EXPANDED]),
            Some(false) => bits.extend([state::EXPANDABLE, state::COLLAPSED]),
            None => {}
        }
        match n.checked {
            Some(true) => bits.extend([state::CHECKABLE, state::CHECKED]),
            Some(false) => bits.push(state::CHECKABLE),
            None => {}
        }
        if editable(n.role) {
            bits.extend([state::EDITABLE, state::SINGLE_LINE]);
        }
        if n.role == Dialog {
            bits.push(state::MODAL);
        }
        if n.role == ComboBox {
            bits.push(state::HAS_POPUP);
        }
        // A scroll bar's orientation.
        if let Some(s) = n.scroll_bar {
            bits.push(if s.horizontal {
                state::HORIZONTAL
            } else {
                state::VERTICAL
            });
        }
        let mut set = [0u32; 2];
        for b in bits {
            set[(b / 32) as usize] |= 1 << (b % 32);
        }
        set
    }

    /// A click at the node's middle, brought into view first, in the
    /// scroll containers around it, so the click lands on it (see
    /// `access::reveal`): where, the UI thread works out as it takes it
    /// (see `take_actions`).
    fn click(&self) -> Action {
        self.act(Op::Press)
    }

    /// The caret as a character offset, where the tree says.
    fn caret(&self) -> Option<i32> {
        let c = self.node.caret?;
        Some(text::char_offset(&self.node.name, c))
    }

    /// The selection as character offsets `[start, end)`, if any.
    fn selection(&self) -> Option<(i32, i32)> {
        let (s, e) = self.node.text_selection?;
        let t = &self.node.name;
        Some((text::char_offset(t, s), text::char_offset(t, e)))
    }

    /// Select the characters `anchor..caret` of an editable field (a plain
    /// caret when equal; see [`A11yNode::select_events`]); `None` when it
    /// can't be.
    fn select(&self, anchor: i32, caret: i32) -> Option<Action> {
        let op = Op::Select(anchor, caret);
        op.events(self.node, &[])?;
        Some(self.act(op))
    }

    /// Replace a text field's text (see [`A11yNode::set_text_events`]).
    fn set_text(&self, s: &str) -> Action {
        self.act(Op::Text(s.to_string()))
    }
}

/// A `Value` interface's numbers.
struct ValueRange {
    current: f64,
    min: f64,
    max: f64,
    step: f64,
    text: String,
}

/// A node's rectangle in window pixels.
fn rect(n: &A11yNode, scale: f64) -> (i32, i32, i32, i32) {
    let (x, y, w, h) = n.bounds;
    let px = |v: f64| (v * scale).round() as i32;
    (px(x), px(y), px(w), px(h))
}

fn resolve<'a>(b: &'a Bridge, path: &str) -> Option<Target<'a>> {
    if path == ROOT_PATH {
        return Some(Target::App);
    }
    let (id, identity) = parse_path(path)?;
    let frame_index = b.frames().position(|w| w.id == id)?;
    let win = b.frames().nth(frame_index)?;
    let root = win.root.as_deref()?;
    // A node that is gone is no object any more.
    let chain = match identity {
        Some(identity) => win.chain_of(identity)?,
        None => Vec::new(),
    };
    let identity = identity.unwrap_or(root.root_identity());
    let mut node: &A11yNode = root;
    let mut ancestors = Vec::new();
    for &i in &chain {
        let child = node.children.get(i)?;
        ancestors.push(node);
        node = child;
    }
    Some(Target::Node(Node {
        win,
        frame_index,
        identity,
        chain,
        node,
        ancestors,
    }))
}

fn locale() -> String {
    let lang = std::env::var("LC_ALL")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("LC_MESSAGES").ok().filter(|s| !s.is_empty()))
        .or_else(|| std::env::var("LANG").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "C".into());
    lang.split('.').next().unwrap_or("C").to_string()
}

/// The application's name: the program's file name.
fn app_name() -> String {
    std::env::args_os()
        .next()
        .and_then(|a| {
            std::path::Path::new(&a)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "stipple".into())
}

pub(super) fn ret(sig: &'static str, f: impl FnOnce(&mut Body)) -> Reply {
    let mut b = Body::new();
    f(&mut b);
    Reply::Return(sig, b.0)
}

/// The answer to `m`, a method call. Actions it asks for go to `b.actions`.
pub(super) fn answer(b: &mut Bridge, m: &Message) -> Reply {
    let iface = m.interface.as_str();
    let member = m.member.as_str();
    match (iface, member) {
        ("org.freedesktop.DBus.Peer", "Ping") => return Reply::Return("", Vec::new()),
        ("org.freedesktop.DBus.Peer", "GetMachineId") => {
            return ret("s", |r| {
                r.str("00000000000000000000000000000000");
            });
        }
        _ => {}
    }
    if m.path == "/org/a11y/atspi/cache" {
        return match member {
            // No cache: clients ask each object.
            "GetItems" => ret("a((so)(so)(so)iiassusau)", |r| {
                r.array(8, |_| {});
            }),
            _ if iface == "org.freedesktop.DBus.Introspectable" => ret("s", |r| {
                r.str("<node/>");
            }),
            _ => Reply::Error(UNKNOWN_METHOD),
        };
    }
    // The registry hands the application its id.
    if (iface, member) == (PROPERTIES, "Set") && m.path == ROOT_PATH {
        let mut a = Args::new(&m.body);
        let (i, p) = (a.str(), a.str());
        if i.as_deref() == Some(APPLICATION) && p.as_deref() == Some("Id") {
            return match a.variant_i32() {
                Some(id) => {
                    b.app_id = id;
                    Reply::Return("", Vec::new())
                }
                None => Reply::Error(INVALID_ARGS),
            };
        }
        return Reply::Error(UNKNOWN_PROPERTY);
    }
    let mut action = None;
    let reply = {
        let b: &Bridge = b;
        match resolve(b, &m.path) {
            None => Reply::Error(UNKNOWN_OBJECT),
            Some(Target::App) => app(b, m),
            Some(Target::Node(n)) => {
                let (reply, events) = node(b, &n, m);
                if let Some(events) = events {
                    action = Some((n.win.id, events));
                }
                reply
            }
        }
    };
    if let Some(a) = action {
        b.actions.push(a);
    }
    if let Reply::Error(e) = &reply {
        super::debug(format_args!("{iface}.{member} on {}: {e}", m.path));
    }
    reply
}

fn introspect(interfaces: &[&str]) -> Reply {
    let mut xml = String::from(
        "<!DOCTYPE node PUBLIC \"-//freedesktop//DTD D-BUS Object Introspection 1.0//EN\" \
         \"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd\">\n<node>\n\
         <interface name=\"org.freedesktop.DBus.Introspectable\"/>\n\
         <interface name=\"org.freedesktop.DBus.Properties\"/>\n\
         <interface name=\"org.freedesktop.DBus.Peer\"/>\n",
    );
    for i in interfaces {
        xml.push_str(&format!("<interface name=\"{i}\"/>\n"));
    }
    xml.push_str("</node>\n");
    ret("s", |r| {
        r.str(&xml);
    })
}

/// A `Properties.Get`/`GetAll` answer from a property lookup.
fn properties(m: &Message, names: &[&str], get: impl Fn(&str, &str) -> Option<Value>) -> Reply {
    let mut a = Args::new(&m.body);
    let iface = a.str().unwrap_or_default();
    match m.member.as_str() {
        "Get" => {
            let prop = a.str().unwrap_or_default();
            match get(&iface, &prop) {
                Some(v) => ret("v", |r| {
                    r.variant(&v);
                }),
                None => Reply::Error(UNKNOWN_PROPERTY),
            }
        }
        "GetAll" => ret("a{sv}", |r| {
            r.array(8, |r| {
                for name in names {
                    if let Some(v) = get(&iface, name) {
                        crate::platform::a11y::align(&mut r.0, 8);
                        r.str(name).variant(&v);
                    }
                }
            });
        }),
        _ => Reply::Error(UNKNOWN_METHOD),
    }
}

const PROPERTY_NAMES: &[&str] = &[
    "Name",
    "Description",
    "Parent",
    "ChildCount",
    "Locale",
    "AccessibleId",
    "HelpText",
    "ToolkitName",
    "Version",
    "AtspiVersion",
    "Id",
    "NActions",
    "CharacterCount",
    "CaretOffset",
    "MinimumValue",
    "MaximumValue",
    "MinimumIncrement",
    "CurrentValue",
    "Text",
    "NRows",
    "NColumns",
    "Caption",
    "Summary",
    "NSelectedRows",
    "NSelectedColumns",
    "ColumnSpan",
    "RowSpan",
    "Position",
    "Table",
];

fn app(b: &Bridge, m: &Message) -> Reply {
    let bus = b.bus.as_str();
    let frames: Vec<&Win> = b.frames().collect();
    match (m.interface.as_str(), m.member.as_str()) {
        ("org.freedesktop.DBus.Introspectable", "Introspect") => {
            introspect(&[ACCESSIBLE, APPLICATION])
        }
        (PROPERTIES, _) => properties(m, PROPERTY_NAMES, |iface, prop| match (iface, prop) {
            (ACCESSIBLE, "Name") => Some(Value::Str(app_name())),
            (ACCESSIBLE, "Description" | "AccessibleId" | "HelpText") => {
                Some(Value::Str(String::new()))
            }
            (ACCESSIBLE, "Locale") => Some(Value::Str(locale())),
            (ACCESSIBLE, "Parent") => {
                let (dbus, path) = if b.desktop.1.is_empty() {
                    (super::REGISTRY.to_string(), ROOT_PATH.to_string())
                } else {
                    b.desktop.clone()
                };
                Some(Value::Obj(dbus, path))
            }
            (ACCESSIBLE, "ChildCount") => Some(Value::I32(frames.len() as i32)),
            (APPLICATION, "ToolkitName") => Some(Value::Str("Stipple".into())),
            (APPLICATION, "Version") => Some(Value::Str(env!("CARGO_PKG_VERSION").into())),
            (APPLICATION, "AtspiVersion") => Some(Value::Str("2.1".into())),
            (APPLICATION, "Id") => Some(Value::I32(b.app_id)),
            _ => None,
        }),
        (ACCESSIBLE, member) => match member {
            "GetRole" => ret("u", |r| {
                r.u32(75); // APPLICATION
            }),
            "GetRoleName" | "GetLocalizedRoleName" => ret("s", |r| {
                r.str("application");
            }),
            "GetChildAtIndex" => {
                let i = Args::new(&m.body).i32().unwrap_or(-1);
                ret("(so)", |r| {
                    match usize::try_from(i).ok().and_then(|i| frames.get(i)) {
                        Some(w) => r.obj(bus, &node_path(w.id, None)),
                        None => r.obj(bus, NULL_PATH),
                    };
                })
            }
            "GetChildren" => ret("a(so)", |r| {
                r.array(8, |r| {
                    for w in &frames {
                        r.obj(bus, &node_path(w.id, None));
                    }
                });
            }),
            "GetIndexInParent" => ret("i", |r| {
                r.i32(-1);
            }),
            "GetRelationSet" => ret("a(ua(so))", |r| {
                r.array(8, |_| {});
            }),
            "GetState" => ret("au", |r| {
                r.array(4, |r| {
                    r.u32(0).u32(0);
                });
            }),
            "GetAttributes" => ret("a{ss}", |r| {
                r.str_dict(&[("toolkit", "Stipple")]);
            }),
            "GetApplication" => ret("(so)", |r| {
                r.obj(bus, ROOT_PATH);
            }),
            "GetInterfaces" => ret("as", |r| {
                r.strings(&[ACCESSIBLE, APPLICATION]);
            }),
            _ => Reply::Error(UNKNOWN_METHOD),
        },
        (APPLICATION, "GetLocale") => ret("s", |r| {
            r.str(&locale());
        }),
        // No peer-to-peer connection: clients stay on the bus.
        (APPLICATION, "GetApplicationBusAddress") => ret("s", |r| {
            r.str("");
        }),
        (APPLICATION, "RegisterEventListener" | "DeregisterEventListener") => {
            Reply::Return("", Vec::new())
        }
        _ => Reply::Error(UNKNOWN_METHOD),
    }
}

/// The answer to a call on a window's node, and what it has the UI thread
/// deliver (an action).
fn node(b: &Bridge, n: &Node, m: &Message) -> (Reply, Option<Action>) {
    let bus = b.bus.as_str();
    let mut args = Args::new(&m.body);
    let reply = match (m.interface.as_str(), m.member.as_str()) {
        ("org.freedesktop.DBus.Introspectable", "Introspect") => introspect(&n.interfaces()),
        (PROPERTIES, "Set") => {
            let (iface, prop) = (args.str(), args.str());
            if (iface.as_deref(), prop.as_deref()) != (Some(VALUE), Some("CurrentValue")) {
                return (Reply::Error(UNKNOWN_PROPERTY), None);
            }
            return match args.variant_f64().and_then(|v| n.set_value(v)) {
                Some(action) => (Reply::Return("", Vec::new()), Some(action)),
                None => (Reply::Error(INVALID_ARGS), None),
            };
        }
        (PROPERTIES, _) => properties(m, PROPERTY_NAMES, |iface, prop| {
            node_property(b, n, iface, prop)
        }),
        (ACCESSIBLE, member) => match member {
            "GetRole" => ret("u", |r| {
                r.u32(node_role(n.node));
            }),
            "GetRoleName" | "GetLocalizedRoleName" => ret("s", |r| {
                r.str(if node_role(n.node) == SCROLL_PANE {
                    "scroll pane"
                } else {
                    role_name(n.role())
                });
            }),
            "GetChildAtIndex" => {
                let i = args.i32().unwrap_or(-1);
                ret("(so)", |r| {
                    match usize::try_from(i)
                        .ok()
                        .filter(|&i| i < n.node.children.len())
                    {
                        Some(i) => r.obj(bus, &n.child_path(i)),
                        None => r.obj(bus, NULL_PATH),
                    };
                })
            }
            "GetChildren" => ret("a(so)", |r| {
                r.array(8, |r| {
                    for i in 0..n.node.children.len() {
                        r.obj(bus, &n.child_path(i));
                    }
                });
            }),
            "GetIndexInParent" => ret("i", |r| {
                r.i32(match n.chain.last() {
                    Some(&i) => i as i32,
                    None => n.frame_index as i32,
                });
            }),
            "GetRelationSet" => {
                let relations = relations(n);
                ret("a(ua(so))", |r| {
                    r.array(8, |r| {
                        for (kind, targets) in &relations {
                            crate::platform::a11y::align(&mut r.0, 8);
                            r.u32(*kind);
                            r.array(8, |r| {
                                for chain in targets {
                                    r.obj(bus, &n.win.path_at(chain));
                                }
                            });
                        }
                    });
                })
            }
            "GetState" => ret("au", |r| {
                let [lo, hi] = n.states();
                r.array(4, |r| {
                    r.u32(lo).u32(hi);
                });
            }),
            // A toast is a polite live region, as a web page's
            // `role="status"`; its appearing is announced too.
            "GetAttributes" => ret("a{ss}", |r| {
                if n.role() == A11yRole::Alert {
                    r.str_dict(&[
                        ("toolkit", "Stipple"),
                        ("live", "polite"),
                        ("container-live", "polite"),
                        ("atomic", "true"),
                    ]);
                } else {
                    // A tree item's depth, 1 at the top (as `aria-level`),
                    // and an item's place in its set (`aria-posinset`,
                    // `aria-setsize`), as GTK and Chromium name them.
                    let root = n.win.root.as_deref();
                    let level = root.and_then(|root| root.tree_level(&n.chain));
                    let place = root.and_then(|root| root.set_position(&n.chain));
                    let owned: Vec<(&str, String)> = level
                        .map(|l| ("level", l.to_string()))
                        .into_iter()
                        .chain(place.into_iter().flat_map(|p| {
                            [
                                ("posinset", p.position.to_string()),
                                ("setsize", p.size.to_string()),
                            ]
                        }))
                        .collect();
                    let mut items = vec![("toolkit", "Stipple")];
                    items.extend(owned.iter().map(|(k, v)| (*k, v.as_str())));
                    r.str_dict(&items);
                }
            }),
            "GetApplication" => ret("(so)", |r| {
                r.obj(bus, ROOT_PATH);
            }),
            "GetInterfaces" => ret("as", |r| {
                r.strings(&n.interfaces());
            }),
            _ => Reply::Error(UNKNOWN_METHOD),
        },
        (COMPONENT, member) => return component(bus, n, member, &mut args),
        (ACTION, member) if !n.actions().is_empty() => {
            let actions = n.actions();
            let at = |args: &mut Args| {
                args.i32()
                    .and_then(|i| usize::try_from(i).ok())
                    .and_then(|i| actions.get(i))
                    .copied()
            };
            match member {
                "GetName" | "GetLocalizedName" => {
                    let name = at(&mut args).map_or("", |(name, _)| name);
                    ret("s", |r| {
                        r.str(name);
                    })
                }
                "GetDescription" => {
                    let desc = at(&mut args).map_or("", |(_, desc)| desc);
                    ret("s", |r| {
                        r.str(desc);
                    })
                }
                "GetKeyBinding" => ret("s", |r| {
                    r.str("");
                }),
                "GetActions" => ret("a(sss)", |r| {
                    r.array(8, |r| {
                        // Each (name, description, key binding).
                        for (name, desc) in actions {
                            crate::platform::a11y::align(&mut r.0, 8);
                            r.str(name).str(desc).str("");
                        }
                    });
                }),
                "DoAction" => {
                    let events = args.i32().and_then(|i| n.do_action(i));
                    return (
                        ret("b", |r| {
                            r.bool(events.is_some());
                        }),
                        events,
                    );
                }
                _ => Reply::Error(UNKNOWN_METHOD),
            }
        }
        (TEXT, member) if text_role(n.role()) => return text_call(n, member, &mut args),
        (EDITABLE_TEXT, member) if editable(n.role()) => {
            return editable_call(n, member, &mut args);
        }
        (TABLE, member) if table::is_table(n.node) => table::table_call(bus, n, member, &mut args),
        (TABLE_CELL, member) if table::is_cell(n.node) => table::cell_call(bus, n, member),
        _ => Reply::Error(UNKNOWN_METHOD),
    };
    (reply, None)
}

fn node_property(b: &Bridge, n: &Node, iface: &str, prop: &str) -> Option<Value> {
    let text = n.text();
    Some(match (iface, prop) {
        (ACCESSIBLE, "Name") => Value::Str(n.name().to_string()),
        // A field's placeholder is the hint Orca reads after its (empty) value.
        (ACCESSIBLE, "Description" | "HelpText") => {
            Value::Str(n.node.placeholder.clone().unwrap_or_default())
        }
        (ACCESSIBLE, "AccessibleId") => Value::Str(String::new()),
        (ACCESSIBLE, "Locale") => Value::Str(locale()),
        (ACCESSIBLE, "Parent") => {
            let path = if n.chain.is_empty() {
                ROOT_PATH.to_string()
            } else {
                n.win.path_at(&n.chain[..n.chain.len() - 1])
            };
            Value::Obj(b.bus.clone(), path)
        }
        (ACCESSIBLE, "ChildCount") => Value::I32(n.node.children.len() as i32),
        (ACTION, "NActions") if !n.actions().is_empty() => Value::I32(n.actions().len() as i32),
        (TEXT, "CharacterCount") => Value::I32(text::char_count(text?)),
        (TEXT, "CaretOffset") => Value::I32(caret(n)?),
        (VALUE, "CurrentValue") => Value::F64(n.value_range()?.current),
        (VALUE, "MinimumValue") => Value::F64(n.value_range()?.min),
        (VALUE, "MaximumValue") => Value::F64(n.value_range()?.max),
        (VALUE, "MinimumIncrement") => Value::F64(n.value_range()?.step),
        (VALUE, "Text") => Value::Str(n.value_range()?.text),
        (TABLE, prop) if table::is_table(n.node) => return table::table_property(&b.bus, n, prop),
        (TABLE_CELL, prop) if table::is_cell(n.node) => {
            return table::cell_property(&b.bus, n, prop);
        }
        _ => return None,
    })
}

/// Where the caret is: where the tree says, else (a field whose name isn't
/// its text) a focused field's caret is at the end of its text (where typing
/// leaves it), and other text has none.
fn caret(n: &Node) -> Option<i32> {
    let t = n.text()?;
    Some(if let Some(c) = n.caret() {
        c
    } else if n.node.focused && editable(n.role()) {
        text::char_count(t)
    } else {
        0
    })
}

/// `AtspiRelationType`.
const RELATION_LABEL_FOR: u32 = 1;
const RELATION_LABELLED_BY: u32 = 2;
const RELATION_CONTROLLER_FOR: u32 = 3;
const RELATION_CONTROLLED_BY: u32 = 4;
const RELATION_MEMBER_OF: u32 = 5;
const RELATION_NODE_CHILD_OF: u32 = 7;
const RELATION_NODE_PARENT_OF: u32 = 8;

/// The node's relations (see `access::relations`), each with the chains of
/// the nodes it relates to in its window.
fn relations(n: &Node) -> Vec<(u32, Vec<Vec<usize>>)> {
    let Some(root) = n.win.root.as_deref() else {
        return Vec::new();
    };
    let r = root.relations(&n.chain);
    [
        (RELATION_LABELLED_BY, r.labelled_by),
        (RELATION_LABEL_FOR, r.label_for),
        (RELATION_CONTROLLER_FOR, r.controller_for),
        (RELATION_CONTROLLED_BY, r.controlled_by),
        (RELATION_MEMBER_OF, r.member_of),
        (
            RELATION_NODE_CHILD_OF,
            r.node_child_of.into_iter().collect(),
        ),
        (RELATION_NODE_PARENT_OF, r.node_parent_of),
    ]
    .into_iter()
    .filter(|(_, targets)| !targets.is_empty())
    .collect()
}

fn component(bus: &str, n: &Node, member: &str, args: &mut Args) -> (Reply, Option<Action>) {
    let reply = match member {
        "GetExtents" => {
            let (x, y, w, h) = n.extents(args.u32().unwrap_or(COORD_SCREEN));
            ret("(iiii)", |r| {
                crate::platform::a11y::align(&mut r.0, 8);
                r.i32(x).i32(y).i32(w).i32(h);
            })
        }
        "GetPosition" => {
            let (x, y, _, _) = n.extents(args.u32().unwrap_or(COORD_SCREEN));
            ret("ii", |r| {
                r.i32(x).i32(y);
            })
        }
        "GetSize" => {
            let (_, _, w, h) = n.window_rect();
            ret("ii", |r| {
                r.i32(w).i32(h);
            })
        }
        "Contains" | "GetAccessibleAtPoint" => {
            let (x, y) = (args.i32().unwrap_or(0), args.i32().unwrap_or(0));
            let coord = args.u32().unwrap_or(COORD_SCREEN);
            // The point in window pixels, then in the tree's logical ones.
            let (ox, oy) = n.offset(coord);
            let scale = n.win.scale.max(f64::MIN_POSITIVE);
            let (lx, ly) = (f64::from(x - ox) / scale, f64::from(y - oy) / scale);
            if member == "Contains" {
                let inside = contains(n.node, lx, ly);
                ret("b", |r| {
                    r.bool(inside);
                })
            } else {
                let mut chain = n.chain.clone();
                let path = if hit(n.node, lx, ly, &mut chain) {
                    n.win.path_at(&chain)
                } else {
                    NULL_PATH.to_string()
                };
                ret("(so)", |r| {
                    r.obj(bus, &path);
                })
            }
        }
        "GetLayer" => ret("u", |r| {
            // WINDOW for the frame, WIDGET for the rest.
            r.u32(if n.chain.is_empty() { 7 } else { 3 });
        }),
        "GetMDIZOrder" => ret("n", |r| {
            r.i16(0);
        }),
        "GetAlpha" => ret("d", |r| {
            r.f64(1.0);
        }),
        "GrabFocus" => {
            // Focus moves with a click, which would also activate a button:
            // only the controls a click just focuses (fields, items) take it.
            use A11yRole::*;
            let activates = matches!(
                n.role(),
                Button | MenuItem | ComboBox | CheckBox | RadioButton | Switch | Tab | ColumnHeader
            );
            let ok = n.node.focused || (focusable(n.role()) && !activates);
            let events = (ok && !n.node.focused).then(|| n.click());
            return (
                ret("b", |r| {
                    r.bool(ok);
                }),
                events,
            );
        }
        // Scroll the node into view in the scroll container around it
        // (whatever the type asks for: the least movement that shows it).
        "ScrollTo" | "ScrollToPoint" => {
            let inside = n.ancestors.iter().any(|a| a.scroll.is_some());
            let moves = n
                .win
                .root
                .as_deref()
                .and_then(|root| root.scroll_into_view_events(&n.chain));
            return (
                ret("b", |r| {
                    r.bool(inside);
                }),
                moves.map(|_| n.act(Op::Reveal)),
            );
        }
        "SetExtents" | "SetPosition" | "SetSize" => ret("b", |r| {
            r.bool(false);
        }),
        _ => Reply::Error(UNKNOWN_METHOD),
    };
    (reply, None)
}

fn contains(n: &A11yNode, x: f64, y: f64) -> bool {
    let (nx, ny, w, h) = n.bounds;
    x >= nx && y >= ny && x < nx + w && y < ny + h
}

/// The deepest descendant of `n` under `(x, y)`, the last painted first;
/// `chain` is extended to it. False when no child is there.
fn hit(n: &A11yNode, x: f64, y: f64, chain: &mut Vec<usize>) -> bool {
    for (i, c) in n.children.iter().enumerate().rev() {
        if contains(c, x, y) {
            chain.push(i);
            hit(c, x, y, chain);
            return true;
        }
    }
    false
}

fn text_call(n: &Node, member: &str, args: &mut Args) -> (Reply, Option<Action>) {
    let t = n.text().unwrap_or_default();
    let selected = n.selection();
    // The selection calls know of one selection, number 0.
    let answer = |events: Option<Action>| {
        let ok = events.is_some();
        (
            ret("b", |r| {
                r.bool(ok);
            }),
            events,
        )
    };
    match member {
        "SetCaretOffset" => {
            let o = args.i32().unwrap_or(0);
            return answer(n.select(o, o));
        }
        "SetSelection" => {
            let (i, s, e) = (args.i32(), args.i32(), args.i32());
            let events = match (i, s, e) {
                (Some(0), Some(s), Some(e)) => n.select(s, e),
                _ => None,
            };
            return answer(events);
        }
        "AddSelection" => {
            let (s, e) = (args.i32().unwrap_or(0), args.i32().unwrap_or(0));
            return answer(selected.is_none().then(|| n.select(s, e)).flatten());
        }
        "RemoveSelection" => {
            let events = match (args.i32(), selected, n.caret()) {
                (Some(0), Some(_), Some(c)) => n.select(c, c),
                _ => None,
            };
            return answer(events);
        }
        "GetNSelections" => {
            return (
                ret("i", |r| {
                    r.i32(i32::from(selected.is_some()));
                }),
                None,
            );
        }
        "GetSelection" => {
            let (s, e) = match args.i32() {
                Some(0) => selected.unwrap_or((0, 0)),
                _ => (0, 0),
            };
            return (
                ret("ii", |r| {
                    r.i32(s).i32(e);
                }),
                None,
            );
        }
        _ => {}
    }
    (text_read(n, t, member, args), None)
}

/// The `Text` calls that only read.
fn text_read(n: &Node, t: &str, member: &str, args: &mut Args) -> Reply {
    let count = text::char_count(t);
    let sii = |(s, a, b): (String, i32, i32)| {
        ret("sii", move |r| {
            r.str(&s).i32(a).i32(b);
        })
    };
    // A character's box: the node's split evenly.
    let char_box = |offset: i32, coord: u32| {
        let (x, y, w, h) = n.extents(coord);
        let per = if count > 0 { w / count } else { 0 };
        (x + per * offset.clamp(0, count), y, per, h)
    };
    match member {
        "GetText" => {
            let (s, e) = (args.i32().unwrap_or(0), args.i32().unwrap_or(-1));
            ret("s", |r| {
                r.str(&text::slice(t, s, e));
            })
        }
        "GetCharacterAtOffset" => {
            let c = text::char_at(t, args.i32().unwrap_or(0));
            ret("i", |r| {
                r.i32(c);
            })
        }
        "GetTextAtOffset" | "GetTextBeforeOffset" | "GetTextAfterOffset" => {
            let (o, kind) = (args.i32().unwrap_or(0), args.u32().unwrap_or(0));
            let which = match member {
                "GetTextBeforeOffset" => Which::Before,
                "GetTextAfterOffset" => Which::After,
                _ => Which::At,
            };
            sii(text::text_at(t, o, kind, which))
        }
        "GetStringAtOffset" => {
            let (o, g) = (args.i32().unwrap_or(0), args.u32().unwrap_or(0));
            sii(text::string_at(t, o, g))
        }
        "ScrollSubstringTo" | "ScrollSubstringToPoint" => ret("b", |r| {
            r.bool(false);
        }),
        // Text attributes: the node's runs (see `attrs`).
        "GetAttributeValue" => {
            let o = args.i32().unwrap_or(0);
            let v = super::attrs::value_at(n.node, o, &args.str().unwrap_or_default());
            ret("s", |r| {
                r.str(&v);
            })
        }
        "GetAttributes" | "GetAttributeRun" => {
            let o = args.i32().unwrap_or(0);
            // `GetAttributeRun`'s includeDefaults (`GetAttributes` has none).
            let with = member == "GetAttributeRun" && args.u32().unwrap_or(0) != 0;
            let (a, s, e) = super::attrs::run_at(n.node, o, with);
            ret("a{ss}ii", |r| {
                r.str_dict(&super::attrs::pairs(&a)).i32(s).i32(e);
            })
        }
        "GetDefaultAttributes" | "GetDefaultAttributeSet" => {
            let d = super::attrs::defaults(n.node);
            ret("a{ss}", |r| {
                r.str_dict(&super::attrs::pairs(&d));
            })
        }
        "GetCharacterExtents" => {
            let (o, coord) = (args.i32().unwrap_or(0), args.u32().unwrap_or(0));
            let (x, y, w, h) = char_box(o, coord);
            ret("iiii", |r| {
                r.i32(x).i32(y).i32(w).i32(h);
            })
        }
        "GetRangeExtents" => {
            let (s, e) = (args.i32().unwrap_or(0), args.i32().unwrap_or(0));
            let coord = args.u32().unwrap_or(0);
            let (x, y, _, h) = char_box(s, coord);
            let (x2, _, _, _) = char_box(e, coord);
            ret("iiii", |r| {
                r.i32(x).i32(y).i32(x2 - x).i32(h);
            })
        }
        "GetOffsetAtPoint" => {
            let (x, y) = (args.i32().unwrap_or(0), args.i32().unwrap_or(0));
            let coord = args.u32().unwrap_or(0);
            let (nx, ny, w, h) = n.extents(coord);
            let inside = x >= nx && y >= ny && x < nx + w && y < ny + h;
            let at = if inside && w > 0 {
                (i64::from(x - nx) * i64::from(count) / i64::from(w)) as i32
            } else {
                -1
            };
            ret("i", |r| {
                r.i32(at);
            })
        }
        "GetBoundedRanges" => ret("a(iisv)", |r| {
            r.array(8, |_| {});
        }),
        _ => Reply::Error(UNKNOWN_METHOD),
    }
}

/// `EditableText`: edits become a new text for the field, typed in through
/// the input-method path (the field's whole text replaced).
fn editable_call(n: &Node, member: &str, args: &mut Args) -> (Reply, Option<Action>) {
    let t = n.node.name.as_str();
    // A password field's name never carries its text, so only replacing all
    // of it is exact.
    let knows_text = n.role() != A11yRole::PasswordField;
    let new = match member {
        "SetTextContents" => args.str(),
        "InsertText" if knows_text => {
            let (at, s, len) = (args.i32(), args.str(), args.i32());
            match (at, s, len) {
                (Some(at), Some(s), Some(len)) => {
                    let s: String = if len >= 0 {
                        s.chars().take(len as usize).collect()
                    } else {
                        s
                    };
                    let at = at.clamp(0, text::char_count(t));
                    Some(text::slice(t, 0, at) + &s + &text::slice(t, at, -1))
                }
                _ => None,
            }
        }
        "DeleteText" if knows_text => match (args.i32(), args.i32()) {
            (Some(s), Some(e)) if s <= e || e < 0 => {
                Some(text::slice(t, 0, s) + &text::slice(t, e.max(s), -1))
            }
            _ => None,
        },
        "CopyText" => return (Reply::Return("", Vec::new()), None),
        "InsertText" | "DeleteText" | "CutText" | "PasteText" => None,
        _ => return (Reply::Error(UNKNOWN_METHOD), None),
    };
    let events = new.map(|s| n.set_text(&s));
    let ok = events.is_some();
    (
        ret("b", |r| {
            r.bool(ok);
        }),
        events,
    )
}

/// The role's name, as `GetRoleName` gives it.
fn role_name(r: A11yRole) -> &'static str {
    use A11yRole::*;
    match r {
        Window => "frame",
        Group => "panel",
        Button => "push button",
        TextField => "entry",
        Text => "label",
        List => "list",
        ListItem => "list item",
        Table => "table",
        Row => "table row",
        Cell => "table cell",
        ColumnHeader => "table column header",
        Tree => "tree",
        TreeItem => "tree item",
        MenuBar => "menu bar",
        Menu => "menu",
        MenuItem => "menu item",
        ComboBox => "combo box",
        SpinButton => "spin button",
        CheckBox => "check box",
        RadioButton => "radio button",
        Switch => "toggle button",
        Splitter => "split pane",
        Slider => "slider",
        ProgressBar => "progress bar",
        Toolbar => "tool bar",
        Separator => "separator",
        Alert => "notification",
        TabList => "page tab list",
        Tab => "page tab",
        PasswordField => "password text",
        Dialog => "dialog",
        ScrollBar => "scroll bar",
    }
}
