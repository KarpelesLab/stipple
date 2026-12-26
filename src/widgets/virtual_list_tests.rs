//! `virtual_list` through the `App`: scrolling to a row from code, following
//! the end as rows are appended, filling the parent, plain rows, the
//! near-the-end hook, keyed scroll containers, and the controls a row holds
//! as assistive technologies see them.

use crate::App;
use crate::core::{AccessNode, AccessPosition, Axis, Cx, Element, Role};
use crate::geometry::{Point, Size};
use crate::render::Color;
use crate::widgets::{
    ListState, ScrollAlign, SelectionMode, VirtualList, button, column, virtual_list,
};

const ROW: f64 = 24.0;

struct Feed {
    list: ListState,
    rows: usize,
    /// Rows the end hook asked for.
    pages: usize,
    /// A scroll container built before the list, some of the time.
    banner: bool,
}

impl Feed {
    fn new(rows: usize) -> Self {
        Feed {
            list: ListState::new(SelectionMode::Single),
            rows,
            pages: 0,
            banner: false,
        }
    }
}

fn row(i: usize) -> Element {
    Element::text(format!("Row {i}"), 14.0, Color::BLACK)
}

/// A 320×300 window with `spec` built for the feed's rows under a 50px
/// header.
fn app(feed: Feed, spec: fn(&Feed) -> VirtualList<'static, Feed>) -> App<Feed> {
    App::new(feed, move |s: &Feed, cx: &mut Cx<Feed>| {
        let banner = if s.banner {
            let id = cx.register_scroll();
            Element::stack(crate::core::Axis::Vertical, vec![]).scrollable(id)
        } else {
            Element::boxed(Default::default())
        };
        let list = virtual_list(cx, &s.list, |s| &mut s.list, spec(s), |_, r| row(r.index));
        column(vec![
            banner,
            Element::boxed(Default::default()).height(50.0),
            list,
        ])
    })
    .no_font()
    .logical_size(Size::new(320.0, 300.0))
}

fn items(app: &App<Feed>) -> Vec<AccessNode> {
    let a = app.accessibility_tree().unwrap();
    a.descendants()
        .into_iter()
        .filter(|n| n.role == Role::ListItem)
        .cloned()
        .collect()
}

/// The rows that are (at least partly) inside the list's viewport.
fn shown(app: &App<Feed>) -> Vec<String> {
    let a = app.accessibility_tree().unwrap();
    let list = a
        .descendants()
        .into_iter()
        .find(|n| n.role == Role::List)
        .unwrap()
        .clone();
    let view = list.bounds;
    items(app)
        .into_iter()
        .filter(|n| n.bounds.max_y() > view.min_y() + 1.5 && n.bounds.min_y() < view.max_y() - 1.5)
        .map(|n| n.name)
        .collect()
}

fn update(app: &mut App<Feed>, f: impl FnOnce(&mut Feed) + Send + 'static) {
    app.handle().update(f);
    assert!(app.run_pending());
    app.render_once();
}

#[test]
fn a_handler_scrolls_to_a_row_and_aligns_it() {
    let mut app = app(Feed::new(10_000), |s| {
        VirtualList::fixed(s.rows, ROW).height(240.0)
    });
    app.render_once();
    assert_eq!(shown(&app).first().map(String::as_str), Some("Row 0"));

    update(&mut app, |s| {
        s.list.scroll_to_row(5_000, ScrollAlign::Start)
    });
    // Shown in the very frame built for it.
    let rows = shown(&app);
    assert_eq!(
        rows.first().map(String::as_str),
        Some("Row 5000"),
        "{rows:?}"
    );

    update(&mut app, |s| s.list.scroll_to_row(100, ScrollAlign::End));
    assert_eq!(shown(&app).last().map(String::as_str), Some("Row 100"));

    update(&mut app, |s| s.list.scroll_to_row(300, ScrollAlign::Center));
    let rows = shown(&app);
    let mid = rows.iter().position(|r| r == "Row 300").unwrap();
    assert!(mid.abs_diff(rows.len() / 2) <= 1, "{rows:?}");

    // Nearest: a row already in view doesn't move the list.
    update(&mut app, |s| s.list.reveal(302));
    assert_eq!(shown(&app), rows);
    // One just below it scrolls it to the bottom edge.
    update(&mut app, |s| s.list.reveal(320));
    assert_eq!(shown(&app).last().map(String::as_str), Some("Row 320"));
}

