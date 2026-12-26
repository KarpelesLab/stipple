//! A pointer at rest over a list that scrolls (issue #123): the hover goes
//! to what comes under the pointer, whatever scrolled it (the wheel, code,
//! the keys), and what is drawn over an element (the theme's hover and
//! press highlight) is cut by the list's clip like the element itself.
//! Rendered off-screen in software.

use std::cell::RefCell;

use crate::App;
use crate::core::{
    Cx, Element, KeyInput, PointerEvent, PointerEventKind as Kind, ScrollId, ScrollRequests,
};
use crate::geometry::{Point, Size};
use crate::layout::Axis;
use crate::platform::{ButtonState, Event, PointerButton, ScrollDelta, Touch, TouchPhase};
use crate::render::{Color, Pixmap};
use crate::widgets::{column, label, scroll};

const RED: Color = Color::rgb(255, 0, 0);

thread_local! {
    /// The list's scroll requests and id, as the view last built it: what
    /// the app's code scrolls it with.
    static LIST: RefCell<Option<(ScrollRequests, ScrollId)>> = const { RefCell::new(None) };
}

/// The rows tapped.
#[derive(Debug, Default)]
struct Taps(Vec<usize>);

/// A 60 px header over a list of 30 rows 50 px tall that each tap into
/// the state: in a 300×400 window, row `i` is at y `60 + 50 i` until the
/// list scrolls. Down, with the list focused, scrolls it to 75 px.
fn view(_: &Taps, cx: &mut Cx<Taps>) -> Element {
    let rows = (0..30)
        .map(|i| {
            label(cx, format!("Row {i}"))
                .height(50.0)
                .on_tap(cx, move |taps: &mut Taps| taps.0.push(i))
        })
        .collect();
    let list = scroll(cx).children(rows);
    let id = list.scroll.expect("a scroll container");
    let requests = cx.scroll_requests();
    LIST.with(|l| *l.borrow_mut() = Some((requests.clone(), id)));
    let list = list.on_key(cx, move |_: &mut Taps, key: &KeyInput| {
        if *key == KeyInput::Down {
            requests.scroll_to(id, 75.0);
        }
    });
    column(vec![label(cx, "Header").height(60.0), list]).grow(1.0)
}

/// The app, motion reduced so highlights switch without fading, and its
/// first frame.
fn app() -> (App<Taps>, Pixmap) {
    crate::anim::set_reduced_motion(Some(true));
    let mut app = App::new(Taps::default(), view)
        .no_font()
        .logical_size(Size::new(300.0, 400.0));
    let fresh = app.render_once();
    (app, fresh)
}

fn moved(x: f64, y: f64) -> Event {
    Event::PointerMoved {
        position: Point::new(x, y),
    }
}

fn button(state: ButtonState, x: f64, y: f64) -> Event {
    Event::PointerButton {
        button: PointerButton::Left,
        state,
        position: Point::new(x, y),
    }
}

/// The issue's own steps: hover row 1, scroll the list 75 px under the
/// pointer with the wheel.
#[test]
fn after_the_wheel_the_hover_is_what_is_under_the_pointer() {
    let (mut app, fresh) = app();
    let background = fresh.pixel(250, 50);
    // Row 1 is at y 110..160.
    assert!(app.hover_at(Point::new(100.0, 135.0)));
    let hovered = app.render_once();
    assert_ne!(hovered.pixel(250, 135), background, "lit");
    // Scrolled to y 35..85: its top 25 px are above the list, which starts
    // at y 60. The pointer hasn't moved, and is over row 3 (y 135..185).
    assert!(app.scroll_by(75.0));
    let scrolled = app.render_once();
    assert_eq!(scrolled.pixel(250, 50), background, "the header isn't lit");
    assert_eq!(scrolled.pixel(250, 70), background, "row 1 isn't");
    assert_ne!(scrolled.pixel(250, 170), background, "row 3 is");
    crate::anim::set_reduced_motion(None);
}

