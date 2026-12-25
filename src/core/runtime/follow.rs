//! Following an element from one build to the next, for what a window keeps
//! between builds by the handles a build hands out: the keyboard focus (a
//! [`FocusId`](super::FocusId)), the control pressed or hovered (an
//! [`ActionId`](super::ActionId)), the slider dragged, the text being
//! selected, the drag source, the field composing input-method text, the
//! context menu open, the scroll containers' offsets.
//!
//! A handle is numbered in the order the view registered its handler, so it
//! names whichever element registered as many before it: rows inserted
//! above the focused one, or a control appearing before it, would hand the
//! focus (the press, the drag, the composition) to the element now holding
//! that number. Instead, the node that carried the handle in the tree it
//! was handed out in gives its element's identity (its
//! [key](crate::core::Element::key), else its path below its nearest keyed
//! element: see `docs/animation.md`, *Element identity*), and the node with
//! that identity in the new tree gives the handle it carries now.
//!
//! When that finds nothing (the element is gone, or no longer takes that
//! kind of handle), what happens depends on what is held, and on whether
//! the identity has a key in it:
//!
//! - [`Follow::id`]: the handle is dropped, rather than handed to the
//!   element now in its place. For what a wrong element would do harm with
//!   and losing costs little: a press (it would click another control), a
//!   drag, a hover, an open context menu.
//! - [`Follow::kept`]: for what losing would drop the user's work or a live
//!   control (the focus, a composition, a scroll position). An identity with
//!   no key in it (on the element or above it) is its place alone, which
//!   something appearing before it among its unkeyed siblings or ancestors
//!   changes (an error label above an unkeyed form): where that place finds
//!   nothing that takes the handle, or where a node along its path gained
//!   or lost children (the place may be another element's now), the element
//!   now holding the same number takes it, as before identities, when there
//!   is one. A keyed element that is gone takes it with it.

use std::collections::{HashMap, HashSet};

use super::{LayoutNode, ScrollId};
use crate::core::ElementKey;
use crate::core::element::{Element, ElementKind};

/// A node told apart across builds: its element's identity, which of the
/// nodes with that identity it is in tree order (two elements given one key
/// share one), and whether the identity has a key in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Who {
    identity: ElementKey,
    nth: usize,
    /// The element, or one around it, is keyed: its identity doesn't change
    /// with what appears before it outside that keyed element. Else it is
    /// its place in the tree alone.
    keyed: bool,
}

impl Who {
    /// Who the first node `pred` accepts in `tree` is (in tree order, the
    /// ghosts of elements leaving left out). `None` when no node does, or
    /// the node has no identity (one laid out from an element the app didn't
    /// build, as a modal's scrim).
    pub(crate) fn of(tree: &LayoutNode, pred: &dyn Fn(&LayoutNode) -> bool) -> Option<Who> {
        let (node, keyed) = first(tree, pred, false)?;
        Self::at(tree, node, keyed)
    }

    /// Who `node`, a node of `tree` under keyed elements or not (`keyed`),
    /// is.
    fn at(tree: &LayoutNode, node: &LayoutNode, keyed: bool) -> Option<Who> {
        let identity = node.identity?;
        let mut nth = 0;
        count_before(tree, node, identity, &mut nth);
        Some(Who {
            identity,
            nth,
            keyed,
        })
    }

    /// Its element's identity.
    pub(crate) fn identity(self) -> ElementKey {
        self.identity
    }

    /// Whether its identity has a key in it (its element's, or one's
    /// around it): else it is its place alone.
    pub(crate) fn keyed(self) -> bool {
        self.keyed
    }

    /// Whether `other` is the same node (the same identity, the same one of
    /// the nodes with it).
    pub(crate) fn same(self, other: Who) -> bool {
        (self.identity, self.nth) == (other.identity, other.nth)
    }

    /// The node in `tree` that is this one, if it is there.
    pub(crate) fn find(self, tree: &LayoutNode) -> Option<&LayoutNode> {
        let mut left = self.nth;
        nth_with(tree, self.identity, &mut left)
    }
}