#[test]
fn built_rows_say_their_place_among_all_the_rows() {
    let mut app = app(Feed::new(10_000), |s| {
        VirtualList::fixed(s.rows, ROW).height(240.0)
    });
    update(&mut app, |s| {
        s.list.scroll_to_row(5_000, ScrollAlign::Start)
    });
    let tree = crate::to_platform_a11y(&app.accessibility_tree().unwrap());
    let paths = tree.find_paths(&|n| n.name == "Row 5000");
    let path = paths.last().expect("Row 5000 is built");
    // The row's text is inside the item.
    let item = (0..path.len())
        .rev()
        .map(|k| &path[..k])
        .find(|p| tree.at_path(p).unwrap().role == crate::platform::A11yRole::ListItem)
        .or_else(|| {
            (tree.at_path(path).unwrap().role == crate::platform::A11yRole::ListItem)
                .then_some(&path[..])
        })
        .expect("a list item");
    let at = tree.set_position(item).unwrap();
    assert_eq!((at.position, at.size), (5_001, 10_000));
}

#[test]
fn sticking_to_the_end_follows_appends_until_scrolled_up() {
    let mut app = app(Feed::new(100), |s| {
        VirtualList::fixed(s.rows, ROW)
            .height(240.0)
            .stick_to_end(true)
    });
    app.render_once();
    // It opens at the end.
    assert_eq!(shown(&app).last().map(String::as_str), Some("Row 99"));

    update(&mut app, |s| s.rows += 5);
    assert_eq!(shown(&app).last().map(String::as_str), Some("Row 104"));

    // Scrolled up, it stays where it was as rows come in.
    app.hover_at(Point::new(100.0, 150.0));
    assert!(app.scroll_by(-10.0 * ROW));
    app.render_once();
    let before = shown(&app);
    assert!(!before.contains(&"Row 104".to_string()));
    update(&mut app, |s| s.rows += 5);
    assert_eq!(shown(&app), before);

    // Back at the end, it follows again.
    assert!(app.scroll_by(1e6));
    app.render_once();
    update(&mut app, |s| s.rows += 3);
    assert_eq!(shown(&app).last().map(String::as_str), Some("Row 112"));
}

#[test]
fn with_no_height_it_fills_the_rest_of_the_column() {
    let mut app = app(Feed::new(1_000), |s| VirtualList::fixed(s.rows, ROW));
    app.render_once();
    app.render_once();
    let a = app.accessibility_tree().unwrap();
    let list = a
        .descendants()
        .into_iter()
        .find(|n| n.role == Role::List)
        .unwrap();
    // 300px window, 50px header.
    assert!(
        (list.bounds.min_y() - 50.0).abs() < 0.5,
        "{:?}",
        list.bounds
    );
    assert!(
        (list.bounds.max_y() - 300.0).abs() < 0.5,
        "{:?}",
        list.bounds
    );
    let scroll = list.scroll.unwrap();
    assert!((scroll.viewport - 250.0).abs() < 0.5, "{scroll:?}");
    // The rows cover the whole viewport, and not many more are built.
    let rows = shown(&app);
    assert_eq!(rows.len(), (248.0 / ROW).ceil() as usize);
    assert!(items(&app).len() <= rows.len() + 2 * crate::widgets::DEFAULT_OVERSCAN + 1);

    // Following the end works out the height the layout gives it, too.
    let mut app = self::app(Feed::new(1_000), |s| {
        VirtualList::fixed(s.rows, ROW).stick_to_end(true)
    });
    app.render_once();
    app.render_once();
    assert_eq!(shown(&app).last().map(String::as_str), Some("Row 999"));
}

#[test]
fn plain_rows_have_no_frame_and_select_nothing() {
    let mut app = app(Feed::new(50), |s| {
        VirtualList::fixed(s.rows, ROW).height(240.0).plain(true)
    })
    // An overlay bar takes no width, so the rows span the list on every
    // platform (a classic bar would leave them 12 px short).
    .theme({
        let mut theme = crate::Theme::light();
        theme.scroll_bar = crate::style::ScrollBarLook::OVERLAY;
        theme
    });
    app.render_once();
    let first = items(&app).into_iter().next().unwrap();
    // Edge to edge: no frame inset, no padding.
    assert_eq!(first.bounds.min_x(), 0.0);
    assert_eq!(first.bounds.min_y(), 50.0);
    assert_eq!(first.bounds.width(), 320.0);
    app.click_at(Point::new(100.0, 50.0 + ROW * 1.5));
    app.render_once();
    assert_eq!(app.state().list.selected_count(), 0);
    assert!(items(&app).iter().all(|n| !n.selected));
}