/// The row under the pointer scrolls partly out of the list and stays under
/// it: its highlight shows only where the row does.
#[test]
fn the_hover_highlight_is_cut_by_the_list() {
    let (mut app, fresh) = app();
    let background = fresh.pixel(250, 50);
    // Row 0 is at y 60..110; scrolled 25 px, at y 35..85, still under the
    // pointer at y 62.
    assert!(app.hover_at(Point::new(100.0, 62.0)));
    assert!(app.scroll_by(25.0));
    let scrolled = app.render_once();
    assert_ne!(scrolled.pixel(250, 70), background, "row 0 is lit");
    assert_eq!(scrolled.pixel(250, 50), background, "over the header, not");
    assert_eq!(scrolled.pixel(250, 59), background);
    crate::anim::set_reduced_motion(None);
}

/// The app scrolls the list itself (`ScrollRequests::scroll_to`).
#[test]
fn after_a_scroll_from_code_the_hover_follows() {
    let (mut app, fresh) = app();
    let background = fresh.pixel(250, 50);
    assert!(app.hover_at(Point::new(100.0, 135.0)));
    let _ = app.render_once();
    let (requests, id) = LIST.with(|l| l.borrow().clone()).expect("the list");
    requests.scroll_to(id, 75.0);
    let scrolled = app.render_once();
    assert_eq!(app.panes[0].scroll_offsets.get(&id), Some(&75.0));
    assert_eq!(scrolled.pixel(250, 50), background);
    assert_eq!(scrolled.pixel(250, 70), background, "row 1 isn't lit");
    assert_ne!(scrolled.pixel(250, 170), background, "row 3 is");
    crate::anim::set_reduced_motion(None);
}

/// A key scrolls the list (its handler asks for the scroll).
#[test]
fn after_a_scroll_by_keys_the_hover_follows() {
    let (mut app, fresh) = app();
    let background = fresh.pixel(250, 50);
    // Tab focuses the list, the first thing that takes the keys.
    assert!(app.focus_next());
    let list = app.panes[0].tree.as_ref().expect("a frame").children[1].focus;
    assert!(list.is_some() && app.panes[0].focused == list);
    assert!(app.hover_at(Point::new(100.0, 135.0)));
    let _ = app.render_once();
    assert!(app.press_key(KeyInput::Down));
    let scrolled = app.render_once();
    let (_, id) = LIST.with(|l| l.borrow().clone()).expect("the list");
    assert_eq!(app.panes[0].scroll_offsets.get(&id), Some(&75.0));
    // (Away from the focus ring along the list's edges.)
    assert_eq!(scrolled.pixel(250, 30), background);
    assert_eq!(scrolled.pixel(250, 70), background, "row 1 isn't lit");
    assert_ne!(scrolled.pixel(250, 170), background, "row 3 is");
    crate::anim::set_reduced_motion(None);
}

/// A press held while the wheel scrolls keeps the row it went down on: its
/// press highlight follows it (cut by the list), the hover goes to the row
/// under the pointer, and releasing there clicks neither.
#[test]
fn a_press_held_while_the_list_scrolls_keeps_its_row() {
    let (mut app, fresh) = app();
    let background = fresh.pixel(250, 50);
    app.pointer_event(moved(100.0, 135.0));
    app.pointer_event(button(ButtonState::Pressed, 100.0, 135.0));
    let pressed = app.panes[0].pressed;
    assert!(pressed.is_some(), "row 1");
    app.pointer_event(Event::Scroll {
        delta: ScrollDelta::pixels(0.0, 75.0),
    });
    let scrolled = app.render_once();
    assert_eq!(app.panes[0].pressed, pressed, "still row 1");
    assert_ne!(app.panes[0].hovered, pressed, "row 3 is hovered");
    // Row 1, at y 35..85, is tinted where it shows; row 3 is hovered.
    assert_ne!(scrolled.pixel(250, 70), background);
    assert_eq!(scrolled.pixel(250, 50), background, "not over the header");
    assert_ne!(scrolled.pixel(250, 170), background);
    app.pointer_event(button(ButtonState::Released, 100.0, 135.0));
    assert!(
        app.state().0.is_empty(),
        "nothing clicked: {:?}",
        app.state()
    );
    crate::anim::set_reduced_motion(None);
}