/// The first node `pred` accepts, in tree order, ghosts left out, and
/// whether it or a node around it is keyed (`keyed` for those above
/// `node`).
fn first<'a>(
    node: &'a LayoutNode,
    pred: &dyn Fn(&LayoutNode) -> bool,
    keyed: bool,
) -> Option<(&'a LayoutNode, bool)> {
    if node.ghost {
        return None;
    }
    let keyed = keyed || node.keyed;
    if pred(node) {
        return Some((node, keyed));
    }
    node.children.iter().find_map(|c| first(c, pred, keyed))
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
    /// Its element wasn't found by an identity that is its place alone,
    /// and an element of the new tree has the same handle: the one it is
    /// taken to be (see [`Follow::kept`]).
    Numbered(T),
    /// Its element is gone, or takes no handle of that kind now.
    Gone,
    /// It can't be told: no node of the old tree carries it, or that node
    /// has no identity. It is kept as it was.
    Unknown,
}

impl<T> Followed<T> {
    /// The handle it has now: `None` once gone, `id` for one that can't be
    /// told.
    fn or(self, id: T) -> Option<T> {
        match self {
            Followed::Moved(now) | Followed::Numbered(now) => Some(now),
            Followed::Gone => None,
            Followed::Unknown => Some(id),
        }
    }
}

/// A walk's way to a node, which is what telling where the node is takes:
/// the identity of each node the walk passed before it, in tree order
/// (ghosts left out), and the path to it from the root, each node with how
/// many the walk had passed before it. One walk over the tree gives it, and
/// the rest is counting along it: the scroll containers are marked every
/// frame, the focus and the pointer's controls followed.
#[derive(Default)]
struct Trail<'a> {
    ids: Vec<Option<ElementKey>>,
    chain: Vec<(&'a LayoutNode, usize)>,
}

impl<'a> Trail<'a> {
    /// The trail from `node` to the first node `pred` accepts, in tree
    /// order, ghosts left out.
    fn to(node: &'a LayoutNode, pred: &impl Fn(&LayoutNode) -> bool) -> Option<Self> {
        fn walk<'a>(
            node: &'a LayoutNode,
            pred: &impl Fn(&LayoutNode) -> bool,
            trail: &mut Trail<'a>,
        ) -> bool {
            if node.ghost {
                return false;
            }
            trail.chain.push((node, trail.ids.len()));
            if pred(node) {
                return true;
            }
            trail.ids.push(node.identity);
            if node.children.iter().any(|c| walk(c, pred, trail)) {
                return true;
            }
            trail.chain.pop();
            false
        }
        let mut trail = Trail::default();
        walk(node, pred, &mut trail).then_some(trail)
    }

    /// For each node of the chain, how many nodes with its identity the
    /// walk passed before it.
    fn nths(&self) -> Vec<usize> {
        // The chain's identities, each once, with how many passed so far;
        // a bit of each, which most nodes' identities miss.
        fn bit(id: ElementKey) -> u64 {
            1 << (id.get() >> 58)
        }
        let mut counts: Vec<(ElementKey, usize)> = Vec::with_capacity(self.chain.len());
        let mut bits = 0;
        for id in self.chain.iter().filter_map(|(n, _)| n.identity) {
            if !counts.iter().any(|&(k, _)| k == id) {
                counts.push((id, 0));
                bits |= bit(id);
            }
        }
        let mut from = 0;
        self.chain
            .iter()
            .map(|&(node, at)| {
                for &id in self.ids[from..at].iter().flatten() {
                    if bits & bit(id) != 0
                        && let Some(c) = counts.iter_mut().find(|(k, _)| *k == id)
                    {
                        c.1 += 1;
                    }
                }
                from = at;
                node.identity
                    .and_then(|id| counts.iter().find(|(k, _)| *k == id))
                    .map_or(0, |&(_, n)| n)
            })
            .collect()
    }
}

/// How many children `node` has as laid out (an element leaving isn't one;
/// a page off stage is).
fn kids(node: &LayoutNode) -> usize {
    node.children
        .iter()
        .filter(|c| !c.ghost || c.offstage)
        .count()
}

/// Where a node was in a tree, to be found again in a later one: who it is
/// and, for an identity that is its place alone, each node along its path
/// (up to the root) with how many children it had. A change before the
/// node shows there: a node along the path with more or fewer children
/// may have moved the node's place onto another element.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mark {
    who: Who,
    path: Vec<(Who, usize)>,
}

