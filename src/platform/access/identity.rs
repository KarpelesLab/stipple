//! Who a node is from one tree to the next: its identity
//! ([`A11yNode::identity`], its element's), which the bridges name their
//! elements by and act on, rather than its place in the tree. A row
//! inserted above a node leaves it the node it was: a screen reader's
//! press goes to it, its cached element stays its own, and a change walk
//! pairs it with itself.
//!
//! A node built by hand without one (identity 0, as tests build trees) is
//! known by its place: an identity made from its parent's and its index
//! among its siblings, as an unkeyed element's is.

// Not every bridge (nor every target) uses every helper; the tests do.
#![allow(dead_code)]

use std::collections::HashMap;

use super::A11yNode;

/// The root's identity (the window's), when it has none of its own; the
/// one `stipple::core` gives it too.
pub(crate) const ROOT_IDENTITY: u64 = 0x7769_6e64_6f77;

/// The identity of `node`, the `index`th child of a node whose identity is
/// `parent`: its own, or one made from that place.
pub(crate) fn of_child(parent: u64, index: usize, node: &A11yNode) -> u64 {
    if node.identity != 0 {
        node.identity
    } else {
        from_place(parent, index)
    }
}

/// The identity of the node at `chain` in a tree built by hand (one whose
/// nodes have none of their own), as [`A11yNode::identity_at`] gives it.
pub(crate) fn of_place(chain: &[usize]) -> u64 {
    chain.iter().fold(ROOT_IDENTITY, |id, &i| from_place(id, i))
}

/// An identity made from a place, the `index`th child of `parent` (a
/// SplitMix64 finish of the two; never 0).
fn from_place(parent: u64, index: usize) -> u64 {
    let mut z = parent
        ^ (index as u64)
            .wrapping_add(1)
            .wrapping_mul(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (z ^ (z >> 31)).max(1)
}

impl A11yNode {
    /// This node's identity as a tree's root: its own, or the window's.
    pub(crate) fn root_identity(&self) -> u64 {
        if self.identity != 0 {
            self.identity
        } else {
            ROOT_IDENTITY
        }
    }

    /// The identity of the node at `path` under this one, the tree's root;
    /// `None` when there is no node there.
    pub(crate) fn identity_at(&self, path: &[usize]) -> Option<u64> {
        let mut id = self.root_identity();
        let mut at = self;
        for &i in path {
            at = at.children.get(i)?;
            id = of_child(id, i, at);
        }
        Some(id)
    }

    /// Where the node of identity `identity` is under this one, the tree's
    /// root (its path, as [`at_path`](Self::at_path) takes it); `None` when
    /// the tree has no such node. Walks the tree: a bridge that looks nodes
    /// up often keeps [`Identities`].
    pub(crate) fn path_of(&self, identity: u64) -> Option<Vec<usize>> {
        fn go(n: &A11yNode, id: u64, want: u64, path: &mut Vec<usize>) -> bool {
            if id == want {
                return true;
            }
            for (i, c) in n.children.iter().enumerate() {
                path.push(i);
                if go(c, of_child(id, i, c), want, path) {
                    return true;
                }
                path.pop();
            }
            false
        }
        let mut path = Vec::new();
        go(self, self.root_identity(), identity, &mut path).then_some(path)
    }

    /// What `act` makes of the node of identity `identity` in this tree
    /// (`act` gets its path and the node), wherever it is now: how every
    /// bridge works out a screen reader's request on a node, from the tree
    /// current when it is delivered. `None` when the node is gone (the
    /// request fails, rather than reaching the node now in its place), or
    /// from `act`.
    pub(crate) fn act_on<T>(
        &self,
        identity: u64,
        act: impl FnOnce(&[usize], &A11yNode) -> Option<T>,
    ) -> Option<T> {
        let path = self.path_of(identity)?;
        act(&path, self.at_path(&path)?)
    }

    /// The events of a press of the node of identity `identity` (see
    /// [`activate_events`](Self::activate_events)), wherever it is in this
    /// tree; `None` when it is gone.
    pub(crate) fn activate_events_of(&self, identity: u64) -> Option<Vec<crate::platform::Event>> {
        self.act_on(identity, |path, _| self.activate_events(path))
    }

    /// The identities of this node's children, this node's being `own`.
    pub(crate) fn child_identities(&self, own: u64) -> impl Iterator<Item = u64> + '_ {
        self.children
            .iter()
            .enumerate()
            .map(move |(i, c)| of_child(own, i, c))
    }
}

