//! A frame whose view read, by the handles it hands out as it builds, what
//! the frame before kept under the same numbers for other elements is
//! built again before anything of it is drawn: a list building its rows
//! from its scroll offset under a scroller that comes and goes, a drop
//! target drawn from its drag-over state while another target comes in
//! before it. The first frame shown after the change is right, nothing it
//! asked for is lost, the transitions go on as from one build, and an
//! ordinary frame is built once.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use crate::App;
use crate::app_select::ReadSelection;
use crate::core::{
    Cx, Element, ElementKey, LayoutNode, Menu, MenuItem, NodeContent, ScrollId, Transition,
};
use crate::geometry::{Point, Rect, Size};
use crate::platform::DragOffer;
use crate::render::Color;
use crate::widgets::{
    EditBuffer, ListState, ScrollAlign, SelectionMode, VirtualList, column, label, scroll,
    virtual_list,
};

struct Feed {
    /// A panel with a scroller of its own above the list.
    panel: bool,
    /// A card above the list and a button below it, each with a context
    /// menu (the panel too has one, then).
    cards: bool,
    list: ListState,
    /// The view asks for the focus on the field once.
    focus_once: Cell<bool>,
    /// How many times the view was built.
    builds: Rc<Cell<u32>>,
}

/// A field, maybe a panel scrolling its notes, and a 1,000-row list (20 px
/// rows, 200 px tall) that builds the rows its offset shows.
fn feed(s: &Feed, cx: &mut Cx<Feed>) -> Element {
    s.builds.set(s.builds.get() + 1);
    if s.focus_once.take() {
        cx.focus("name");
    }
    let mut page = vec![label(cx, "Name").on_key(cx, |_, _| {}).key("name")];
    let menu = |what: &str| Menu::new("").item(MenuItem::new(format!("Delete {what}"), |_| {}));
    if s.panel {
        let notes = (0..4)
            .map(|i| label(cx, format!("Note {i}")).height(30.0))
            .collect();
        let panel = scroll(cx).child(column(notes)).height(40.0).key("panel");
        page.push(if s.cards {
            panel.context_menu(cx, menu("panel"))
        } else {
            panel
        });
    }
    if s.cards {
        page.push(
            label(cx, "Card")
                .height(30.0)
                .context_menu(cx, menu("card"))
                .key("card"),
        );
    }
    let spec = VirtualList::fixed(1000, 20.0).height(200.0);
    let list = virtual_list(
        cx,
        &s.list,
        |s| &mut s.list,
        spec,
        |cx, row| label(cx, format!("Row {}", row.index)).selectable(),
    );
    page.push(list.key("list"));
    if s.cards {
        page.push(
            label(cx, "Later")
                .height(30.0)
                .context_menu(cx, menu("later"))
                .key("later"),
        );
    }
    column(page)
}

fn feed_app() -> (App<Feed>, Rc<Cell<u32>>) {
    let builds = Rc::new(Cell::new(0));
    let state = Feed {
        panel: false,
        cards: false,
        list: ListState::new(SelectionMode::Single),
        focus_once: Cell::new(false),
        builds: builds.clone(),
    };
    let mut app = App::new(state, feed)
        .no_font()
        .logical_size(Size::new(300.0, 400.0));
    app.render_once();
    (app, builds)
}

/// Change the state and draw the next frame, as a handler would have;
/// returns how many times that frame built the view.
fn change<S: 'static>(app: &mut App<S>, builds: &Cell<u32>, f: impl FnOnce(&mut S)) -> u32 {
    f(&mut app.state);
    app.panes[0].dirty = true;
    let before = builds.get();
    app.render_once();
    builds.get() - before
}

/// The frame drawn last (not one built since to answer a question).
fn shown<S>(app: &App<S>) -> &LayoutNode {
    app.panes[0].tree.as_ref().expect("a frame was drawn")
}

/// Every text of `n` with where it is drawn.
fn texts(n: &LayoutNode, out: &mut Vec<(String, Rect)>) {
    if let NodeContent::Text { text, .. } = &n.content {
        out.push((text.clone(), n.bounds));
    }
    for c in &n.children {
        texts(c, out);
    }
}

/// The scroll container whose content has a text starting with `what`.
fn container<'a>(n: &'a LayoutNode, what: &str) -> Option<&'a LayoutNode> {
    if let Some(inner) = n.children.iter().find_map(|c| container(c, what)) {
        return Some(inner);
    }
    let mut all = Vec::new();
    texts(n, &mut all);
    (n.scroll.is_some() && all.iter().any(|(t, _)| t.starts_with(what))).then_some(n)
}