impl Mark {
    /// Where the node `trail` leads to is.
    fn of(trail: &Trail<'_>) -> Option<Mark> {
        let (&(node, at), above) = trail.chain.split_last()?;
        let keyed = trail.chain.iter().any(|(n, _)| n.keyed);
        if keyed {
            let identity = node.identity?;
            let nth = trail.ids[..at]
                .iter()
                .filter(|&&id| id == Some(identity))
                .count();
            return Some(Mark {
                who: Who {
                    identity,
                    nth,
                    keyed,
                },
                path: Vec::new(),
            });
        }
        // Which of the nodes with its identity each node of the chain is,
        // in one count along the trail.
        let nths = trail.nths();
        let who = |n: &LayoutNode, i: usize| {
            Some(Who {
                identity: n.identity?,
                nth: nths[i],
                keyed: false,
            })
        };
        let path = above
            .iter()
            .enumerate()
            .rev()
            .map_while(|(i, &(a, _))| Some((who(a, i)?, kids(a))))
            .collect();
        Some(Mark {
            who: who(node, above.len())?,
            path,
        })
    }

    /// The mark of the node at `path` (child indices from the root) of
    /// `tree`.
    pub(crate) fn at(tree: &LayoutNode, path: &[u32]) -> Option<Mark> {
        let mut node = tree;
        for &i in path {
            if node.ghost {
                return None;
            }
            node = node.children.get(i as usize)?;
        }
        if node.ghost {
            return None;
        }
        Mark::of(&Trail::to(tree, &|n| std::ptr::eq(n, node))?)
    }

    /// Whether every node along its path is in `new` with as many children
    /// as before: its place names the element it did.
    pub(crate) fn held(&self, new: &LayoutNode) -> bool {
        self.path
            .iter()
            .all(|(who, n)| who.find(new).is_some_and(|a| kids(a) == *n))
    }

    /// Who it is.
    pub(crate) fn who(&self) -> Who {
        self.who
    }

    /// What became, in `new`, of handle `id` this node had, which `get`
    /// reads off a node (see [`Follow::follow`]).
    fn follow<T: Copy + PartialEq>(
        &self,
        new: &LayoutNode,
        id: T,
        get: &dyn Fn(&LayoutNode) -> Option<T>,
        numbered: bool,
    ) -> Followed<T> {
        let found = self.who.find(new).and_then(get);
        if !numbered || self.who.keyed {
            return found.map_or(Followed::Gone, Followed::Moved);
        }
        // Its place alone: the place, and the number, may each name it.
        let numbered = || first(new, &|n| get(n) == Some(id), false).is_some();
        match found {
            Some(now) if now == id => Followed::Moved(now),
            // They disagree: the place unless something before it moved it
            // (a label above an unkeyed form), then the number.
            Some(now) if !numbered() || self.held(new) => Followed::Moved(now),
            Some(_) => Followed::Numbered(id),
            None if numbered() => Followed::Numbered(id),
            None => Followed::Gone,
        }
    }
}

/// Where the handles of the tree before (`old`) went in the tree just built
/// (`new`).
#[derive(Clone, Copy)]
pub(crate) struct Follow<'a> {
    pub(crate) old: &'a LayoutNode,
    pub(crate) new: &'a LayoutNode,
}

impl<'a> Follow<'a> {
    /// What became of handle `id`, which `get` reads off a node: its
    /// element's handle in the new tree found by its identity; with
    /// `numbered`, for an identity that is its place alone, the element now
    /// numbered so where that place finds nothing that takes it, or where
    /// something before it moved it (see [`Follow::kept`]).
    pub(crate) fn follow<T: Copy + PartialEq>(
        &self,
        id: T,
        get: impl Fn(&LayoutNode) -> Option<T>,
        numbered: bool,
    ) -> Followed<T> {
        match Trail::to(self.old, &|n| get(n) == Some(id)).and_then(|t| Mark::of(&t)) {
            Some(mark) => mark.follow(self.new, id, &get, numbered),
            None => Followed::Unknown,
        }
    }

    /// Handle `id`'s element's handle in the new tree: the one it carries
    /// now, `None` once it is gone, `id` itself when that can't be told.
    pub(crate) fn id<T: Copy + PartialEq>(
        &self,
        id: T,
        get: impl Fn(&LayoutNode) -> Option<T>,
    ) -> Option<T> {
        self.follow(id, get, false).or(id)
    }