/// A finger has no hover: a list scrolled under where it tapped lights
/// nothing.
#[test]
fn a_finger_leaves_no_hover_behind() {
    let (mut app, fresh) = app();
    let background = fresh.pixel(250, 50);
    let at = Point::new(100.0, 135.0);
    app.touch(Touch::new(1, TouchPhase::Started, at));
    app.touch(Touch::new(1, TouchPhase::Ended, at));
    assert_eq!(app.state().0, [1], "row 1 tapped");
    let _ = app.render_once();
    assert!(app.scroll_by(75.0));
    let scrolled = app.render_once();
    assert!(app.panes[0].hovered.is_none());
    assert!(app.panes[0].highlight_alphas.is_empty());
    assert_eq!(scrolled.pixel(250, 170), background, "row 3 isn't lit");
    crate::anim::set_reduced_motion(None);
}

/// `.hovered` looks follow what scrolls under the pointer, a frame later
/// (the view is built again with the new states).
#[test]
fn hovered_looks_follow_what_scrolls_under_the_pointer() {
    let mut app = App::new((), |_: &(), cx: &mut Cx<()>| {
        let rows = (0..10)
            .map(|_| {
                Element::stack(Axis::Vertical, vec![])
                    .height(50.0)
                    .hovered(|e| e.fill(RED))
            })
            .collect();
        scroll(cx).children(rows)
    })
    .no_font()
    .logical_size(Size::new(200.0, 100.0));
    let fill = |app: &App<()>, i: usize| {
        app.panes[0].tree.as_ref().expect("a frame").children[i]
            .decoration
            .fill
    };
    let _ = app.render_frame();
    assert!(app.hover_at(Point::new(10.0, 20.0)));
    let _ = app.render_frame();
    assert_eq!(fill(&app, 0), Some(RED));
    assert!(app.scroll_by(50.0));
    let _ = app.render_frame();
    assert!(app.panes[0].dirty, "built again with the new states");
    let _ = app.render_frame();
    assert_eq!(fill(&app, 0), None, "scrolled away");
    assert_eq!(fill(&app, 1), Some(RED), "under the pointer now");
    assert!(!app.panes[0].dirty, "and that's that");
}

#[derive(Default)]
struct Log(Vec<(usize, Kind)>);

/// The pointer handlers hear the scroll move them: the row the pointer was
/// over its `Leave`, the one under it now a move.
#[test]
fn pointer_handlers_hear_what_scrolls_under_the_pointer() {
    let mut app = App::new(Log::default(), |_: &Log, cx: &mut Cx<Log>| {
        let rows = (0..10)
            .map(|i| {
                Element::stack(Axis::Vertical, vec![])
                    .height(50.0)
                    .on_pointer(cx, move |ev: &PointerEvent, log: &mut Log| {
                        log.0.push((i, ev.kind))
                    })
            })
            .collect();
        scroll(cx).children(rows)
    })
    .no_font()
    .logical_size(Size::new(200.0, 100.0));
    let _ = app.render_frame();
    app.pointer_event(moved(10.0, 20.0));
    assert!(app.pointer_event(Event::Scroll {
        delta: ScrollDelta::pixels(0.0, 50.0),
    }));
    let _ = app.render_frame();
    assert_eq!(
        app.state().0,
        [(0, Kind::Move), (0, Kind::Leave), (1, Kind::Move)]
    );
    // Nothing more while nothing moves.
    let _ = app.render_frame();
    assert_eq!(app.state().0.len(), 3);
}