#[test]
fn the_end_hook_runs_once_per_row_count_near_the_end() {
    let mut app = app(Feed::new(20), |s| {
        VirtualList::fixed(s.rows, ROW)
            .height(240.0)
            .on_end_reached(100.0, |s: &mut Feed| s.pages += 1)
    });
    app.render_once();
    // 480px of rows in a 240px viewport: 240px from the end.
    assert!(!app.run_pending());
    app.hover_at(Point::new(100.0, 150.0));
    assert!(app.scroll_by(150.0));
    app.render_once();
    assert!(app.run_pending());
    assert_eq!(app.state().pages, 1);
    // Still near the end, same rows: it doesn't run again.
    assert!(app.scroll_by(10.0));
    app.render_once();
    assert!(!app.run_pending());
    // The page came in: near its end again, it runs again.
    update(&mut app, |s| s.rows += 20);
    assert!(!app.run_pending());
    assert!(app.scroll_by(1e6));
    app.render_once();
    assert!(app.run_pending());
    assert_eq!(app.state().pages, 2);
}

#[test]
fn a_keyed_list_keeps_its_offset_when_containers_come_and_go_before_it() {
    let spec: fn(&Feed) -> VirtualList<'static, Feed> = |s| {
        VirtualList::fixed(s.rows, ROW)
            .height(240.0)
            .scroll_key("feed")
    };
    let mut app = app(Feed::new(1_000), spec);
    app.render_once();
    update(&mut app, |s| s.list.scroll_to_row(500, ScrollAlign::Start));
    assert_eq!(shown(&app).first().map(String::as_str), Some("Row 500"));
    // Another scroll container now comes first: the list's id doesn't move.
    update(&mut app, |s| s.banner = true);
    assert_eq!(shown(&app).first().map(String::as_str), Some("Row 500"));
}

/// A plain list's rows of buttons (issue #121): each row's `Open` and
/// `Share`.
struct Cards {
    list: ListState,
    taps: u32,
}

fn cards(s: &Cards, cx: &mut Cx<Cards>) -> Element {
    let spec = VirtualList::fixed(3, 48.0).plain(true);
    virtual_list(
        cx,
        &s.list,
        |s| &mut s.list,
        spec,
        |cx, row| {
            let i = row.index;
            Element::stack(
                Axis::Horizontal,
                vec![
                    button(cx, format!("Open {i}")).on_tap(cx, |s: &mut Cards| s.taps += 1),
                    button(cx, format!("Share {i}")).on_tap(cx, |s: &mut Cards| s.taps += 1),
                ],
            )
        },
    )
}

#[test]
fn a_plain_rows_controls_are_its_items_children() {
    let mut app = App::new(
        Cards {
            list: ListState::new(SelectionMode::None),
            taps: 0,
        },
        cards,
    )
    .logical_size(Size::new(400.0, 300.0));
    app.render_once();
    let tree = app.accessibility_tree().unwrap();
    let shape: Vec<String> = tree
        .descendants()
        .iter()
        .map(|n| format!("{:?} {:?}", n.role, n.name))
        .collect();
    assert!(app.find(Role::Button, "Open 1").is_some(), "{shape:#?}");
    assert!(app.click(Role::Button, "Open 1"));
    assert_eq!(app.state().taps, 1);
    assert!(app.click(Role::Button, "Share 2"));
    assert_eq!(app.state().taps, 2);

    // Each row's item holds its two buttons, and keeps its place.
    let tree = app.accessibility_tree().unwrap();
    let items: Vec<&AccessNode> = tree
        .descendants()
        .into_iter()
        .filter(|n| n.role == Role::ListItem)
        .collect();
    assert_eq!(items.len(), 3, "{shape:#?}");
    for (i, item) in items.iter().enumerate() {
        let held: Vec<(Role, &str)> = item
            .children
            .iter()
            .map(|c| (c.role, c.name.as_str()))
            .collect();
        let (open, share) = (format!("Open {i}"), format!("Share {i}"));
        assert_eq!(
            held,
            [
                (Role::Button, open.as_str()),
                (Role::Button, share.as_str())
            ]
        );
        assert_eq!(item.position, Some(AccessPosition::new(i, 3)));
        // Within the row.
        for c in &item.children {
            assert!(item.bounds.contains(c.bounds.center()), "{c:?} in {item:?}");
        }
    }
    // The platforms read the second as "2 of 3".
    let platform = crate::to_platform_a11y(&tree);
    let paths = platform.find_paths(&|n| n.name == "Open 1");
    let button = paths.last().expect("the button is in the tree");
    let item = &button[..button.len() - 1];
    assert_eq!(
        platform.at_path(item).unwrap().role,
        crate::platform::A11yRole::ListItem
    );
    let at = platform.set_position(item).unwrap();
    assert_eq!((at.position, at.size), (2, 3));
}