    /// [`id`](Self::id) for a handle whose loss would drop the user's work
    /// or a live control (see the [module docs](self)). For an element
    /// whose identity is its place alone (no key on it or above it), the
    /// element now holding the same number takes it where that place finds
    /// nothing that takes it, or where a node along the path gained or lost
    /// children (so the place may be another element's now: a label
    /// inserted above a column of unkeyed fields).
    pub(crate) fn kept<T: Copy + PartialEq>(
        &self,
        id: T,
        get: impl Fn(&LayoutNode) -> Option<T>,
    ) -> Option<T> {
        self.follow(id, get, true).or(id)
    }

    /// [`id`](Self::id) for a handle that may be unset.
    pub(crate) fn opt<T: Copy + PartialEq>(
        &self,
        id: Option<T>,
        get: impl Fn(&LayoutNode) -> Option<T>,
    ) -> Option<T> {
        id.and_then(|id| self.id(id, get))
    }

    /// These trees' handles of the kind `get` reads off a node, each
    /// followed once however many times it is asked about.
    pub(crate) fn handles<T, G>(self, get: G) -> Handles<'a, T, G> {
        Handles {
            follow: self,
            get,
            asked: Default::default(),
        }
    }
}

/// [`Follow`] for one kind of handle, which `get` reads off a node, that
/// follows each handle once: the same one asked about again (the focus,
/// then the caret it reveals and the field composing; the control hovered,
/// then its highlight) gets the answer it got, with no new walk over the
/// trees.
pub(crate) struct Handles<'a, T, G> {
    follow: Follow<'a>,
    get: G,
    /// Each handle asked about, whether by [`Follow::kept`]'s rule, and its
    /// handle now.
    asked: std::cell::RefCell<Vec<(T, bool, Option<T>)>>,
}

impl<T: Copy + PartialEq, G: Fn(&LayoutNode) -> Option<T>> Handles<'_, T, G> {
    fn answer(&self, id: T, kept: bool) -> Option<T> {
        let asked = self
            .asked
            .borrow()
            .iter()
            .find(|a| a.0 == id && a.1 == kept)
            .map(|a| a.2);
        asked.unwrap_or_else(|| {
            let now = self.follow.follow(id, &self.get, kept).or(id);
            self.asked.borrow_mut().push((id, kept, now));
            now
        })
    }

    /// [`Follow::id`].
    pub(crate) fn id(&self, id: T) -> Option<T> {
        self.answer(id, false)
    }

    /// [`Follow::kept`].
    pub(crate) fn kept(&self, id: T) -> Option<T> {
        self.answer(id, true)
    }

    /// [`Follow::opt`].
    pub(crate) fn opt(&self, id: Option<T>) -> Option<T> {
        id.and_then(|id| self.id(id))
    }

    /// [`kept`](Self::kept) for a handle that may be unset.
    pub(crate) fn opt_kept(&self, id: Option<T>) -> Option<T> {
        id.and_then(|id| self.kept(id))
    }
}

/// The marks of the nodes of `tree` that `pick` picks (it puts what it
/// gives for a node in the buffer it is handed), each with what it gives
/// for it, in tree order. The scroll containers' are taken every frame, by
/// a walk over every node: one that gives nothing costs a call of `pick`.
pub(crate) fn marks<T>(
    tree: &LayoutNode,
    pick: impl Fn(&LayoutNode, &mut Vec<T>),
) -> Vec<(T, Mark)> {
    fn walk<'a, T>(
        n: &'a LayoutNode,
        trail: &mut Trail<'a>,
        pick: &impl Fn(&LayoutNode, &mut Vec<T>),
        picked: &mut Vec<T>,
        out: &mut Vec<(T, Mark)>,
    ) {
        if n.ghost {
            return;
        }
        trail.chain.push((n, trail.ids.len()));
        pick(n, picked);
        if !picked.is_empty() {
            match Mark::of(trail) {
                Some(mark) => out.extend(picked.drain(..).map(|t| (t, mark.clone()))),
                None => picked.clear(),
            }
        }
        trail.ids.push(n.identity);
        for c in &n.children {
            walk(c, trail, pick, picked, out);
        }
        trail.chain.pop();
    }
    let mut out = Vec::new();
    walk(
        tree,
        &mut Trail::default(),
        &pick,
        &mut Vec::new(),
        &mut out,
    );
    out
}

/// The two places a scroll container's handle is kept on its node: its own
/// scrolling, and a vertical container's sideways scrolling.
const SCROLL_SLOTS: [fn(&LayoutNode) -> Option<ScrollId>; 2] = [|n| n.scroll, |n| n.scroll_x];

