//! Scrolling as Android's accessibility framework reads and asks for it,
//! without JNI (tested on hosts): the directional scroll actions a
//! container offers and what each moves (as `ScrollView` and
//! `HorizontalScrollView` offer them), what a `TYPE_VIEW_SCROLLED` event
//! says of a container that scrolled, and the state description a scroll
//! bar's value reads as (as a `SeekBar`'s does).

use crate::platform::access::A11yScroll;

/// `android.R.id.accessibilityActionScrollUp` (API 23).
pub(crate) const ACTION_SCROLL_UP: i32 = 0x0102_0038;
/// `android.R.id.accessibilityActionScrollLeft` (API 23).
pub(crate) const ACTION_SCROLL_LEFT: i32 = 0x0102_0039;
/// `android.R.id.accessibilityActionScrollDown` (API 23).
pub(crate) const ACTION_SCROLL_DOWN: i32 = 0x0102_003a;
/// `android.R.id.accessibilityActionScrollRight` (API 23).
pub(crate) const ACTION_SCROLL_RIGHT: i32 = 0x0102_003b;

/// The ways a scroll container scrolls: up and down, sideways, or both.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Axes {
    pub(crate) vertical: Option<A11yScroll>,
    pub(crate) sideways: Option<A11yScroll>,
}

impl Axes {
    /// The axes of a container whose scrolling is `scroll`, and `scroll_x`
    /// sideways when it scrolls both ways.
    pub(crate) fn of(scroll: Option<A11yScroll>, scroll_x: Option<A11yScroll>) -> Self {
        let mut out = Axes::default();
        for s in [scroll, scroll_x].into_iter().flatten() {
            if s.horizontal {
                out.sideways.get_or_insert(s);
            } else {
                out.vertical.get_or_insert(s);
            }
        }
        out
    }

    /// Its scrolling sideways (`true`) or up and down.
    pub(crate) fn along(&self, sideways: bool) -> Option<A11yScroll> {
        if sideways {
            self.sideways
        } else {
            self.vertical
        }
    }

    /// What directional scroll action `action` moves: the axis (sideways or
    /// not) and whether towards its end. Up is towards the top (back), down
    /// towards the bottom; left is back, and right towards the end, except
    /// in a right-to-left strip, whose end is on the left. `None` when it
    /// isn't one of them, or the container can't go that way (it doesn't
    /// scroll on that axis, or is at that end).
    pub(crate) fn directional(&self, action: i32) -> Option<(bool, bool)> {
        let rtl = || self.sideways.is_some_and(|s| s.rtl);
        let (sideways, to_end) = match action {
            ACTION_SCROLL_UP => (false, false),
            ACTION_SCROLL_DOWN => (false, true),
            ACTION_SCROLL_LEFT => (true, rtl()),
            ACTION_SCROLL_RIGHT => (true, !rtl()),
            _ => return None,
        };
        let s = self.along(sideways).filter(A11yScroll::scrolls)?;
        let room = if to_end {
            s.offset < s.max - 0.5
        } else {
            s.offset > 0.5
        };
        room.then_some((sideways, to_end))
    }

    /// The directional scroll actions the container offers: each way it can
    /// go, as `ScrollView` (up, down) and `HorizontalScrollView` (left,
    /// right) offer them.
    pub(crate) fn directional_actions(&self) -> Vec<i32> {
        [
            ACTION_SCROLL_UP,
            ACTION_SCROLL_DOWN,
            ACTION_SCROLL_LEFT,
            ACTION_SCROLL_RIGHT,
        ]
        .into_iter()
        .filter(|&a| self.directional(a).is_some())
        .collect()
    }
}

/// What a `TYPE_VIEW_SCROLLED` event says of a container that scrolled, in
/// window pixels, as a `ScrollView`'s does: where it is scrolled sideways
/// and down, how far it goes each way (0 along an axis it doesn't scroll
/// on), and how far it moved since the tree before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Scrolled {
    /// The container's virtual view id.
    pub(crate) id: i32,
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) max_x: i32,
    pub(crate) max_y: i32,
    pub(crate) dx: i32,
    pub(crate) dy: i32,
}