#[test]
fn a_plain_row_of_text_stays_one_named_item() {
    let mut app = app(Feed::new(50), |s| {
        VirtualList::fixed(s.rows, ROW).height(240.0).plain(true)
    });
    app.render_once();
    let rows = items(&app);
    assert!(rows.len() >= 10, "{rows:?}");
    for (i, item) in rows.iter().enumerate() {
        assert_eq!(item.name, format!("Row {i}"));
        assert!(item.children.is_empty(), "{item:?}");
        assert_eq!(item.position, Some(AccessPosition::new(i, 50)));
    }
    assert!(app.find(Role::ListItem, "Row 3").is_some());
    // Nothing of a row is left over beside its item.
    let tree = app.accessibility_tree().unwrap();
    assert!(!tree.descendants().iter().any(|n| n.role == Role::Text));
}

/// A selectable list whose rows have a delete button beside their text.
struct Inbox {
    list: ListState,
    deleted: Vec<usize>,
}

#[test]
fn a_selectable_rows_button_is_reachable_and_the_row_keeps_its_selection() {
    let mut app = App::new(
        Inbox {
            list: ListState::new(SelectionMode::Single),
            deleted: Vec::new(),
        },
        |s: &Inbox, cx: &mut Cx<Inbox>| {
            let spec = VirtualList::fixed(5, 40.0).height(200.0);
            virtual_list(
                cx,
                &s.list,
                |s| &mut s.list,
                spec,
                |cx, row| {
                    let i = row.index;
                    Element::stack(
                        Axis::Horizontal,
                        vec![
                            Element::text(format!("Mail {i}"), 14.0, Color::BLACK).grow(1.0),
                            button(cx, "Delete").on_tap(cx, move |s: &mut Inbox| s.deleted.push(i)),
                        ],
                    )
                },
            )
        },
    )
    .no_font()
    .logical_size(Size::new(320.0, 300.0));
    app.render_once();
    // Select the second row from code: its item says so, and holds its
    // text and its button.
    app.handle().update(|s: &mut Inbox| s.list.select(1));
    assert!(app.run_pending());
    app.render_once();
    let tree = app.accessibility_tree().unwrap();
    let items: Vec<&AccessNode> = tree
        .descendants()
        .into_iter()
        .filter(|n| n.role == Role::ListItem)
        .collect();
    assert_eq!(items.len(), 5);
    let second = items[1];
    assert!(second.selected);
    assert_eq!(second.position, Some(AccessPosition::new(1, 5)));
    let held: Vec<(Role, &str)> = second
        .children
        .iter()
        .map(|c| (c.role, c.name.as_str()))
        .collect();
    assert_eq!(held, [(Role::Text, "Mail 1"), (Role::Button, "Delete")]);
    // The third row's button deletes the third row.
    let delete = app.find_all(Role::Button, "Delete")[2].bounds.center();
    assert!(app.click_at(delete));
    assert_eq!(app.state().deleted, [2]);
}

/// Rows of cards the builder labels ("Card 0", "Card 1"), each holding its
/// `Open` and `Share` buttons; the last row is text only, unlabelled.
struct Labelled {
    list: ListState,
    plain: bool,
}