/// Where each scroll container's handle was in a frame, noted before the
/// pages off stage lose theirs (see `presence::retire_offstage`), so their
/// offsets follow them too.
#[derive(Clone, Debug, Default)]
pub(crate) struct ScrollMarks(Vec<((ScrollId, usize), Mark)>);

impl ScrollMarks {
    /// The scroll containers of `tree`.
    pub(crate) fn of(tree: &LayoutNode) -> Self {
        ScrollMarks(marks(tree, |n, out| {
            for (slot, get) in SCROLL_SLOTS.iter().enumerate() {
                if let Some(id) = get(n) {
                    out.push((id, slot));
                }
            }
        }))
    }
}

/// Where the scroll containers of the frame before went in the frame just
/// built, by the rule of [`Follow::kept`] (a scroll position is the user's).
#[derive(Debug, Default)]
pub(crate) struct ScrollMoves {
    /// Each container of the frame before that is still there, and its
    /// handle now.
    to: HashMap<ScrollId, ScrollId>,
    /// The containers of the frame before that are gone.
    gone: HashSet<ScrollId>,
}

impl ScrollMoves {
    /// Where the containers `before` noted went in `new`.
    pub(crate) fn new(before: &ScrollMarks, new: &LayoutNode) -> Self {
        let mut moves = ScrollMoves::default();
        let found: Vec<(ScrollId, Followed<ScrollId>)> = before
            .0
            .iter()
            .map(|((id, slot), mark)| (*id, mark.follow(new, *id, &SCROLL_SLOTS[*slot], true)))
            .collect();
        // Those found by their elements first: a handle numbered so in the
        // new tree is theirs, not one's taken by its number.
        for (id, f) in &found {
            if let Followed::Moved(now) = f {
                moves.to.insert(*id, *now);
            }
        }
        for (id, f) in &found {
            if let Followed::Numbered(now) = f
                && !moves.to.values().any(|taken| taken == now)
            {
                moves.to.insert(*id, *now);
            }
        }
        moves.gone = found
            .iter()
            .map(|(id, _)| *id)
            .filter(|id| !moves.to.contains_key(id))
            .collect();
        moves
    }

    /// Whether every container kept its handle (nothing moved).
    pub(crate) fn is_still(&self) -> bool {
        self.gone.is_empty() && self.to.iter().all(|(id, now)| id == now)
    }

    /// Container `id`'s handle now: `None` once it is gone, `id` itself for
    /// one that wasn't in the frame before (unless that handle is another's
    /// now).
    pub(crate) fn get(&self, id: ScrollId) -> Option<ScrollId> {
        match self.to.get(&id) {
            Some(&now) => Some(now),
            None if self.gone.contains(&id) => None,
            None => (!self.to.values().any(|&now| now == id)).then_some(id),
        }
    }

