//! The focus ring stays in sight (a follow-up to issue #123, which cut what
//! is drawn over an element by the clips around it): around an element
//! flush with a clipping parent (a scroll container's edge, a swipe row's
//! content) it is drawn inside the element's box, following its corners,
//! instead of being cut away; around a free-standing element it stands off
//! it as before. Rendered off-screen in software.

use crate::App;
use crate::core::{Align, Axis, Cx, Element};
use crate::geometry::{Insets, Rect, Size};
use crate::render::{Color, Pixmap};
use crate::style::Theme;
use crate::widgets::{SwipeAction, SwipeActions, SwipeState, column, scroll, swipe_row};

const RING: Color = Color::rgb(255, 0, 255);
const TILE: Color = Color::rgb(40, 90, 40);

/// What each test shows.
#[derive(Clone, Copy, Default, PartialEq)]
enum Case {
    /// A 200×100 scroll container at (40, 40) holding one tile 40 px tall,
    /// flush with its top, left and right edges.
    #[default]
    Scroll,
    /// The same, its tile filled with the ring's own color.
    ScrollRingFilled,
    /// Rows of swipe actions in a scroll container, each row's content a
    /// tile 50 px tall with its corners rounded by 8.
    Swipe,
    /// A 120×40 tile at (40, 40), clipped by nothing.
    Free,
}

#[derive(Default)]
struct S {
    case: Case,
    swipe: SwipeState,
    taps: u32,
}

fn tile(cx: &mut Cx<S>, fill: Color, height: f64) -> Element {
    Element::stack(Axis::Horizontal, Vec::new())
        .fill(fill)
        .height(height)
        .on_tap(cx, |s: &mut S| s.taps += 1)
}

fn view(s: &S, cx: &mut Cx<S>) -> Element {
    match s.case {
        Case::Scroll | Case::ScrollRingFilled => {
            let fill = if s.case == Case::Scroll { TILE } else { RING };
            let content = tile(cx, fill, 40.0);
            column(vec![
                scroll(cx)
                    .children(vec![content])
                    .align(Align::Start, Align::Stretch)
                    .width(200.0)
                    .height(100.0),
            ])
            .padding(Insets::uniform(40.0))
        }
        Case::Swipe => {
            let rows = (0..3u32)
                .map(|id| {
                    let actions = SwipeActions::new()
                        .trailing(SwipeAction::new("Archive", |_: &mut S| {}).destructive());
                    let content = tile(cx, TILE, 50.0).radius(8.0);
                    swipe_row(cx, &s.swipe, |s| &mut s.swipe, id, actions).child(content)
                })
                .collect();
            column(vec![
                scroll(cx)
                    .children(rows)
                    .align(Align::Start, Align::Stretch)
                    .width(240.0)
                    .height(200.0),
            ])
            .padding(Insets::uniform(30.0))
        }
        Case::Free => {
            column(vec![tile(cx, TILE, 40.0).width(120.0)]).padding(Insets::uniform(40.0))
        }
    }
}

fn app(case: Case) -> App<S> {
    crate::anim::set_reduced_motion(Some(true));
    let mut theme = Theme::light();
    theme.palette.focus_ring = RING;
    let mut app = App::new(
        S {
            case,
            ..S::default()
        },
        view,
    )
    .theme(theme)
    .no_font()
    .logical_size(Size::new(300.0, 300.0));
    app.render_once();
    app
}

/// Focus the first tile from the keyboard; the frame, and the tile's box.
fn focused_frame(app: &mut App<S>) -> (Pixmap, Rect) {
    assert!(app.focus_next(), "the tile takes focus");
    let frame = app.render_once();
    let tree = app.panes[0].tree.as_ref().unwrap();
    let node = crate::core::find_focus(tree, app.focused().expect("focused"))
        .expect("the focused tile is in the tree");
    (frame, node.bounds)
}

/// Whether pixel `(x, y)` of `frame` is near `color`.
fn is(frame: &Pixmap, (x, y): (f64, f64), color: Color) -> bool {
    frame.pixel(x as u32, y as u32).is_some_and(|p| {
        [color.r, color.g, color.b]
            .iter()
            .zip(p)
            .all(|(a, b)| a.abs_diff(b) < 40)
    })
}

