//! Who a node is, as assistive technologies see it through an [`App`]: a
//! node keeps its identity from one frame to the next, keyed or not, while
//! the nodes around it change, and a screen reader's request is delivered
//! to the node of the identity it named, in the tree of the frame shown
//! when it is delivered: a row inserted above it in between doesn't send
//! the press to the row now in its place, and a node that went away fails
//! the request instead of passing it to a neighbour.

use crate::App;
use crate::core::{AccessNode, Cx, Element, ElementKey, Role};
use crate::geometry::Size;
use crate::platform::Event;
use crate::platform::access::A11yNode;
use crate::widgets::{button, column, label, scroll};

/// The platform tree, as a window's bridge gets it.
fn platform_tree<S: 'static>(app: &mut App<S>) -> A11yNode {
    app.render_once();
    crate::to_platform_a11y(&app.accessibility_tree().expect("a frame"))
}

fn deliver<S: 'static>(app: &mut App<S>, events: Vec<Event>) {
    for e in events {
        app.pointer_event(e);
    }
}

/// The first node `pred` picks, depth first.
fn find<'a>(n: &'a AccessNode, pred: &dyn Fn(&AccessNode) -> bool) -> Option<&'a AccessNode> {
    n.descendants().into_iter().find(|n| pred(n))
}

/// The identity of the platform node named `name`.
fn identity_of(tree: &A11yNode, name: &str) -> u64 {
    fn go(n: &A11yNode, name: &str) -> Option<u64> {
        if n.name == name {
            return Some(n.identity);
        }
        n.children.iter().find_map(|c| go(c, name))
    }
    go(tree, name).unwrap_or_else(|| panic!("no {name:?} in {tree:#?}"))
}

/// A chat: its messages (keyed by id, newest first, as a feed refreshing
/// puts them), a label above them and a button below.
#[derive(Default)]
struct Chat {
    messages: Vec<u32>,
    tapped: Option<u32>,
    sent: u32,
}

fn chat(s: &Chat, cx: &mut Cx<Chat>) -> Element {
    let rows = s
        .messages
        .iter()
        .map(|&id| {
            button(cx, format!("Message {id}"))
                .height(40.0)
                .key(("message", id))
                .on_tap(cx, move |s: &mut Chat| s.tapped = Some(id))
        })
        .collect();
    column(vec![
        label(cx, format!("Sent: {}", s.sent)),
        scroll(cx).child(column(rows)).height(200.0),
        button(cx, "Send").on_tap(cx, |s: &mut Chat| s.sent += 1),
    ])
}

fn chat_app(messages: impl IntoIterator<Item = u32>) -> App<Chat> {
    let state = Chat {
        messages: messages.into_iter().collect(),
        ..Chat::default()
    };
    let mut app = App::new(state, chat)
        .no_font()
        .logical_size(Size::new(300.0, 400.0));
    app.render_once();
    app
}

/// A new message arrives at the top.
fn arrives(app: &mut App<Chat>, id: u32) {
    app.state.messages.insert(0, id);
    app.panes[0].dirty = true;
    app.render_once();
}

#[test]
fn a_node_keeps_its_identity_across_rebuilds_keyed_or_not() {
    let mut app = chat_app([3, 2, 1]);
    let before = app.accessibility_tree().unwrap();
    // A keyed element's node is known by its key.
    let two = find(&before, &|n| n.name == "Message 2").unwrap();
    assert_eq!(two.identity, ElementKey::new(("message", 2u32)));
    // Rebuilt for another reason (the label's count): every node is who it
    // was, the unkeyed ones too.
    app.state.sent = 1;
    app.panes[0].dirty = true;
    app.render_once();
    let after = app.accessibility_tree().unwrap();
    let ids = |t: &AccessNode| {
        t.descendants()
            .iter()
            .map(|n| n.identity)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&before), ids(&after));
    assert_ne!(
        find(&before, &|n| n.name == "Sent: 0").unwrap().name,
        find(&after, &|n| n.name == "Sent: 1").unwrap().name
    );
    // A message arriving above the others leaves them who they were, and
    // what follows the list (unkeyed, its place unchanged) too.
    arrives(&mut app, 4);
    let more = app.accessibility_tree().unwrap();
    for name in ["Message 3", "Message 2", "Message 1", "Send", "Sent: 1"] {
        let was = find(&after, &|n| n.name == name).unwrap().identity;
        let is = find(&more, &|n| n.name == name).unwrap().identity;
        assert_eq!(was, is, "{name}");
    }
    let new = find(&more, &|n| n.name == "Message 4").unwrap().identity;
    assert!(ids(&after).iter().all(|&id| id != new));
    // The window is the window, whatever its first element.
    assert_eq!(more.identity, before.identity);
}