impl Scrolled {
    /// The container of virtual view id `id` scrolled from `old` to `new`
    /// (logical pixels, at `scale`): its event, or `None` when it didn't
    /// move half a pixel either way.
    pub(crate) fn between(id: i32, old: Axes, new: Axes, scale: f64) -> Option<Self> {
        let offset = |a: &Axes, sideways| a.along(sideways).map_or(0.0, |s| s.offset);
        let (dx, dy) = (
            offset(&new, true) - offset(&old, true),
            offset(&new, false) - offset(&old, false),
        );
        if dx.abs() <= 0.5 && dy.abs() <= 0.5 {
            return None;
        }
        let px = |v: f64| (v * scale).round() as i32;
        let max = |sideways| new.along(sideways).map_or(0.0, |s| s.max.max(0.0));
        Some(Scrolled {
            id,
            x: px(offset(&new, true)),
            y: px(offset(&new, false)),
            max_x: px(max(true)),
            max_y: px(max(false)),
            dx: px(dx),
            dy: px(dy),
        })
    }
}

/// What a scroll bar's value reads as (its state description), as a
/// `SeekBar`'s does: how far along its range it is, in percent.
pub(crate) fn bar_state(bar: &A11yScroll) -> String {
    format!("{:.0}%", bar.fraction() * 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(offset: f64, max: f64, horizontal: bool, rtl: bool) -> A11yScroll {
        A11yScroll {
            offset,
            max,
            viewport: 100.0,
            horizontal,
            rtl,
        }
    }

    #[test]
    fn directional_actions_go_where_there_is_room() {
        // A table scrolling both ways: its rows at their top, its columns
        // halfway.
        let both = Axes::of(
            Some(at(0.0, 300.0, false, false)),
            Some(at(150.0, 300.0, true, false)),
        );
        assert_eq!(
            both.directional_actions(),
            [ACTION_SCROLL_DOWN, ACTION_SCROLL_LEFT, ACTION_SCROLL_RIGHT]
        );
        assert_eq!(both.directional(ACTION_SCROLL_DOWN), Some((false, true)));
        assert_eq!(both.directional(ACTION_SCROLL_LEFT), Some((true, false)));
        assert_eq!(both.directional(ACTION_SCROLL_RIGHT), Some((true, true)));
        assert_eq!(both.directional(ACTION_SCROLL_UP), None, "at its top");
        assert_eq!(both.directional(0x1000), None, "not a directional one");
        // A right-to-left strip at its start (the right): left goes on.
        let rtl = Axes::of(Some(at(0.0, 300.0, true, true)), None);
        assert_eq!(rtl.directional_actions(), [ACTION_SCROLL_LEFT]);
        assert_eq!(rtl.directional(ACTION_SCROLL_LEFT), Some((true, true)));
        // A list: up and down only; one whose content fits, none.
        let list = Axes::of(Some(at(300.0, 300.0, false, false)), None);
        assert_eq!(list.directional_actions(), [ACTION_SCROLL_UP]);
        let fits = Axes::of(Some(at(0.0, 0.0, false, false)), None);
        assert!(fits.directional_actions().is_empty());
        assert_eq!(Axes::of(None, None).directional(ACTION_SCROLL_DOWN), None);
    }

    #[test]
    fn a_scroll_event_says_where_and_how_far_in_pixels() {
        let was = Axes::of(
            Some(at(10.0, 300.0, false, false)),
            Some(at(0.0, 200.0, true, false)),
        );
        let now = Axes::of(
            Some(at(10.0, 300.0, false, false)),
            Some(at(50.0, 200.0, true, false)),
        );
        assert_eq!(
            Scrolled::between(7, was, now, 2.0),
            Some(Scrolled {
                id: 7,
                x: 100,
                y: 20,
                max_x: 400,
                max_y: 600,
                dx: 100,
                dy: 0,
            })
        );
        assert_eq!(Scrolled::between(7, was, was, 2.0), None);
        // A list scrolled back up: no sideways range.
        let list = |y| Axes::of(Some(at(y, 300.0, false, false)), None);
        let s = Scrolled::between(3, list(120.0), list(40.0), 1.5).unwrap();
        assert_eq!(
            (s.x, s.y, s.max_x, s.max_y, s.dx, s.dy),
            (0, 60, 0, 450, 0, -120)
        );
    }

    #[test]
    fn a_bar_reads_as_a_percentage() {
        assert_eq!(bar_state(&at(150.0, 300.0, false, false)), "50%");
        assert_eq!(bar_state(&at(300.0, 300.0, true, false)), "100%");
        assert_eq!(bar_state(&at(0.0, 0.0, false, false)), "0%");
    }
}
