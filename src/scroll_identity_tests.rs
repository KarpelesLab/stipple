//! A scroll container's offset, its scroll bar's state and a fling of it
//! follow the container's element from one build to the next, not the order
//! containers were registered in: a banner with a scroller of its own
//! arriving above a keyed list leaves the list where it was scrolled (and
//! its fling on it), and the banner starts at the top; a keyed list that
//! goes takes its offset with it; an unkeyed list with a label arriving
//! above it keeps its offset by its number, as before identities.

use crate::App;
use crate::core::{Cx, Element, ElementKey, LayoutNode, ScrollId};
use crate::geometry::{Point, Size};
use crate::platform::{Touch, TouchPhase};
use crate::widgets::{column, label, scroll};

#[derive(Default)]
struct News {
    /// A banner with a scroller of its own above the list.
    banner: bool,
    /// A label above the list.
    offline: bool,
    /// The list keyed "list".
    keyed: bool,
    /// The list is there.
    hidden: bool,
}

fn news(s: &News, cx: &mut Cx<News>) -> Element {
    let mut page = Vec::new();
    if s.banner {
        let items = (0..4)
            .map(|i| label(cx, format!("Story {i}")).height(30.0))
            .collect();
        page.push(scroll(cx).child(column(items)).height(40.0).key("banner"));
    }
    if s.offline {
        page.push(label(cx, "Offline"));
    }
    if !s.hidden {
        let rows = (0..40)
            .map(|i| label(cx, format!("Row {i}")).height(30.0))
            .collect();
        let list = scroll(cx).child(column(rows)).height(200.0);
        page.push(if s.keyed { list.key("list") } else { list });
    }
    column(page)
}

fn news_app(keyed: bool) -> App<News> {
    let state = News {
        keyed,
        ..News::default()
    };
    let mut app = App::new(state, news)
        .no_font()
        .logical_size(Size::new(300.0, 400.0));
    app.render_once();
    app
}

fn change(app: &mut App<News>, f: impl FnOnce(&mut News)) {
    f(&mut app.state);
    app.panes[0].dirty = true;
    app.render_once();
}

/// The scroll container whose element is keyed `key`, or else the last one
/// (the list), in the frame on screen.
fn container(app: &App<News>, key: Option<&str>) -> Option<ScrollId> {
    fn walk(n: &LayoutNode, out: &mut Vec<(Option<ElementKey>, ScrollId)>) {
        if let Some(id) = n.scroll {
            out.push((n.identity, id));
        }
        n.children.iter().for_each(|c| walk(c, out));
    }
    let mut found = Vec::new();
    walk(app.panes[0].tree.as_ref()?, &mut found);
    match key {
        Some(key) => found
            .iter()
            .find(|(identity, _)| *identity == Some(ElementKey::new(key)))
            .map(|f| f.1),
        None => found.last().map(|f| f.1),
    }
}

fn offset(app: &App<News>, id: ScrollId) -> f64 {
    app.panes[0].scroll_offsets.get(&id).copied().unwrap_or(0.0)
}

/// Scroll the list to `to`, as a wheel would have.
fn scroll_list(app: &mut App<News>, to: f64) {
    let list = container(app, None).unwrap();
    app.panes[0].scroll_offsets.insert(list, to);
    app.panes[0].dirty = true;
    app.render_once();
}

#[test]
fn a_banner_scroller_arriving_above_a_keyed_list_leaves_the_list_where_it_was() {
    let mut app = news_app(true);
    scroll_list(&mut app, 120.0);
    let before = container(&app, Some("list")).unwrap();
    // The banner registers its scroller first: the list's handle moves on,
    // and the banner has the one the list had.
    change(&mut app, |s| s.banner = true);
    let (list, banner) = (
        container(&app, Some("list")).unwrap(),
        container(&app, Some("banner")).unwrap(),
    );
    assert_eq!(banner, before, "the banner took the list's number");
    assert_eq!(offset(&app, list), 120.0);
    assert_eq!(offset(&app, banner), 0.0);
    // Its rows were laid out at that offset: row 4 at the top of the list.
    let top = crate::core::find_scroll(app.panes[0].tree.as_ref().unwrap(), list)
        .unwrap()
        .bounds
        .min_y();
    let row4 = app.find_text("Row 4").unwrap().bounds;
    assert!(
        (row4.min_y() - top).abs() < 0.5,
        "{row4:?} at the top, {top}"
    );
    // The banner going gives the list its number back, offset and all.
    change(&mut app, |s| s.banner = false);
    assert_eq!(offset(&app, container(&app, Some("list")).unwrap()), 120.0);
    // The list going takes its offset with it: the banner, coming back
    // with the list's old number, starts at the top.
    change(&mut app, |s| {
        s.hidden = true;
        s.banner = true;
    });
    assert_eq!(offset(&app, container(&app, Some("banner")).unwrap()), 0.0);
}

#[test]
fn a_label_arriving_above_an_unkeyed_list_leaves_its_offset() {
    let mut app = news_app(false);
    scroll_list(&mut app, 90.0);
    let list = container(&app, None).unwrap();
    // The list's place moved, its number didn't.
    change(&mut app, |s| s.offline = true);
    assert_eq!(container(&app, None), Some(list));
    assert_eq!(offset(&app, list), 90.0);
}

#[test]
fn a_fling_goes_on_on_its_list_when_a_banner_scroller_arrives_above_it() {
    let mut app = news_app(true);
    let ms = std::time::Duration::from_millis;
    let finger = |phase, y| Touch {
        id: 1,
        phase,
        position: Point::new(150.0, y),
    };
    // Flick the list: up 150 px in 50 ms.
    app.touch(finger(TouchPhase::Started, 180.0));
    for i in 1..=5 {
        crate::platform::time::test_clock::advance(ms(10));
        app.touch(finger(TouchPhase::Moved, 180.0 - 30.0 * f64::from(i)));
    }
    app.touch(finger(TouchPhase::Ended, 30.0));
    assert!(app.panes[0].touch.flinging());
    let flung = offset(&app, container(&app, None).unwrap());
    // A banner arrives mid-fling, taking the list's number.
    app.state.banner = true;
    app.panes[0].dirty = true;
    crate::platform::time::test_clock::advance(ms(16));
    assert!(app.advance_fling());
    let (list, banner) = (
        container(&app, Some("list")).unwrap(),
        container(&app, Some("banner")).unwrap(),
    );
    assert!(offset(&app, list) > flung, "the list glides on");
    assert_eq!(offset(&app, banner), 0.0, "the banner doesn't");
}