/// The list in a column: the tree's root reads as the window, whatever it
/// is, so a list at the root wouldn't be one (to the web, its items with
/// nothing of their own would be a listbox's options).
fn labelled(s: &Labelled, cx: &mut Cx<Labelled>) -> Element {
    let spec = VirtualList::fixed(3, 48.0).height(240.0).plain(s.plain);
    let list = virtual_list(
        cx,
        &s.list,
        |s| &mut s.list,
        spec,
        |cx, row| {
            let i = row.index;
            if i == 2 {
                return Element::text(format!("Note {i}"), 14.0, Color::BLACK);
            }
            Element::stack(
                Axis::Horizontal,
                vec![
                    button(cx, format!("Open {i}")).on_tap(cx, |_: &mut Labelled| {}),
                    button(cx, format!("Share {i}")).on_tap(cx, |_: &mut Labelled| {}),
                ],
            )
            .a11y_label(format!("Card {i}"))
        },
    );
    Element::stack(Axis::Vertical, vec![list])
}

fn labelled_app(plain: bool, mode: SelectionMode) -> App<Labelled> {
    let mut app = App::new(
        Labelled {
            list: ListState::new(mode),
            plain,
        },
        labelled,
    )
    .no_font()
    .logical_size(Size::new(400.0, 300.0));
    app.render_once();
    app
}

/// A list item as [`named_items`] reads it: its name, whether it is
/// selected, and the role and name of each of its children.
type Item = (String, bool, Vec<(Role, String)>);

/// The list items.
fn named_items(app: &App<Labelled>) -> Vec<Item> {
    let tree = app.accessibility_tree().unwrap();
    tree.descendants()
        .into_iter()
        .filter(|n| n.role == Role::ListItem)
        .map(|n| {
            let held = n
                .children
                .iter()
                .map(|c| (c.role, c.name.clone()))
                .collect();
            (n.name.clone(), n.selected, held)
        })
        .collect()
}

/// The card rows (and the row of text) as `named_items` reads them, with
/// `selected` the row that is.
fn expected_cards(selected: Option<usize>) -> Vec<Item> {
    let card = |i: usize| {
        (
            format!("Card {i}"),
            selected == Some(i),
            vec![
                (Role::Button, format!("Open {i}")),
                (Role::Button, format!("Share {i}")),
            ],
        )
    };
    vec![
        card(0),
        card(1),
        ("Note 2".into(), selected == Some(2), Vec::new()),
    ]
}

#[test]
fn a_plain_rows_label_names_its_item_holding_its_buttons() {
    let mut app = labelled_app(true, SelectionMode::None);
    assert_eq!(named_items(&app), expected_cards(None));
    assert!(app.find(Role::ListItem, "Card 1").is_some());
    assert!(app.find(Role::Button, "Share 1").is_some());
    // The label is the item's only: the content doesn't say it again.
    let tree = app.accessibility_tree().unwrap();
    let named = |name: &str| {
        tree.descendants()
            .iter()
            .filter(|n| n.name == name)
            .map(|n| n.role)
            .collect::<Vec<_>>()
    };
    assert_eq!(named("Card 1"), [Role::ListItem]);

    // Each platform gets the name on the item.
    let platform = crate::to_platform_a11y(&tree);
    let paths = platform.find_paths(&|n| n.name == "Card 1");
    assert_eq!(paths.len(), 1);
    let item = platform.at_path(&paths[0]).unwrap();
    assert_eq!(item.role, crate::platform::A11yRole::ListItem);
    assert_eq!(item.children.len(), 2);
    let at = platform.set_position(&paths[0]).unwrap();
    assert_eq!((at.position, at.size), (2, 3));
    // UI Automation's Name; the web overlay's `aria-label` on a `listitem`
    // holding its buttons.
    assert_eq!(
        crate::platform::uia_logic::uia_name(&platform, item),
        "Card 1"
    );
    let json = crate::platform::access::aria_json(&platform);
    assert!(json.contains(r#""r":"listitem","n":"Card 1""#), "{json}");
    assert!(json.contains(r#""r":"listitem","n":"Note 2""#), "{json}");
}

#[test]
fn a_selectable_rows_label_names_its_selected_item() {
    let mut app = labelled_app(false, SelectionMode::Single);
    app.handle().update(|s: &mut Labelled| s.list.select(1));
    assert!(app.run_pending());
    app.render_once();
    assert_eq!(named_items(&app), expected_cards(Some(1)));
    // Selected and named, as Windows announces it.
    let platform = crate::to_platform_a11y(&app.accessibility_tree().unwrap());
    let paths = platform.find_paths(&|n| n.name == "Card 1");
    let item = platform.at_path(&paths[0]).unwrap();
    assert!(item.selected);
    assert_eq!(
        crate::platform::uia_logic::uia_name(&platform, item),
        "Card 1"
    );
}