/// The list's container, its offset, and the first row it shows.
fn list_shows<S>(app: &App<S>) -> (ScrollId, f64, String) {
    let list = container(shown(app), "Row ").expect("the list");
    let id = list.scroll.unwrap();
    let offset = app.panes[0].scroll_offsets.get(&id).copied().unwrap_or(0.0);
    let mut rows = Vec::new();
    texts(list, &mut rows);
    let top = rows
        .into_iter()
        .filter(|(t, r)| t.starts_with("Row ") && r.max_y() > list.bounds.min_y() + 0.5)
        .min_by(|a, b| a.1.min_y().total_cmp(&b.1.min_y()))
        .expect("a row in view");
    (id, offset, top.0)
}

/// Scroll the list to `to`, as a wheel would have.
fn scroll_list(app: &mut App<Feed>, builds: &Cell<u32>, to: f64) {
    let (id, _, _) = list_shows(app);
    app.panes[0].scroll_offsets.insert(id, to);
    change(app, builds, |_| {});
}

#[test]
fn a_list_under_a_scroller_that_comes_and_goes_shows_its_rows_in_the_first_frame() {
    let (mut app, builds) = feed_app();
    scroll_list(&mut app, &builds, 2000.0);
    let (before, offset, top) = list_shows(&app);
    assert_eq!((offset, top.as_str()), (2000.0, "Row 100"));
    // The panel's scroller takes the list's number. The view read the
    // panel's offset for the list (nothing: the top), and is built again
    // at once with the list's.
    assert_eq!(change(&mut app, &builds, |s| s.panel = true), 2);
    let (list, offset, top) = list_shows(&app);
    assert_ne!(list, before, "the list's handle moved");
    assert_eq!(offset, 2000.0);
    assert_eq!(top, "Row 100", "the rows of its own offset, at once");
    let mut all = Vec::new();
    texts(shown(&app), &mut all);
    assert!(!all.iter().any(|(t, _)| t == "Row 0"), "no rows of the top");
    assert!(!app.panes[0].dirty, "nothing left for the next frame");
    // The panel scrolled, then gone: the list gets its first number back,
    // which held the panel's offset.
    let panel = container(shown(&app), "Note ").unwrap().scroll.unwrap();
    app.panes[0].scroll_offsets.insert(panel, 30.0);
    change(&mut app, &builds, |_| {});
    assert_eq!(change(&mut app, &builds, |s| s.panel = false), 2);
    let (list, offset, top) = list_shows(&app);
    assert_eq!(list, before);
    assert_eq!((offset, top.as_str()), (2000.0, "Row 100"));
    assert!(!app.panes[0].dirty);
}

#[test]
fn a_row_and_a_focus_the_first_build_asked_for_are_kept_in_the_one_drawn() {
    let (mut app, builds) = feed_app();
    scroll_list(&mut app, &builds, 2000.0);
    // In one go: the panel comes, a handler scrolls the list to row 500,
    // and the view asks for the focus once. The first build takes both
    // (it won't ask again) by numbers that moved; the frame is built again
    // with them.
    let built = change(&mut app, &builds, |s| {
        s.panel = true;
        s.focus_once.set(true);
        s.list.scroll_to_row(500, ScrollAlign::Start);
    });
    assert_eq!(built, 2);
    let (_, offset, top) = list_shows(&app);
    assert_eq!((offset, top.as_str()), (10_000.0, "Row 500"));
    let name = find(shown(&app), &|n| {
        n.identity == Some(ElementKey::new("name"))
    });
    let field = name.and_then(|n| n.focus).expect("the field takes focus");
    assert_eq!(app.panes[0].focused, Some(field));
}

#[test]
fn an_open_context_menu_stays_its_elements_in_the_frame_built_again() {
    let (mut app, builds) = feed_app();
    change(&mut app, &builds, |s| s.cards = true);
    scroll_list(&mut app, &builds, 2000.0);
    let card = find(shown(&app), &|n| {
        n.identity == Some(ElementKey::new("card"))
    });
    assert!(app.right_click_at(card.unwrap().bounds.center()));
    app.render_once();
    let menus = |app: &App<Feed>| {
        let mut all = Vec::new();
        texts(shown(app), &mut all);
        let mut items: Vec<_> = all.into_iter().map(|(t, _)| t).collect();
        items.retain(|t| t.starts_with("Delete "));
        items
    };
    assert_eq!(menus(&app), ["Delete card"]);
    // The panel's menu takes the card's number, the card the later
    // button's: the first build gives the menu to the card's new number,
    // and the frame built again finds it from the frame before again.
    assert_eq!(change(&mut app, &builds, |s| s.panel = true), 2);
    assert_eq!(menus(&app), ["Delete card"]);
}

