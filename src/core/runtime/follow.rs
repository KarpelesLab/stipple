//! Following an element from one build to the next, for what a window keeps
//! between builds by the handles a build hands out: the keyboard focus (a
//! [`FocusId`](super::FocusId)), the control pressed or hovered (an
//! [`ActionId`](super::ActionId)), the slider dragged, the text being
//! selected, the drag source, the field composing input-method text, the
//! context menu open.
//!
//! A handle is numbered in the order the view registered its handler, so it
//! names whichever element registered as many before it: rows inserted
//! above the focused one, or a control appearing before it, would hand the
//! focus (the press, the drag, the composition) to the element now holding
//! that number. Instead, the node that carried the handle in the tree it
//! was handed out in gives its element's identity (its
//! [key](crate::core::Element::key), else its path below its nearest keyed
//! element: see `docs/animation.md`, *Element identity*), and the node with
//! that identity in the new tree gives the handle it carries now. An
//! element that is gone, or no longer takes that kind of handle (a button
//! disabled), gives none: what was on it is dropped, as the platforms drop
//! the focus of a control that goes away, rather than handed to the element
//! now in its place.

use super::LayoutNode;
use crate::core::ElementKey;
use crate::core::element::{Element, ElementKind};

/// A node told apart across builds: its element's identity, and which of the
/// nodes with that identity it is in tree order (two elements given one key
/// share one).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Who {
    identity: ElementKey,
    nth: usize,
}

impl Who {
    /// Who the first node `pred` accepts in `tree` is (in tree order, the
    /// ghosts of elements leaving left out). `None` when no node does, or
    /// the node has no identity (one laid out from an element the app didn't
    /// build, as a modal's scrim).
    pub(crate) fn of(tree: &LayoutNode, pred: &dyn Fn(&LayoutNode) -> bool) -> Option<Who> {
        let node = first(tree, pred)?;
        let identity = node.identity?;
        let mut nth = 0;
        count_before(tree, node, identity, &mut nth);
        Some(Who { identity, nth })
    }

    /// Its element's identity.
    pub(crate) fn identity(self) -> ElementKey {
        self.identity
    }

    /// The node in `tree` that is this one, if it is there.
    pub(crate) fn find(self, tree: &LayoutNode) -> Option<&LayoutNode> {
        let mut left = self.nth;
        nth_with(tree, self.identity, &mut left)
    }
}

/// The first node `pred` accepts, in tree order, ghosts left out.
fn first<'a>(node: &'a LayoutNode, pred: &dyn Fn(&LayoutNode) -> bool) -> Option<&'a LayoutNode> {
    if node.ghost {
        return None;
    }
    if pred(node) {
        return Some(node);
    }
    node.children.iter().find_map(|c| first(c, pred))
}

/// Count into `n` the nodes with `identity` before `target` in tree order.
/// Returns whether `target` was reached.
fn count_before(node: &LayoutNode, target: &LayoutNode, id: ElementKey, n: &mut usize) -> bool {
    if node.ghost {
        return false;
    }
    if std::ptr::eq(node, target) {
        return true;
    }
    if node.identity == Some(id) {
        *n += 1;
    }
    node.children.iter().any(|c| count_before(c, target, id, n))
}

/// The node with `identity` after `left` others with it, in tree order.
fn nth_with<'a>(node: &'a LayoutNode, id: ElementKey, left: &mut usize) -> Option<&'a LayoutNode> {
    if node.ghost {
        return None;
    }
    if node.identity == Some(id) {
        if *left == 0 {
            return Some(node);
        }
        *left -= 1;
    }
    node.children.iter().find_map(|c| nth_with(c, id, left))
}

/// What became of a handle from one tree to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Followed<T> {
    /// Its element is in the new tree, with this handle (maybe the same).
    Moved(T),
    /// Its element is gone, or takes no handle of that kind now.
    Gone,
    /// It can't be told: no node of the old tree carries it, or that node
    /// has no identity. It is kept as it was.
    Unknown,
}