/// Where each node of a tree is, by identity: for a bridge that looks up
/// the nodes a screen reader names, many times a tree.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Identities(HashMap<u64, Vec<usize>>);

impl Identities {
    /// The nodes of the tree under `root` (the first, should two share an
    /// identity).
    pub(crate) fn of(root: &A11yNode) -> Self {
        fn walk(n: &A11yNode, id: u64, path: &mut Vec<usize>, out: &mut HashMap<u64, Vec<usize>>) {
            out.entry(id).or_insert_with(|| path.clone());
            for (i, c) in n.children.iter().enumerate() {
                path.push(i);
                walk(c, of_child(id, i, c), path, out);
                path.pop();
            }
        }
        let mut out = HashMap::with_capacity(root.count());
        walk(root, root.root_identity(), &mut Vec::new(), &mut out);
        Identities(out)
    }

    /// The path of the node of identity `identity`, if the tree has one.
    pub(crate) fn path(&self, identity: u64) -> Option<&[usize]> {
        self.0.get(&identity).map(Vec::as_slice)
    }

    /// Whether the tree has a node of identity `identity`.
    pub(crate) fn contains(&self, identity: u64) -> bool {
        self.0.contains_key(&identity)
    }

    /// The identities, in no order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = u64> + '_ {
        self.0.keys().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::access::A11yRole;

    fn leaf(identity: u64, name: &str) -> A11yNode {
        A11yNode {
            identity,
            ..A11yNode::new(A11yRole::Button, name, (0.0, 0.0, 1.0, 1.0))
        }
    }

    fn list(rows: Vec<A11yNode>) -> A11yNode {
        A11yNode {
            children: vec![A11yNode {
                identity: 7,
                children: rows,
                ..A11yNode::new(A11yRole::List, "", (0.0, 0.0, 1.0, 1.0))
            }],
            ..A11yNode::new(A11yRole::Window, "", (0.0, 0.0, 1.0, 1.0))
        }
    }

    #[test]
    fn a_node_is_found_by_its_identity_wherever_it_moved() {
        let before = list(vec![leaf(10, "a"), leaf(11, "b")]);
        let after = list(vec![leaf(12, "new"), leaf(10, "a"), leaf(11, "b")]);
        assert_eq!(before.path_of(11), Some(vec![0, 1]));
        assert_eq!(after.path_of(11), Some(vec![0, 2]));
        assert_eq!(after.identity_at(&[0, 2]), Some(11));
        assert_eq!(after.path_of(99), None);
        assert_eq!(after.path_of(ROOT_IDENTITY), Some(vec![]));
        let ids = Identities::of(&after);
        assert_eq!(ids.path(10), Some(&[0, 1][..]));
        assert!(ids.contains(7) && !ids.contains(99));
        assert_eq!(ids.iter().count(), 5);
    }

    #[test]
    fn a_node_built_without_one_is_known_by_its_place() {
        let bare = |rows: usize| {
            let mut t = list((0..rows).map(|i| leaf(0, &format!("{i}"))).collect());
            t.children[0].identity = 0;
            t
        };
        let (two, three) = (bare(2), bare(3));
        // The same place has the same identity in each tree, and another
        // place another.
        let id = two.identity_at(&[0, 1]).unwrap();
        assert_eq!(three.identity_at(&[0, 1]), Some(id));
        assert_ne!(three.identity_at(&[0, 2]), Some(id));
        assert_ne!(two.identity_at(&[0, 0]), Some(id));
        assert_eq!(three.path_of(id), Some(vec![0, 1]));
        assert_ne!(id, 0);
    }
}
