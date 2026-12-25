//! Virtual view ids for the accessibility tree's nodes: what TalkBack (and
//! any accessibility service) names a node by, in `createAccessibilityNodeInfo`,
//! `performAction` and the events' sources. A node keeps its id while it
//! lives, from the tree it came in to the one it leaves (by its identity,
//! see `access::identity`), wherever it moves: a row inserted above it
//! leaves it the id TalkBack's focus is on. An id that went isn't given to
//! another node until every other one has been (2³¹ − 1 of them), so a
//! service naming a node that is gone finds none, rather than another.
//!
//! Kept free of the JNI so it is unit-tested on every host.

use std::collections::{HashMap, HashSet};

/// The ids of a tree's nodes, by identity, and the next one to give.
#[derive(Debug, Default)]
pub(crate) struct VirtualIds {
    by_identity: HashMap<u64, i32>,
    /// The ids in use (those of `by_identity`).
    used: HashSet<i32>,
    /// The last id given (ids are 1 to `i32::MAX`, given in turn).
    last: i32,
}

impl VirtualIds {
    /// The ids of a new tree's nodes, given their identities (in any order;
    /// each once): a node there before keeps its id, a new one gets the
    /// next free one, and the ids of the nodes that went are free again
    /// (given only once the others have been).
    pub(crate) fn assign(&mut self, identities: &[u64]) -> Vec<i32> {
        let mut by_identity = HashMap::with_capacity(identities.len());
        let mut used = HashSet::with_capacity(identities.len());
        // Those that stay first, so a new node can't take one of their ids.
        for &identity in identities {
            if let Some(&id) = self.by_identity.get(&identity) {
                by_identity.insert(identity, id);
                used.insert(id);
            }
        }
        let out = identities
            .iter()
            .map(|identity| match by_identity.get(identity) {
                Some(&id) => id,
                None => {
                    let id = self.fresh(&used);
                    by_identity.insert(*identity, id);
                    used.insert(id);
                    id
                }
            })
            .collect();
        self.by_identity = by_identity;
        self.used = used;
        out
    }

    /// The next id after the last one given that `taken` doesn't hold, from
    /// 1 to `i32::MAX` and round again.
    fn fresh(&mut self, taken: &HashSet<i32>) -> i32 {
        loop {
            self.last = if self.last == i32::MAX {
                1
            } else {
                self.last + 1
            };
            if !taken.contains(&self.last) {
                return self.last;
            }
        }
    }

    /// The id of the node of identity `identity`, while it is in the tree.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn get(&self, identity: u64) -> Option<i32> {
        self.by_identity.get(&identity).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_keeps_its_id_while_it_lives() {
        let mut ids = VirtualIds::default();
        assert_eq!(ids.assign(&[10, 11]), [1, 2]);
        // A row arrives at the top: the others keep theirs.
        assert_eq!(ids.assign(&[12, 10, 11]), [3, 1, 2]);
        // One goes: its id isn't given to the next new one.
        assert_eq!(ids.assign(&[12, 11, 13]), [3, 2, 4]);
        assert_eq!(ids.get(10), None);
        assert_eq!(ids.get(13), Some(4));
        // A node that comes back is a new node.
        assert_eq!(ids.assign(&[10]), [5]);
    }

    #[test]
    fn ids_go_round_past_the_ones_in_use() {
        let mut ids = VirtualIds {
            last: i32::MAX - 1,
            ..Default::default()
        };
        assert_eq!(ids.assign(&[1, 2]), [i32::MAX, 1]);
        // Round again, past the two in use.
        ids.last = i32::MAX - 1;
        assert_eq!(ids.assign(&[1, 2, 3]), [i32::MAX, 1, 2]);
    }
}
