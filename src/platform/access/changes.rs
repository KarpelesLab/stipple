//! What changed between two trees, node by node, each paired with the node
//! of the same identity under the same parent (see [`identity`](super::identity),
//! as the bridges' elements are known): what UIA's property-changed and
//! structure-changed events, and NSAccessibility's notifications, report. A
//! row inserted above others changes its list's children, and nothing of
//! the rows it moved down. AT-SPI's bridge makes its own events from the
//! same walk (`atspi::events`), with the text inserted and deleted as well.

// Used by the bridges that report changes this way (UIA, macOS), and tests.
#![cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]

use super::{A11yNode, A11yRole, A11yScroll};

/// One change, at the node `path` names (child indices from the root).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum A11yChange {
    /// Its name changed (for a field whose name is its text, its value too).
    Name(Vec<usize>),
    /// Its value changed: a field's text, a spin button's number.
    Value(Vec<usize>),
    /// A checkbox, radio button or switch was checked or unchecked.
    Checked(Vec<usize>),
    /// It was expanded or collapsed.
    Expanded(Vec<usize>),
    /// It was selected or deselected (an item, a row, a tab).
    Selected(Vec<usize>),
    /// A field's caret or text selection moved.
    TextSelection(Vec<usize>),
    /// It scrolled, or its content's length changed (either way, for a
    /// container that scrolls both ways).
    Scrolled(Vec<usize>),
    /// Its range value moved (a slider, a progress bar, a spin button), or
    /// a scroll bar's (its container scrolled).
    Range(Vec<usize>),
    /// Its children changed: some added or removed, or of other roles.
    Children(Vec<usize>),
}

/// Whether a node of `role` has a value: its name is its text.
fn has_value(n: &A11yNode) -> bool {
    matches!(
        n.role,
        A11yRole::TextField | A11yRole::SpinButton | A11yRole::PasswordField
    )
}

/// The changes going from `old` to `new`, in tree order (a node's own before
/// its descendants'), at the nodes' paths in `new`. A node whose children
/// changed (some came, went or moved, or one is of another role) is
/// reported once as [`A11yChange::Children`], and only the children both
/// trees have (of one identity and role) are compared further.
pub(crate) fn changes(old: &A11yNode, new: &A11yNode) -> Vec<A11yChange> {
    let mut out = Vec::new();
    walk(old, new, new.root_identity(), &mut Vec::new(), &mut out);
    out
}

/// The children of `old` and `new` (both of identity `id`) of one identity,
/// as `(index in old, index in new, identity)` in `new`'s order, and
/// whether the children changed: some came, went or moved, or one is of
/// another role.
pub(crate) fn pair_children(
    old: &A11yNode,
    new: &A11yNode,
    id: u64,
) -> (Vec<(usize, usize, u64)>, bool) {
    let was: Vec<u64> = old.child_identities(id).collect();
    let is: Vec<u64> = new.child_identities(id).collect();
    if was == is {
        let pairs: Vec<_> = (0..is.len()).map(|i| (i, i, is[i])).collect();
        let reshaped = old
            .children
            .iter()
            .zip(&new.children)
            .any(|(a, b)| a.role != b.role);
        return (pairs, reshaped);
    }
    let index: std::collections::HashMap<u64, usize> =
        was.iter().enumerate().map(|(i, &id)| (id, i)).collect();
    let pairs = is
        .iter()
        .enumerate()
        .filter_map(|(j, id)| Some((*index.get(id)?, j, *id)))
        .collect();
    (pairs, true)
}