/// Where the handles of the tree before (`old`) went in the tree just built
/// (`new`).
#[derive(Clone, Copy)]
pub(crate) struct Follow<'a> {
    pub(crate) old: &'a LayoutNode,
    pub(crate) new: &'a LayoutNode,
}

impl Follow<'_> {
    /// What became of handle `id`, which `get` reads off a node.
    pub(crate) fn follow<T: Copy + PartialEq>(
        &self,
        id: T,
        get: impl Fn(&LayoutNode) -> Option<T>,
    ) -> Followed<T> {
        let Some(who) = Who::of(self.old, &|n| get(n) == Some(id)) else {
            return Followed::Unknown;
        };
        match who.find(self.new).and_then(get) {
            Some(now) => Followed::Moved(now),
            None => Followed::Gone,
        }
    }

    /// Handle `id`'s element's handle in the new tree: the one it carries
    /// now, `None` once it is gone, `id` itself when that can't be told.
    pub(crate) fn id<T: Copy + PartialEq>(
        &self,
        id: T,
        get: impl Fn(&LayoutNode) -> Option<T>,
    ) -> Option<T> {
        match self.follow(id, get) {
            Followed::Moved(now) => Some(now),
            Followed::Gone => None,
            Followed::Unknown => Some(id),
        }
    }

    /// [`id`](Self::id) for a handle that may be unset.
    pub(crate) fn opt<T: Copy + PartialEq>(
        &self,
        id: Option<T>,
        get: impl Fn(&LayoutNode) -> Option<T>,
    ) -> Option<T> {
        id.and_then(|id| self.id(id, get))
    }
}

/// The element of `el` (which is `id`, as lowering it would make it) whose
/// identity is `identity`, before the tree is lowered: worked out as lowering
/// does (an element's key, else its place under its parent), so the view's
/// tree can be searched while the frame is still being declared (the open
/// context menu's element, whose menu is declared with the frame).
pub(crate) fn element_with(el: &Element, id: ElementKey, identity: ElementKey) -> Option<&Element> {
    let id = el.reactive.as_ref().and_then(|r| r.key).unwrap_or(id);
    if id == identity {
        return Some(el);
    }
    match &el.kind {
        ElementKind::Stack { children, .. }
        | ElementKind::Grid { children, .. }
        | ElementKind::Layers { children, .. } => children
            .iter()
            .enumerate()
            .find_map(|(i, c)| element_with(c, ElementKey::child(id, i), identity)),
        _ => None,
    }
}