    /// `map`, keyed by container handle, with each entry under its
    /// container's handle now (a gone container's dropped).
    pub(crate) fn map<V>(&self, map: HashMap<ScrollId, V>) -> HashMap<ScrollId, V> {
        map.into_iter()
            .filter_map(|(id, v)| Some((self.get(id)?, v)))
            .collect()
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
        assert_eq!(
            follow.follow(was[1], |n| n.focus, false),
            Followed::Moved(is[2])
        );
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
        assert_eq!(follow.follow(was[1], |n| n.focus, false), Followed::Gone);
        assert_eq!(follow.id(was[1], |n| n.focus), None);
        // A handle no node had is kept.
        assert_eq!(follow.id(FocusId(99), |n| n.focus), Some(FocusId(99)));
        assert_eq!(
            follow.follow(FocusId(99), |n| n.focus, false),
            Followed::Unknown
        );
        // "b" is still there, but takes no focus now.
        let plain = lowered(Element::stack(
            Axis::Vertical,
            vec![text("a").key("a"), text("b").key("b"), text("c").key("c")],
        ));
        let follow = Follow {
            old: &old,
            new: &plain,
        };
        assert_eq!(follow.follow(was[1], |n| n.focus, false), Followed::Gone);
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

    /// `banner` (a label, unkeyed) above a column of fields `names`, the
    /// column keyed `list` when given, and the focus each field got.
    fn form(banner: bool, list: Option<&str>, names: &[&str]) -> (LayoutNode, Vec<FocusId>) {
        let theme = Theme::light();
        let mut cx: Cx<()> = Cx::new(&theme);
        let rows = names
            .iter()
            .map(|&name| text(name).on_key(&mut cx, |_, _| {}))
            .collect();
        let rows = Element::stack(Axis::Vertical, rows);
        let rows = match list {
            Some(key) => rows.key(key),
            None => rows,
        };
        let mut top = Vec::new();
        if banner {
            top.push(text("Name is required"));
        }
        top.push(rows);
        let tree = lowered(Element::stack(Axis::Vertical, top));
        let mut ids = Vec::new();
        collect(&tree, &mut ids);
        (tree, ids)
    }

    #[test]
    fn a_handle_kept_by_its_number_where_its_place_alone_was_its_identity() {
        // An error label appears above an unkeyed form: the form's place
        // changed, so its fields' identities did, and none of the new tree
        // has the second field's. Its number is the field's still.
        let (old, was) = form(false, None, &["name", "mail"]);
        let (new, is) = form(true, None, &["name", "mail"]);
        let follow = Follow {
            old: &old,
            new: &new,
        };
        assert_eq!(follow.follow(was[1], |n| n.focus, false), Followed::Gone);
        assert_eq!(
            follow.follow(was[1], |n| n.focus, true),
            Followed::Numbered(is[1])
        );
        assert_eq!(follow.kept(was[1], |n| n.focus), Some(is[1]));
        assert_eq!(follow.id(was[1], |n| n.focus), None, "a press would go");
        // Gone, with nothing of its number: nothing.
        let (fewer, _) = form(true, None, &["name"]);
        let follow = Follow {
            old: &old,
            new: &fewer,
        };
        assert_eq!(follow.kept(was[1], |n| n.focus), None);
    }

    #[test]
    fn a_place_moved_by_a_label_above_is_told_from_one_a_toolbar_change_left() {
        let theme = Theme::light();
        // Unkeyed fields right in the column, the label above them: the
        // second field's place is the first's now; its number is its own.
        let column = |label: bool| {
            let mut cx: Cx<()> = Cx::new(&theme);
            let mut rows = Vec::new();
            if label {
                rows.push(text("Name is required"));
            }
            for name in ["name", "mail"] {
                rows.push(text(name).on_key(&mut cx, |_, _| {}));
            }
            let tree = lowered(Element::stack(Axis::Vertical, rows));
            let mut ids = Vec::new();
            collect(&tree, &mut ids);
            (tree, ids)
        };
        let (old, was) = column(false);
        let (new, is) = column(true);
        let follow = Follow {
            old: &old,
            new: &new,
        };
        assert_eq!(follow.id(was[1], |n| n.focus), Some(is[0]), "its place");
        assert_eq!(follow.kept(was[1], |n| n.focus), Some(is[1]), "its number");
        // A field coming into a toolbar beside the form takes the form's
        // numbers; the form's places are as they were, and decide.
        let page = |search: bool| {
            let mut cx: Cx<()> = Cx::new(&theme);
            let mut tools = vec![text("Tools")];
            if search {
                tools.push(text("search").on_key(&mut cx, |_, _| {}));
            }
            let fields = ["name", "mail"]
                .map(|name| text(name).on_key(&mut cx, |_, _| {}))
                .to_vec();
            let tree = lowered(Element::stack(
                Axis::Vertical,
                vec![
                    Element::stack(Axis::Horizontal, tools),
                    Element::stack(Axis::Vertical, fields),
                ],
            ));
            let mut ids = Vec::new();
            collect(&tree, &mut ids);
            (tree, ids)
        };
        let (old, was) = page(false);
        let (new, is) = page(true);
        let follow = Follow {
            old: &old,
            new: &new,
        };
        assert_eq!(was[1], is[1], "the number is the first field's now");
        assert_eq!(follow.kept(was[1], |n| n.focus), Some(is[2]));
    }

    #[test]
    fn a_keyed_element_that_went_takes_a_kept_handle_with_it() {
        // Keyed fields: the second one goes, and the third now has its
        // number.
        let (old, was) = fields(&["a", "b", "c"], true);
        let (new, is) = fields(&["a", "c"], true);
        let follow = Follow {
            old: &old,
            new: &new,
        };
        assert_eq!(was[1], is[1], "the third took its number");
        assert_eq!(follow.kept(was[1], |n| n.focus), None);
        // So does an unkeyed one under a keyed list (its identity has the
        // list's key in it).
        let (old, was) = form(false, Some("list"), &["a", "b", "c"]);
        let (new, _) = form(false, Some("list"), &["a", "b"]);
        let follow = Follow {
            old: &old,
            new: &new,
        };
        assert_eq!(follow.kept(was[2], |n| n.focus), None);
        // And under a keyed list a banner above it changes nothing.
        let (new, is) = form(true, Some("list"), &["a", "b", "c"]);
        let follow = Follow {
            old: &old,
            new: &new,
        };
        assert_eq!(
            follow.follow(was[2], |n| n.focus, true),
            Followed::Moved(is[2])
        );
    }

    /// A column of `count` scroll containers, each with a row, keyed by
    /// their index when `keyed`, under a banner with a scroller of its own
    /// when `banner`.
    fn scrollers(banner: bool, count: usize, keyed: bool) -> LayoutNode {
        let theme = Theme::light();
        let mut cx: Cx<()> = Cx::new(&theme);
        let mut top = Vec::new();
        if banner {
            top.push(
                crate::widgets::scroll(&mut cx)
                    .child(text("banner"))
                    .height(20.0),
            );
        }
        for i in 0..count {
            let s = crate::widgets::scroll(&mut cx)
                .child(text("row").height(100.0))
                .height(50.0);
            top.push(if keyed { s.key(("list", i)) } else { s });
        }
        lowered(Element::stack(Axis::Vertical, top))
    }

    fn scroll_ids(n: &LayoutNode) -> Vec<ScrollId> {
        let mut out: Vec<ScrollId> = n.scroll.into_iter().collect();
        for c in &n.children {
            out.extend(scroll_ids(c));
        }
        out
    }

    #[test]
    fn scroll_containers_follow_their_elements_and_their_numbers_where_unkeyed() {
        // Keyed lists: a banner with a scroller of its own above them takes
        // the first number; each list keeps its own.
        let old = scrollers(false, 2, true);
        let new = scrollers(true, 2, true);
        let (was, is) = (scroll_ids(&old), scroll_ids(&new));
        let moves = ScrollMoves::new(&ScrollMarks::of(&old), &new);
        assert_eq!(moves.get(was[0]), Some(is[1]));
        assert_eq!(moves.get(was[1]), Some(is[2]));
        assert!(!moves.is_still());
        let offsets = moves.map(HashMap::from([(was[0], 10.0), (was[1], 20.0)]));
        assert_eq!(offsets, HashMap::from([(is[1], 10.0), (is[2], 20.0)]));
        // The banner and the second list go: the first list takes the
        // first number back; the second, keyed, loses its offset; the
        // banner's (unkeyed) would go by its number, which is the list's.
        let fewer = scrollers(false, 1, true);
        let moves = ScrollMoves::new(&ScrollMarks::of(&new), &fewer);
        let now = scroll_ids(&fewer);
        assert_eq!(moves.get(is[1]), Some(now[0]));
        assert_eq!(moves.get(is[2]), None);
        assert_eq!(moves.get(is[0]), None, "the banner's scroller went");
        // Unkeyed, the lists are known by place: the first list's place is
        // the banner's scroller's now, which takes its offset (key the
        // lists); a label above them (no scroller) leaves the numbers, and
        // they keep their offsets by them.
        let old = scrollers(false, 2, false);
        let new = scrollers(true, 2, false);
        let (was, is) = (scroll_ids(&old), scroll_ids(&new));
        let moves = ScrollMoves::new(&ScrollMarks::of(&old), &new);
        assert_eq!(moves.get(was[0]), Some(is[0]));
        let theme = Theme::light();
        let mut cx: Cx<()> = Cx::new(&theme);
        let label_above = lowered(Element::stack(
            Axis::Vertical,
            vec![
                text("Offline"),
                crate::widgets::scroll(&mut cx)
                    .child(text("row"))
                    .height(50.0),
                crate::widgets::scroll(&mut cx)
                    .child(text("row"))
                    .height(50.0),
            ],
        ));
        let moves = ScrollMoves::new(&ScrollMarks::of(&old), &label_above);
        assert_eq!(scroll_ids(&label_above), was);
        assert_eq!(
            (moves.get(was[0]), moves.get(was[1])),
            (Some(was[0]), Some(was[1]))
        );
        // Nothing changed: still.
        let moves = ScrollMoves::new(&ScrollMarks::of(&old), &scrollers(false, 2, false));
        assert!(moves.is_still());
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