fn walk(old: &A11yNode, new: &A11yNode, id: u64, path: &mut Vec<usize>, out: &mut Vec<A11yChange>) {
    let here = || path.clone();
    if old.name != new.name {
        out.push(A11yChange::Name(here()));
        if has_value(new) {
            out.push(A11yChange::Value(here()));
        }
    }
    if old.checked != new.checked {
        out.push(A11yChange::Checked(here()));
    }
    if old.expanded != new.expanded {
        out.push(A11yChange::Expanded(here()));
    }
    if old.selected != new.selected {
        out.push(A11yChange::Selected(here()));
    }
    if (old.caret, old.text_selection) != (new.caret, new.text_selection) && has_value(new) {
        out.push(A11yChange::TextSelection(here()));
    }
    let moved = |a: Option<A11yScroll>, b: Option<A11yScroll>| match (a, b) {
        (Some(a), Some(b)) => (a.offset - b.offset).abs() > 0.5 || (a.max - b.max).abs() > 0.5,
        (a, b) => a.is_some() != b.is_some(),
    };
    if moved(old.scroll, new.scroll) || moved(old.scroll_x, new.scroll_x) {
        out.push(A11yChange::Scrolled(here()));
    }
    let bar_moved = match (old.scroll_bar, new.scroll_bar) {
        (Some(a), Some(b)) => (a.offset - b.offset).abs() > 0.5,
        _ => false,
    };
    if (new.range.is_some() && old.range.map(|r| r.value) != new.range.map(|r| r.value))
        || bar_moved
    {
        out.push(A11yChange::Range(here()));
    }
    let (pairs, reshaped) = pair_children(old, new, id);
    if reshaped {
        out.push(A11yChange::Children(here()));
    }
    for (i, j, child) in pairs {
        let (a, b) = (&old.children[i], &new.children[j]);
        if a.role == b.role {
            path.push(j);
            walk(a, b, child, path, out);
            path.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(role: A11yRole, name: &str) -> A11yNode {
        A11yNode::new(role, name, (0.0, 0.0, 10.0, 10.0))
    }

    fn window(children: Vec<A11yNode>) -> A11yNode {
        A11yNode {
            children,
            ..leaf(A11yRole::Window, "")
        }
    }

    #[test]
    fn reports_each_kind_of_change_where_it_happened() {
        let field = |text: &str, caret| A11yNode {
            caret: Some(caret),
            ..leaf(A11yRole::TextField, text)
        };
        let check = |on| A11yNode {
            checked: Some(on),
            ..leaf(A11yRole::CheckBox, "Bold")
        };
        let list = |offset, selected| A11yNode {
            scroll: Some(A11yScroll {
                offset,
                max: 100.0,
                viewport: 50.0,
                horizontal: false,
                rtl: false,
            }),
            children: vec![A11yNode {
                selected,
                expanded: Some(selected),
                ..leaf(A11yRole::TreeItem, "src")
            }],
            ..leaf(A11yRole::Tree, "")
        };
        let old = window(vec![field("ab", 2), check(false), list(0.0, false)]);
        assert!(changes(&old, &old).is_empty());
        let new = window(vec![field("abc", 3), check(true), list(30.0, true)]);
        assert_eq!(
            changes(&old, &new),
            vec![
                A11yChange::Name(vec![0]),
                A11yChange::Value(vec![0]),
                A11yChange::TextSelection(vec![0]),
                A11yChange::Checked(vec![1]),
                A11yChange::Scrolled(vec![2]),
                A11yChange::Expanded(vec![2, 0]),
                A11yChange::Selected(vec![2, 0]),
            ]
        );
    }

    #[test]
    fn a_scroll_moves_the_container_and_its_bar() {
        let at = |offset| A11yScroll {
            offset,
            max: 100.0,
            viewport: 50.0,
            horizontal: false,
            rtl: false,
        };
        let pane = |offset| {
            window(vec![A11yNode {
                scroll: Some(at(offset)),
                children: vec![
                    leaf(A11yRole::Button, "Row 0"),
                    A11yNode {
                        scroll_bar: Some(at(offset)),
                        ..leaf(A11yRole::ScrollBar, "")
                    },
                ],
                ..leaf(A11yRole::Group, "")
            }])
        };
        assert_eq!(
            changes(&pane(0.0), &pane(60.0)),
            vec![A11yChange::Scrolled(vec![0]), A11yChange::Range(vec![0, 1])]
        );
        // Less than half a pixel is no move.
        assert!(changes(&pane(0.0), &pane(0.25)).is_empty());
        // A container that scrolls both ways scrolled sideways.
        let both = |x| {
            let mut w = pane(0.0);
            w.children[0].scroll_x = Some(A11yScroll {
                horizontal: true,
                ..at(x)
            });
            w
        };
        assert_eq!(
            changes(&both(0.0), &both(40.0)),
            vec![A11yChange::Scrolled(vec![0])]
        );
        assert!(changes(&both(10.0), &both(10.0)).is_empty());
    }

    #[test]
    fn children_added_removed_or_replaced_reshape_the_parent() {
        let old = window(vec![leaf(A11yRole::Text, "a"), leaf(A11yRole::Button, "b")]);
        let fewer = window(vec![leaf(A11yRole::Text, "a")]);
        assert_eq!(changes(&old, &fewer), vec![A11yChange::Children(vec![])]);
        // Another role in a child's place: the parent, and not the child.
        let other = window(vec![leaf(A11yRole::Text, "a"), leaf(A11yRole::Alert, "c")]);
        assert_eq!(changes(&old, &other), vec![A11yChange::Children(vec![])]);
        // A label's new text is a name change, not a value.
        let renamed = window(vec![leaf(A11yRole::Text, "z"), leaf(A11yRole::Button, "b")]);
        assert_eq!(changes(&old, &renamed), vec![A11yChange::Name(vec![0])]);
    }

    #[test]
    fn a_row_inserted_above_others_changes_its_list_and_not_them() {
        let row = |identity, name: &str, selected| A11yNode {
            identity,
            selected,
            ..leaf(A11yRole::ListItem, name)
        };
        let list = |rows| {
            window(vec![A11yNode {
                identity: 5,
                children: rows,
                ..leaf(A11yRole::List, "")
            }])
        };
        let old = list(vec![row(10, "Hello", false), row(11, "Bye", true)]);
        let new = list(vec![
            row(12, "New message", false),
            row(10, "Hello", false),
            row(11, "Bye", true),
        ]);
        // Where rows were compared by place, each would have changed name
        // and selection.
        assert_eq!(changes(&old, &new), vec![A11yChange::Children(vec![0])]);
        // A moved row that changed reports its change where it is now.
        let mut renamed = new.clone();
        renamed.children[0].children[2].name = "Later".into();
        assert_eq!(
            changes(&old, &renamed),
            vec![A11yChange::Children(vec![0]), A11yChange::Name(vec![0, 2]),]
        );
        // Another node in a row's place is another child, not a renamed row.
        let replaced = list(vec![row(13, "Hello", false), row(11, "Bye", true)]);
        assert_eq!(
            changes(&old, &replaced),
            vec![A11yChange::Children(vec![0])]
        );
    }
}