#[test]
fn a_selection_in_a_row_stays_through_the_frame_built_again() {
    let (mut app, builds) = feed_app();
    scroll_list(&mut app, &builds, 2000.0);
    let is_row =
        |n: &LayoutNode| matches!(&n.content, NodeContent::Text { text, .. } if text == "Row 100");
    let key = find(shown(&app), &is_row).unwrap().key.unwrap();
    let mut buffer = EditBuffer::from_text("Row 100");
    buffer.select_all();
    *app.panes[0].read_sel.borrow_mut() = Some(ReadSelection { key, buffer });
    change(&mut app, &builds, |_| {});
    // The first build, by the panel's offset, has no "Row 100": the
    // selection isn't let go for it.
    assert_eq!(change(&mut app, &builds, |s| s.panel = true), 2);
    let sel = app.panes[0].read_sel.borrow();
    assert_eq!(sel.as_ref().map(|s| s.buffer.text()), Some("Row 100"));
}

/// The first node of `n` that `pred` accepts.
fn find<'a>(n: &'a LayoutNode, pred: &dyn Fn(&LayoutNode) -> bool) -> Option<&'a LayoutNode> {
    if pred(n) {
        return Some(n);
    }
    n.children.iter().find_map(|c| find(c, pred))
}

struct Board {
    /// An inbox target, registered before the zone (drawn below it).
    inbox: bool,
    builds: Rc<Cell<u32>>,
}

const OVER: Color = Color::rgb(40, 90, 200);
const IDLE: Color = Color::rgb(230, 230, 230);

/// A drop zone drawn from its drag-over state (its words and, eased, its
/// fill), and maybe an inbox target registered before it, drawn below it.
fn board(s: &Board, cx: &mut Cx<Board>) -> Element {
    s.builds.set(s.builds.get() + 1);
    let inbox = s
        .inbox
        .then(|| cx.register_drop(DragOffer::FILES, |_, _, _| {}));
    let zone = cx.register_drop(DragOffer::FILES, |_, _, _| {});
    let drag = cx.drop_state(zone);
    let words = if drag.over {
        "Release to drop"
    } else {
        "Drop files"
    };
    let mut rows = vec![
        label(cx, words)
            .width(200.0)
            .height(40.0)
            .fill(if drag.over { OVER } else { IDLE })
            .transition(Transition::ease(Duration::from_millis(100)))
            .drop_target(zone)
            .key("zone"),
    ];
    if let Some(inbox) = inbox {
        rows.push(label(cx, "Inbox").height(40.0).drop_target(inbox));
    }
    column(rows)
}

fn board_app() -> (App<Board>, Rc<Cell<u32>>) {
    let builds = Rc::new(Cell::new(0));
    let state = Board {
        inbox: false,
        builds: builds.clone(),
    };
    let mut app = App::new(state, board)
        .no_font()
        .logical_size(Size::new(200.0, 120.0));
    app.render_once();
    (app, builds)
}

/// The zone as drawn: its words and its fill.
fn zone(app: &App<Board>) -> (String, Option<Color>) {
    let zone = find(shown(app), &|n| n.identity == Some(ElementKey::new("zone"))).unwrap();
    let mut words = Vec::new();
    texts(zone, &mut words);
    (words[0].0.clone(), zone.decoration.fill)
}

/// Let the drag-over level and the zone's fill settle.
fn settle(app: &mut App<Board>) {
    for _ in 0..2 {
        app.render_once();
        crate::platform::time::test_clock::advance(Duration::from_millis(400));
    }
    app.render_once();
    assert!(!app.panes[0].animating, "settled");
}

#[test]
fn a_drop_target_whose_handle_moves_mid_drag_shows_its_state_in_the_first_frame() {
    let (mut app, builds) = board_app();
    assert!(app.drag_enter(Point::new(100.0, 20.0), DragOffer::FILES));
    settle(&mut app);
    assert_eq!(zone(&app), ("Release to drop".into(), Some(OVER)));
    let was = app.drop_target().unwrap();
    // The inbox registers first and takes the zone's number: the view read
    // the inbox's state (none) for the zone, and is built again with the
    // zone's own, before the frame is drawn.
    assert_eq!(change(&mut app, &builds, |s| s.inbox = true), 2);
    assert_eq!(zone(&app), ("Release to drop".into(), Some(OVER)));
    assert_ne!(app.drop_target(), Some(was), "the zone's handle moved");
    assert!(!app.panes[0].dirty, "nothing left for the next frame");
    // The fill the first build headed for "Drop files" was undone: it is
    // still at rest, not easing back from a step toward it.
    assert!(!app.panes[0].transitions.animating());
    // And back: the zone gets its first number again.
    settle(&mut app);
    assert_eq!(change(&mut app, &builds, |s| s.inbox = false), 2);
    assert_eq!(zone(&app), ("Release to drop".into(), Some(OVER)));
    assert_eq!(app.drop_target(), Some(was));
    assert!(!app.panes[0].transitions.animating());
}

