//! The AT-SPI events a tree swap raises: what changed between the tree a
//! screen reader last saw and the new one, node by node, each paired with
//! the node of the same identity under the same parent (as their object
//! paths name them): a row inserted above others adds a child to their
//! list, and changes nothing of the rows it moved down.

use super::marshal::Value;
use super::{node_path, text_role};
use crate::platform::access::{A11yNode, pair_children};

pub(super) const OBJECT: &str = "org.a11y.atspi.Event.Object";
pub(super) const WINDOW: &str = "org.a11y.atspi.Event.Window";
pub(super) const FOCUS: &str = "org.a11y.atspi.Event.Focus";

/// One AT-SPI event: a signal on the object at `path`, with the
/// `(kind, detail1, detail2, any_data)` every AT-SPI event carries.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Signal {
    pub(super) path: String,
    pub(super) interface: &'static str,
    pub(super) member: &'static str,
    pub(super) kind: String,
    pub(super) detail1: i32,
    pub(super) detail2: i32,
    /// An object reference here names a path only: the bus name (ours) is
    /// filled in when it is sent.
    pub(super) any: Value,
}

impl Signal {
    pub(super) fn new(path: String, interface: &'static str, member: &'static str) -> Self {
        Self {
            path,
            interface,
            member,
            kind: String::new(),
            detail1: 0,
            detail2: 0,
            any: Value::I32(0),
        }
    }

    pub(super) fn kind(mut self, kind: &str) -> Self {
        self.kind = kind.to_string();
        self
    }

    pub(super) fn details(mut self, d1: i32, d2: i32) -> Self {
        self.detail1 = d1;
        self.detail2 = d2;
        self
    }

    pub(super) fn any(mut self, any: Value) -> Self {
        self.any = any;
        self
    }
}

/// `object:state-changed:{state}` on `path`.
pub(super) fn state(path: String, state: &str, on: bool) -> Signal {
    Signal::new(path, OBJECT, "StateChanged")
        .kind(state)
        .details(i32::from(on), 0)
}

/// The focus moving to the node at `path`: its `state-changed:focused` and
/// the `focus:` event.
pub(super) fn focus(path: String) -> [Signal; 2] {
    [
        state(path.clone(), "focused", true),
        Signal::new(path, FOCUS, "Focus"),
    ]
}

/// The structural path of the focused node, if any.
fn focused_chain(node: &A11yNode, chain: &mut Vec<usize>) -> bool {
    if node.focused {
        return true;
    }
    for (i, c) in node.children.iter().enumerate() {
        chain.push(i);
        if focused_chain(c, chain) {
            return true;
        }
        chain.pop();
    }
    false
}

pub(super) fn focused(node: &A11yNode) -> Option<Vec<usize>> {
    let mut chain = Vec::new();
    focused_chain(node, &mut chain).then_some(chain)
}

/// The object path of the node at `chain` under `root`, in window `win`.
fn path_at(win: u64, root: &A11yNode, chain: &[usize]) -> String {
    if chain.is_empty() {
        return node_path(win, None);
    }
    node_path(win, root.identity_at(chain))
}

/// The events going from `old` to `new` in window `win`. Nodes are paired
/// by identity under each parent, as their object paths name them.
pub(super) fn diff(win: u64, old: &A11yNode, new: &A11yNode) -> Vec<Signal> {
    let mut out = Vec::new();
    walk(win, old, new, None, &mut out);
    // A toast that appeared is announced (`object:announcement`, polite, with
    // its message), as GTK does for `gtk_accessible_announce`.
    for (chain, text) in new.alert_paths_new_since(Some(old)) {
        out.push(announcement(path_at(win, new, &chain), text));
    }
    // Focus moved when another node has it (not the one that had it, moved).
    let was = focused(old).map(|c| (old.identity_at(&c), path_at(win, old, &c)));
    let is = focused(new).map(|c| (new.identity_at(&c), path_at(win, new, &c)));
    if was.as_ref().map(|w| w.0) != is.as_ref().map(|i| i.0) {
        if let Some((_, path)) = was {
            out.push(state(path, "focused", false));
        }
        if let Some((_, path)) = is {
            out.extend(focus(path));
        }
    }
    out
}