/// Give `el` and everything in it their identities, as the app does before
/// laying a frame out (a test's tree laid out with `layout` alone has none).
#[cfg(test)]
pub(crate) fn lower(el: &mut Element) {
    let states = std::collections::HashMap::new();
    let mut transitions = crate::core::transition::Transitions::default();
    let mut r = crate::core::interact::Resolver {
        states: &states,
        transitions: &mut transitions,
        watch: Default::default(),
        styled_actions: Vec::new(),
        styled_drops: Vec::new(),
        presence: Default::default(),
        anchors: Default::default(),
    };
    r.resolve(el, ElementKey::root(0));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Cx, FocusId, layout};
    use crate::geometry::Rect;
    use crate::layout::Axis;
    use crate::render::Color;
    use crate::style::Theme;

    fn text(s: &str) -> Element {
        Element::text(s, 14.0, Color::rgb(0, 0, 0))
    }

    /// Lay `el` out as the app does: identities given, then layout.
    fn lowered(mut el: Element) -> LayoutNode {
        lower(&mut el);
        layout(&el, Rect::from_xywh(0.0, 0.0, 300.0, 600.0), None)
    }

    /// A column of fields named `names`, each keyed by its name when
    /// `keyed`, and the focus each got.
    fn fields(names: &[&str], keyed: bool) -> (LayoutNode, Vec<FocusId>) {
        let theme = Theme::light();
        let mut cx: Cx<()> = Cx::new(&theme);
        let rows = names
            .iter()
            .map(|&name| {
                let row = text(name).height(20.0).on_key(&mut cx, |_, _| {});
                if keyed { row.key(name) } else { row }
            })
            .collect();
        let tree = lowered(Element::stack(Axis::Vertical, rows));
        let mut ids = Vec::new();
        collect(&tree, &mut ids);
        (tree, ids)
    }

    fn collect(n: &LayoutNode, out: &mut Vec<FocusId>) {
        out.extend(n.focus);
        for c in &n.children {
            collect(c, out);
        }
    }

    #[test]
    fn a_keyed_element_keeps_its_handle_through_rows_inserted_above() {
        let (old, was) = fields(&["b", "c"], true);
        let (new, is) = fields(&["a", "b", "c"], true);
        let follow = Follow {
            old: &old,
            new: &new,
        };
        // "c" had the second focus and has the third now; by number the
        // second is "b"'s.
        assert_eq!(follow.follow(was[1], |n| n.focus), Followed::Moved(is[2]));
        assert_eq!(was[1], is[1]);
    }

    #[test]
    fn an_unkeyed_element_is_its_place() {
        let (old, was) = fields(&["b", "c"], false);
        let (new, is) = fields(&["a", "b", "c"], false);
        let follow = Follow {
            old: &old,
            new: &new,
        };
        // Its identity is its place: the second row's is the second row's.
        assert_eq!(follow.id(was[1], |n| n.focus), Some(is[1]));
    }

    #[test]
    fn an_element_gone_or_without_the_handle_gives_none() {
        let (old, was) = fields(&["a", "b", "c"], true);
        let (new, _) = fields(&["a", "c"], true);
        let follow = Follow {
            old: &old,
            new: &new,
        };
        assert_eq!(follow.follow(was[1], |n| n.focus), Followed::Gone);
        assert_eq!(follow.id(was[1], |n| n.focus), None);
        // A handle no node had is kept.
        assert_eq!(follow.id(FocusId(99), |n| n.focus), Some(FocusId(99)));
        assert_eq!(follow.follow(FocusId(99), |n| n.focus), Followed::Unknown);
        // "b" is still there, but takes no focus now.
        let plain = lowered(Element::stack(
            Axis::Vertical,
            vec![text("a").key("a"), text("b").key("b"), text("c").key("c")],
        ));
        let follow = Follow {
            old: &old,
            new: &plain,
        };
        assert_eq!(follow.follow(was[1], |n| n.focus), Followed::Gone);
    }

    #[test]
    fn two_elements_of_one_key_are_told_apart_in_order() {
        let theme = Theme::light();
        let build = |extra: bool| {
            let mut cx: Cx<()> = Cx::new(&theme);
            let mut rows = Vec::new();
            if extra {
                rows.push(text("x").on_key(&mut cx, |_, _| {}).key("x"));
            }
            for name in ["one", "two"] {
                rows.push(text(name).on_key(&mut cx, |_, _| {}).key("same"));
            }
            let tree = lowered(Element::stack(Axis::Vertical, rows));
            let mut ids = Vec::new();
            collect(&tree, &mut ids);
            (tree, ids)
        };
        let (old, was) = build(false);
        let (new, is) = build(true);
        let follow = Follow {
            old: &old,
            new: &new,
        };
        assert_eq!(follow.id(was[1], |n| n.focus), Some(is[2]));
        assert_eq!(follow.id(was[0], |n| n.focus), Some(is[1]));
    }

    #[test]
    fn an_element_is_found_by_identity_before_lowering() {
        let el = || {
            Element::stack(
                Axis::Vertical,
                vec![
                    text("top"),
                    Element::stack(Axis::Vertical, vec![text("inner")]).key("box"),
                ],
            )
        };
        let tree = lowered(el());
        let inner = Who::of(&tree, &|n| {
            matches!(&n.content, crate::core::NodeContent::Text { text, .. } if text == "inner")
        })
        .unwrap();
        let unlowered = el();
        let found = element_with(&unlowered, ElementKey::root(0), inner.identity).unwrap();
        assert!(matches!(&found.kind, ElementKind::Text { text, .. } if text == "inner"));
        assert!(element_with(&unlowered, ElementKey::root(0), ElementKey::new("none")).is_none());
    }
}