#[test]
fn a_ring_flush_with_a_scroll_container_is_drawn_inside_the_element() {
    let mut app = app(Case::Scroll);
    let (frame, b) = focused_frame(&mut app);
    assert_eq!(
        b,
        Rect::from_xywh(40.0, 40.0, 200.0, 40.0),
        "laid out flush"
    );
    let mid = b.center();
    // Its 2 px ring is just inside its edges, on all four sides (the
    // bottom one too, which the container wouldn't cut: one ring).
    for at in [
        (b.min_x() + 1.0, mid.y),
        (b.max_x() - 1.0, mid.y),
        (mid.x, b.min_y() + 1.0),
        (mid.x, b.max_y() - 1.0),
    ] {
        assert!(is(&frame, at, RING), "the ring at {at:?}");
    }
    // Further in, the tile; and nothing outside it.
    assert!(is(&frame, (b.min_x() + 6.0, mid.y), TILE));
    for at in [
        (b.min_x() - 2.0, mid.y),
        (mid.x, b.min_y() - 2.0),
        (mid.x, b.max_y() + 2.0),
    ] {
        assert!(!is(&frame, at, RING), "no ring outside at {at:?}");
    }
    crate::anim::set_reduced_motion(None);
}

#[test]
fn a_ring_inside_an_element_of_its_own_color_has_a_line_that_shows() {
    let mut app = app(Case::ScrollRingFilled);
    let (frame, b) = focused_frame(&mut app);
    let mid = b.center();
    // The ring is lost on the fill; just inside it, a line in the color
    // that stands out on it (white on magenta).
    assert!(is(&frame, (b.min_x() + 3.0, mid.y), RING.on_color()));
    assert!(is(&frame, (mid.x, b.min_y() + 3.0), RING.on_color()));
    assert!(
        is(&frame, (b.min_x() + 8.0, mid.y), RING),
        "the fill further in"
    );
    crate::anim::set_reduced_motion(None);
}

#[test]
fn a_ring_in_a_swipe_row_shows_inside_its_content_following_its_corners() {
    let mut app = app(Case::Swipe);
    let (frame, b) = focused_frame(&mut app);
    assert_eq!((b.width(), b.height()), (240.0, 50.0), "the row's content");
    let mid = b.center();
    // The row clips its content on every side, so a ring standing off it
    // would be cut away entirely: it is inside instead.
    for at in [
        (b.min_x() + 1.0, mid.y),
        (b.max_x() - 1.0, mid.y),
        (mid.x, b.min_y() + 1.0),
        (mid.x, b.max_y() - 1.0),
    ] {
        assert!(is(&frame, at, RING), "the ring at {at:?}");
    }
    assert!(is(&frame, (mid.x, b.min_y() + 6.0), TILE));
    // Rounded as the tile is: not in the very corner.
    assert!(!is(&frame, (b.min_x(), b.min_y()), RING));
    assert!(!is(&frame, (b.max_x() - 1.0, b.max_y() - 1.0), RING));
    crate::anim::set_reduced_motion(None);
}

#[test]
fn a_free_standing_elements_ring_stands_off_it_as_before() {
    let mut app = app(Case::Free);
    let (frame, b) = focused_frame(&mut app);
    assert_eq!(b, Rect::from_xywh(40.0, 40.0, 120.0, 40.0));
    let mid = b.center();
    // 2 px wide, 2 px off its edges.
    for at in [
        (b.min_x() - 2.0, mid.y),
        (b.max_x() + 2.0, mid.y),
        (mid.x, b.min_y() - 2.0),
        (mid.x, b.max_y() + 2.0),
    ] {
        assert!(is(&frame, at, RING), "the ring at {at:?}");
    }
    // Inside, the tile untouched.
    for at in [
        (b.min_x() + 1.0, mid.y),
        (mid.x, b.min_y() + 1.0),
        (b.max_x() - 1.0, mid.y),
    ] {
        assert!(is(&frame, at, TILE), "the tile at {at:?}");
    }
    crate::anim::set_reduced_motion(None);
}