/// The events of `old` becoming `new`, a node of identity `id` (`None`: the
/// root, the window's frame), then of their children.
fn walk(win: u64, old: &A11yNode, new: &A11yNode, id: Option<u64>, out: &mut Vec<Signal>) {
    let here = node_path(win, id);
    let path = || here.clone();
    let own = id.unwrap_or(new.root_identity());
    if super::node_role(old) != super::node_role(new) {
        out.push(
            Signal::new(path(), OBJECT, "PropertyChange")
                .kind("accessible-role")
                .any(Value::U32(super::node_role(new))),
        );
    }
    // A scroll container's value is its offset.
    if let Some(s) = new.scroll
        && old
            .scroll
            .is_none_or(|o| (o.offset - s.offset).abs() > 0.5 || (o.max - s.max).abs() > 0.5)
    {
        out.push(
            Signal::new(path(), OBJECT, "PropertyChange")
                .kind("accessible-value")
                .any(Value::F64(s.offset)),
        );
    }
    // A slider's, progress bar's or spin button's value moved.
    if let Some(r) = new.range
        && old.range.is_none_or(|o| o.value != r.value)
    {
        out.push(
            Signal::new(path(), OBJECT, "PropertyChange")
                .kind("accessible-value")
                .any(Value::F64(r.value)),
        );
    }
    if old.name != new.name {
        out.push(
            Signal::new(path(), OBJECT, "PropertyChange")
                .kind("accessible-name")
                .any(Value::Str(new.name.clone())),
        );
        if text_role(new.role) && text_role(old.role) {
            let (at, deleted, inserted) = super::text::change(&old.name, &new.name);
            for (kind, s) in [("delete", deleted), ("insert", inserted)] {
                if !s.is_empty() {
                    let len = super::text::char_count(&s);
                    out.push(
                        Signal::new(path(), OBJECT, "TextChanged")
                            .kind(kind)
                            .details(at, len)
                            .any(Value::Str(s)),
                    );
                }
            }
        }
    }
    if text_role(new.role) {
        out.extend(caret_events(here.clone(), old, new));
    }
    for (name, was, is) in [
        (
            "checked",
            old.checked == Some(true),
            new.checked == Some(true),
        ),
        ("selected", old.selected, new.selected),
        (
            "expanded",
            old.expanded == Some(true),
            new.expanded == Some(true),
        ),
    ] {
        if was != is {
            out.push(state(path(), name, is));
        }
    }
    let (pairs, _) = pair_children(old, new, own);
    for &(i, j, child) in &pairs {
        walk(win, &old.children[i], &new.children[j], Some(child), out);
    }
    // The children that went, removed from the end first, then those that
    // came, in order; a client's cached list of children follows. Children
    // both have that moved past one another went and came.
    let was: Vec<u64> = old.child_identities(own).collect();
    let is: Vec<u64> = new.child_identities(own).collect();
    let kept: Vec<u64> = pairs.iter().map(|p| p.2).collect();
    let stayed: Vec<u64> = was.iter().copied().filter(|w| kept.contains(w)).collect();
    let in_order = stayed == kept;
    let gone = |id: &u64| !in_order || !kept.contains(id);
    for (i, &child) in was.iter().enumerate().rev().filter(|(_, id)| gone(id)) {
        out.push(children_changed(
            path(),
            "remove",
            i,
            node_path(win, Some(child)),
        ));
    }
    for (j, &child) in is.iter().enumerate().filter(|(_, id)| gone(id)) {
        out.push(children_changed(
            path(),
            "add",
            j,
            node_path(win, Some(child)),
        ));
    }
}

/// The caret and selection of a field, as character offsets.
fn text_state(n: &A11yNode) -> (Option<i32>, Option<(i32, i32)>) {
    let at = |b: usize| super::text::char_offset(&n.name, b);
    (
        n.caret.map(at),
        n.text_selection.map(|(s, e)| (at(s), at(e))),
    )
}

/// `object:text-caret-moved` (to the new offset) and
/// `object:text-selection-changed` when a field's caret or selection moved.
fn caret_events(path: String, old: &A11yNode, new: &A11yNode) -> Vec<Signal> {
    let (was_caret, was_sel) = text_state(old);
    let (caret, sel) = text_state(new);
    let mut out = Vec::new();
    if let Some(c) = caret
        && was_caret != caret
    {
        out.push(Signal::new(path.clone(), OBJECT, "TextCaretMoved").details(c, 0));
    }
    if was_sel != sel {
        out.push(Signal::new(path, OBJECT, "TextSelectionChanged"));
    }
    out
}

/// `AtspiLive`: how urgently an announcement is spoken.
const LIVE_POLITE: i32 = 1;

/// `object:announcement` of `text` from the node at `path`.
pub(super) fn announcement(path: String, text: String) -> Signal {
    Signal::new(path, OBJECT, "Announcement")
        .details(LIVE_POLITE, 0)
        .any(Value::Str(text))
}

/// `object:children-changed:{add,remove}` on `parent` for the child at
/// `index`.
pub(super) fn children_changed(parent: String, kind: &str, index: usize, child: String) -> Signal {
    Signal::new(parent, OBJECT, "ChildrenChanged")
        .kind(kind)
        .details(index as i32, 0)
        .any(Value::Obj(String::new(), child))
}