#[test]
fn no_two_nodes_of_a_tree_share_an_identity() {
    // Two elements given one key, and scroll bars, which aren't elements.
    let mut app = App::new((), |_: &(), cx: &mut Cx<()>| {
        let rows: Vec<Element> = (0..30)
            .map(|i| label(cx, format!("Row {i}")).height(30.0))
            .collect();
        column(vec![
            label(cx, "One").key("same"),
            label(cx, "Two").key("same"),
            scroll(cx).child(column(rows)).height(100.0),
        ])
    })
    .no_font()
    .logical_size(Size::new(300.0, 300.0));
    app.render_once();
    let tree = app.accessibility_tree().unwrap();
    let all = tree.descendants();
    let mut seen = std::collections::HashSet::new();
    for n in &all {
        assert!(seen.insert(n.identity), "{:?} {:?} twice", n.role, n.name);
    }
    // The first keeps the key; the scroll bar's is its container's part,
    // the same next frame.
    assert_eq!(
        find(&tree, &|n| n.name == "One").unwrap().identity,
        ElementKey::new("same")
    );
    let bar = find(&tree, &|n| n.role == Role::ScrollBar).expect("a scroll bar");
    let id = bar.identity;
    app.panes[0].dirty = true;
    app.render_once();
    let again = app.accessibility_tree().unwrap();
    assert_eq!(
        find(&again, &|n| n.role == Role::ScrollBar)
            .unwrap()
            .identity,
        id
    );
}

#[test]
fn a_press_reaches_its_node_though_a_row_came_in_above_it() {
    // A screen reader asks to press "Message 2"; before the press is
    // delivered, a message arrives above it and the rows move down.
    let mut app = chat_app([3, 2, 1]);
    let seen = platform_tree(&mut app);
    let target = identity_of(&seen, "Message 2");
    let place = seen.path_of(target).unwrap();
    arrives(&mut app, 4);
    let now = platform_tree(&mut app);
    // By its place, the press would go to the row that moved into it.
    let there = now.at_path(&place).unwrap();
    assert_eq!(there.name, "Message 3");
    // By its identity, it reaches the row asked for, where it is now.
    deliver(&mut app, now.activate_events_of(target).unwrap());
    assert_eq!(app.state().tapped, Some(2));
}

#[test]
fn a_request_on_a_node_that_went_away_fails() {
    let mut app = chat_app([3, 2, 1]);
    let seen = platform_tree(&mut app);
    let target = identity_of(&seen, "Message 2");
    let place = seen.path_of(target).unwrap();
    // The message is deleted before the press is delivered.
    app.state.messages.retain(|&m| m != 2);
    app.panes[0].dirty = true;
    let now = platform_tree(&mut app);
    // Its place has its neighbour now, which a press by place would hit.
    assert_eq!(now.at_path(&place).unwrap().name, "Message 1");
    assert!(now.path_of(target).is_none());
    assert!(now.activate_events_of(target).is_none());
    assert!(now.act_on(target, |_, n| Some(n.click_events())).is_none());
    // Nothing was pressed: not the row now where it was.
    assert_eq!(app.state().tapped, None);
}

#[test]
fn a_change_walk_reports_a_row_arriving_and_not_the_rows_it_moved() {
    use crate::platform::access::{A11yChange, changes};
    let mut app = chat_app([3, 2, 1]);
    let before = platform_tree(&mut app);
    arrives(&mut app, 4);
    let after = platform_tree(&mut app);
    let found = changes(&before, &after);
    assert!(
        found
            .iter()
            .all(|c| matches!(c, A11yChange::Children(_) | A11yChange::Scrolled(_))),
        "{found:?}"
    );
    assert!(found.iter().any(|c| matches!(c, A11yChange::Children(_))));
}

/// The chat's rows, each memoized (built again only when its message
/// changes) and unkeyed: known by their places.
fn memo_chat(s: &Chat, cx: &mut Cx<Chat>) -> Element {
    let rows = s
        .messages
        .iter()
        .map(|&id| {
            cx.memo(("message", id), id, |cx| {
                column(vec![label(cx, format!("Message {id}"))]).height(40.0)
            })
        })
        .collect();
    column(vec![scroll(cx).child(column(rows)).height(200.0)])
}

#[test]
fn a_memoized_row_that_moved_is_known_by_its_new_place() {
    // A memoized row that moved (built from its cache): its nodes have the
    // identities of where they are now, as a row built afresh there has.
    let app = |view: fn(&Chat, &mut Cx<Chat>) -> Element| {
        let mut app = App::new(
            Chat {
                messages: vec![3, 2, 1],
                ..Chat::default()
            },
            view,
        )
        .no_font()
        .logical_size(Size::new(300.0, 400.0));
        app.render_once();
        app
    };
    let mut memo = app(memo_chat);
    let before = memo.accessibility_tree().unwrap();
    arrives(&mut memo, 4);
    // The same messages, in an app that never had the rows before.
    let fresh_ids: Vec<_> = {
        let mut once = app(memo_chat);
        once.state.messages = vec![4, 3, 2, 1];
        once.panes[0].dirty = true;
        once.render_once();
        once.accessibility_tree()
            .unwrap()
            .descendants()
            .iter()
            .map(|n| (n.name.clone(), n.identity))
            .collect()
    };
    let after = memo.accessibility_tree().unwrap();
    let ids: Vec<_> = after
        .descendants()
        .iter()
        .map(|n| (n.name.clone(), n.identity))
        .collect();
    assert_eq!(ids, fresh_ids);
    let was = find(&before, &|n| n.name == "Message 3").unwrap().identity;
    let is = find(&after, &|n| n.name == "Message 3").unwrap().identity;
    assert_ne!(was, is, "unkeyed, it is known by its place");
}