#[test]
fn an_ordinary_frame_builds_once() {
    let (mut app, builds) = feed_app();
    assert_eq!(builds.get(), 1, "the first frame, a list of a fixed height");
    for to in [0.0, 400.0, 2000.0] {
        let (id, _, _) = list_shows(&app);
        app.panes[0].scroll_offsets.insert(id, to);
        assert_eq!(change(&mut app, &builds, |_| {}), 1);
    }
    assert_eq!(change(&mut app, &builds, |s| s.list.select(3)), 1);
    let (mut board, board_builds) = board_app();
    assert_eq!(board_builds.get(), 1);
    assert!(board.drag_enter(Point::new(100.0, 20.0), DragOffer::FILES));
    assert_eq!(change(&mut board, &board_builds, |_| {}), 1, "mid-drag");
    board.drag_leave();
    assert_eq!(change(&mut board, &board_builds, |_| {}), 1);
}

struct Pages {
    /// A banner with a scroller of its own above the keyed list.
    banner: bool,
    builds: Rc<Cell<u32>>,
}

/// Plain scroll containers, whose offsets the view doesn't read.
fn pages(s: &Pages, cx: &mut Cx<Pages>) -> Element {
    s.builds.set(s.builds.get() + 1);
    let mut page = Vec::new();
    if s.banner {
        page.push(scroll(cx).child(label(cx, "News")).height(30.0));
    }
    let rows = (0..40)
        .map(|i| label(cx, format!("Row {i}")).height(30.0))
        .collect();
    page.push(scroll(cx).child(column(rows)).height(200.0).key("list"));
    column(page)
}

#[test]
fn handles_that_move_under_a_view_that_read_none_of_them_build_once() {
    let builds = Rc::new(Cell::new(0));
    let state = Pages {
        banner: false,
        builds: builds.clone(),
    };
    let mut app = App::new(state, pages)
        .no_font()
        .logical_size(Size::new(300.0, 400.0));
    app.render_once();
    let list = container(shown(&app), "Row ").unwrap().scroll.unwrap();
    app.panes[0].scroll_offsets.insert(list, 120.0);
    change(&mut app, &builds, |_| {});
    // The banner takes the list's number; the list keeps its offset by its
    // key, which the layout applies: nothing to build again, now or later.
    assert_eq!(change(&mut app, &builds, |s| s.banner = true), 1);
    let now = container(shown(&app), "Row ").unwrap().scroll.unwrap();
    assert_ne!(now, list);
    assert_eq!(app.panes[0].scroll_offsets.get(&now), Some(&120.0));
    assert!(!app.panes[0].dirty);
}

struct Filled {
    list: ListState,
    builds: Rc<Cell<u32>>,
}

/// An app bar over a list that fills the rest of the window.
fn filled(s: &Filled, cx: &mut Cx<Filled>) -> Element {
    s.builds.set(s.builds.get() + 1);
    let bar = label(cx, "Title").height(100.0);
    let spec = VirtualList::fixed(1000, 20.0);
    let list = virtual_list(
        cx,
        &s.list,
        |s| &mut s.list,
        spec,
        |cx, row| label(cx, format!("Row {}", row.index)),
    );
    column(vec![bar, list.grow(1.0)])
}

#[test]
fn a_list_filling_its_parent_is_built_for_its_height_in_the_first_frame() {
    let builds = Rc::new(Cell::new(0));
    let state = Filled {
        list: ListState::new(SelectionMode::None),
        builds: builds.clone(),
    };
    let mut app = App::new(state, filled)
        .no_font()
        .logical_size(Size::new(300.0, 400.0));
    app.render_once();
    // Built for the window's height first, then for the 300 px the layout
    // gave it, before the frame was drawn.
    assert_eq!(builds.get(), 2);
    assert!(!app.panes[0].dirty);
    let rows = |app: &App<Filled>| {
        let mut all = Vec::new();
        texts(shown(app), &mut all);
        all.into_iter()
            .map(|(t, _)| t)
            .filter(|t| t.starts_with("Row "))
            .collect::<Vec<_>>()
    };
    let first = rows(&app);
    assert_eq!(change(&mut app, &builds, |_| {}), 1);
    assert_eq!(rows(&app), first, "the rows its height shows");
}
