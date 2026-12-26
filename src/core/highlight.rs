//! Hover and press highlights that fade in and out instead of switching.
//!
//! The app paints a translucent overlay on the hovered tappable element, and a
//! stronger one while it's pressed. [`Highlights`] eases each element's overlay
//! toward its target with a [`Tween`], keyed by [`ActionId`], and reports when
//! everything has settled so the app stops asking for frames. Under reduced
//! motion the highlights switch without fading.
//!
//! The highlight, like everything else the app draws over an element in a
//! pass of its own after the tree (the focus ring and caret, a drop target's
//! highlight, the composition underline), is drawn [`Drawn::over`] the
//! element: where and as the element itself is drawn, cut by the clips
//! around it.

use std::time::Duration;

use crate::anim::{Easing, Tween};
use crate::core::runtime::{ActionId, LayoutNode};
use crate::geometry::Affine;
use crate::render::Scene;

/// How long the hover highlight takes to fade in or out.
pub const HOVER_FADE: Duration = Duration::from_millis(120);
/// How long the press highlight takes to appear; it fades out over
/// [`HOVER_FADE`], so a quick tap still shows.
pub const PRESS_FADE: Duration = Duration::from_millis(60);

/// One highlight level, easing from `from` to `to` starting at `start`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Channel {
    from: f64,
    pub(crate) to: f64,
    start: Duration,
    length: Duration,
}

impl Channel {
    pub(crate) const OFF: Channel = Channel {
        from: 0.0,
        to: 0.0,
        start: Duration::ZERO,
        length: Duration::ZERO,
    };

    /// Time into the fade at `now`. It counts from one frame before the change,
    /// so the change already shows on the frame that starts it.
    fn progress(&self, now: Duration) -> Duration {
        now.saturating_sub(self.start)
            .saturating_add(crate::platform::frame::interval())
    }

    pub(crate) fn level(&self, now: Duration) -> f64 {
        let t = self.progress(now).as_secs_f64();
        Tween::new(
            self.from,
            self.to,
            self.length.as_secs_f64(),
            Easing::EaseOut,
        )
        .sample(t)
    }

    pub(crate) fn settled(&self, now: Duration) -> bool {
        self.length.is_zero() || self.progress(now) >= self.length
    }

    /// Head for `to` from wherever the level is now, over `length` scaled by
    /// the [reduced-motion setting](crate::anim::motion_duration). With no
    /// clock (`now` is `None`) or under reduced motion the change is immediate.
    pub(crate) fn retarget(&mut self, to: f64, length: Duration, now: Option<Duration>) {
        if self.to == to {
            return;
        }
        let length = crate::anim::motion_duration(length);
        let now = now.filter(|_| !length.is_zero());
        match now {
            Some(now) => {
                *self = Channel {
                    from: self.level(now),
                    to,
                    start: now,
                    length,
                };
            }
            None => {
                *self = Channel {
                    to,
                    from: to,
                    ..Channel::OFF
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Entry {
    id: ActionId,
    hover: Channel,
    press: Channel,
}

/// The fading hover and press highlights of one window.
#[derive(Clone, Debug, Default)]
pub(crate) struct Highlights {
    entries: Vec<Entry>,
}

impl Highlights {
    /// Point the highlights at the currently `hovered` and `pressed` elements,
    /// as of `now` on the animation timeline (`None`: no clock, so no fading).
    pub(crate) fn update(
        &mut self,
        hovered: Option<ActionId>,
        pressed: Option<ActionId>,
        now: Option<Duration>,
    ) {
        for id in [hovered, pressed].into_iter().flatten() {
            if !self.entries.iter().any(|e| e.id == id) {
                self.entries.push(Entry {
                    id,
                    hover: Channel::OFF,
                    press: Channel::OFF,
                });
            }
        }
        for e in &mut self.entries {
            let hover = if Some(e.id) == hovered { 1.0 } else { 0.0 };
            e.hover.retarget(hover, HOVER_FADE, now);
            let (press, length) = if Some(e.id) == pressed {
                (1.0, PRESS_FADE)
            } else {
                (0.0, HOVER_FADE)
            };
            e.press.retarget(press, length, now);
        }
        let t = now.unwrap_or_default();
        self.entries.retain(|e| {
            let off = e.hover.to == 0.0 && e.press.to == 0.0;
            !(off && e.hover.settled(t) && e.press.settled(t))
        });
    }

    /// Whether any highlight is still fading at `now`.
    pub(crate) fn animating(&self, now: Option<Duration>) -> bool {
        let Some(now) = now else {
            return false;
        };
        self.entries
            .iter()
            .any(|e| !e.hover.settled(now) || !e.press.settled(now))
    }

    /// Give each highlight to its element's tap handler in the frame just
    /// built (`to` maps one from the frame before, `None` for an element that
    /// went), so it goes on fading on that element wherever it moved; one
    /// whose element went is dropped.
    pub(crate) fn follow(&mut self, to: impl Fn(ActionId) -> Option<ActionId>) {
        self.entries.retain_mut(|e| match to(e.id) {
            Some(id) => {
                e.id = id;
                true
            }
            None => false,
        });
    }

    /// Each highlighted element with its overlay strength at `now`: 0 is none,
    /// 1 is the full hover highlight, 2 is hovered and pressed.
    pub(crate) fn levels(&self, now: Option<Duration>) -> Vec<(ActionId, f64)> {
        let now = now.unwrap_or(Duration::MAX);
        self.entries
            .iter()
            .map(|e| (e.id, e.hover.level(now) + e.press.level(now)))
            .filter(|(_, level)| *level > 0.0)
            .collect()
    }
}

/// Where an element is drawn: the nodes of a laid-out tree from its root
/// down to the element, whose layers it is painted in and whose clips cut it.
pub(crate) struct Drawn<'a> {
    path: Vec<&'a LayoutNode>,
}

impl<'a> Drawn<'a> {
    /// The first node of `tree` that `is` picks (depth first, as
    /// [`node_to_window`](crate::core::node_to_window) looks), if it is
    /// painted: not fully transparent, nor in a live OS control (which
    /// shows itself), and nothing around it either.
    pub(crate) fn find(tree: &'a LayoutNode, is: &dyn Fn(&LayoutNode) -> bool) -> Option<Self> {
        fn walk<'a>(
            node: &'a LayoutNode,
            is: &dyn Fn(&LayoutNode) -> bool,
            path: &mut Vec<&'a LayoutNode>,
        ) -> bool {
            path.push(node);
            if is(node) || node.children.iter().any(|c| walk(c, is, path)) {
                return true;
            }
            path.pop();
            false
        }
        let mut path = Vec::new();
        let painted = walk(tree, is, &mut path)
            && path
                .iter()
                .all(|n| n.opacity > 0.0 && n.native_live.is_none());
        painted.then_some(Self { path })
    }

    /// The element.
    pub(crate) fn node(&self) -> &'a LayoutNode {
        self.path[self.path.len() - 1]
    }

    /// Draw over the element with `draw`, in its layout coordinates, as
    /// [`paint`](crate::core::paint) draws the element itself: through the
    /// layers of the nodes around it and its own (their transforms and
    /// group opacity), and inside the clips of the nodes around it. So an
    /// element scrolled partly out of its list is lit only where it shows,
    /// and its highlight never covers the header above the list.
    pub(crate) fn over(&self, scene: &mut Scene, draw: impl FnOnce(&mut Scene)) {
        // What was opened, to close in turn: `true` for a layer.
        let mut opened = Vec::with_capacity(self.path.len());
        let (node, around) = self.path.split_last().expect("a path to the node");
        for n in around {
            opened.extend(layer(n, scene));
            // A clipping node cuts what is inside it, as it cuts its
            // children when the tree is painted (`render::paint_node`): to
            // its rounded box when it has a radius.
            if n.clip {
                scene.push_round_clip(n.bounds, n.decoration.radius);
                opened.push(false);
            }
        }
        opened.extend(layer(node, scene));
        draw(scene);
        for was_layer in opened.into_iter().rev() {
            if was_layer {
                scene.pop_layer();
            } else {
                scene.pop_clip();
            }
        }
    }
}

/// Open the layer `node` is painted in, if it has one (a transform, or a
/// group opacity below 1): `Some(true)` when it did.
fn layer(node: &LayoutNode, scene: &mut Scene) -> Option<bool> {
    let affine = node.affine();
    if affine.is_none() && node.opacity >= 1.0 {
        return None;
    }
    scene.push_layer(affine.unwrap_or(Affine::IDENTITY), node.opacity);
    Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    fn level(h: &Highlights, id: ActionId, now: Duration) -> f64 {
        h.levels(Some(now))
            .into_iter()
            .find(|(i, _)| *i == id)
            .map_or(0.0, |(_, l)| l)
    }

    #[test]
    fn hover_fades_in_then_settles() {
        let a = ActionId(0);
        let mut h = Highlights::default();
        let t0 = Duration::from_secs(1);
        h.update(Some(a), None, Some(t0));
        let first = level(&h, a, t0);
        assert!(first > 0.0 && first < 1.0, "starts partway: {first}");
        assert!(h.animating(Some(t0)));
        assert!(level(&h, a, t0 + 50 * MS) > first);
        let done = t0 + HOVER_FADE - crate::platform::frame::interval();
        assert!((level(&h, a, done) - 1.0).abs() < 1e-9);
        assert!(!h.animating(Some(done)), "settled: no more frames");
    }

    #[test]
    fn leaving_fades_out_and_forgets_the_element() {
        let (a, b) = (ActionId(0), ActionId(1));
        let mut h = Highlights::default();
        let t0 = Duration::from_secs(1);
        h.update(Some(a), None, Some(t0));
        let t1 = t0 + 200 * MS;
        h.update(Some(b), None, Some(t1));
        assert!(
            level(&h, a, t1) > 0.0 && level(&h, a, t1) < 1.0,
            "a fades out"
        );
        assert!(level(&h, b, t1) > 0.0, "b fades in");
        let t2 = t1 + HOVER_FADE;
        h.update(Some(b), None, Some(t2));
        assert_eq!(level(&h, a, t2), 0.0);
        assert_eq!(h.entries.len(), 1, "a is gone once faded");
    }

    #[test]
    fn press_adds_to_hover_and_interrupts_smoothly() {
        let a = ActionId(3);
        let mut h = Highlights::default();
        let t0 = Duration::from_secs(1);
        h.update(Some(a), None, Some(t0));
        let t1 = t0 + HOVER_FADE;
        h.update(Some(a), Some(a), Some(t1));
        let pressed = level(&h, a, t1 + PRESS_FADE);
        assert!((pressed - 2.0).abs() < 1e-9);
        // Released partway through the fade-out: it continues from there.
        let t2 = t1 + PRESS_FADE;
        h.update(Some(a), None, Some(t2));
        let after = level(&h, a, t2 + 10 * MS);
        assert!(after < 2.0 && after > 1.0, "{after}");
    }

    #[test]
    fn reduced_motion_switches_without_fading() {
        let a = ActionId(0);
        let mut h = Highlights::default();
        let t0 = Duration::from_secs(1);
        crate::anim::set_reduced_motion(Some(true));
        h.update(Some(a), Some(a), Some(t0));
        assert_eq!(level(&h, a, t0), 2.0, "at full strength at once");
        assert!(!h.animating(Some(t0)), "and no frames asked for");
        h.update(None, None, Some(t0 + MS));
        assert!(h.entries.is_empty(), "gone at once");
        crate::anim::set_reduced_motion(None);
    }

    #[test]
    fn without_a_clock_changes_are_immediate() {
        let a = ActionId(0);
        let mut h = Highlights::default();
        h.update(Some(a), None, None);
        assert_eq!(h.levels(None), vec![(a, 1.0)]);
        assert!(!h.animating(None));
        h.update(None, None, None);
        assert!(h.levels(None).is_empty());
    }

    #[test]
    fn drawn_over_an_element_is_cut_by_the_clips_around_it() {
        use crate::geometry::{Rect, ScaleFactor, Size};
        use crate::render::{Color, SoftwareRenderer};
        // A 100×50 viewport at y 50 (a list under a header), clipping a row
        // scrolled 25 px above its top.
        let mut row = LayoutNode::container(Rect::from_xywh(0.0, 25.0, 100.0, 50.0), vec![]);
        row.action = Some(ActionId(1));
        let mut list = LayoutNode::container(Rect::from_xywh(0.0, 50.0, 100.0, 50.0), vec![row]);
        list.clip = true;
        let tree = LayoutNode::container(Rect::from_xywh(0.0, 0.0, 100.0, 100.0), vec![list]);
        let at = Drawn::find(&tree, &|n| n.action == Some(ActionId(1))).expect("the row");
        assert_eq!(at.node().bounds.min_y(), 25.0);
        let mut scene = Scene::new(Size::new(100.0, 100.0));
        let bounds = at.node().bounds;
        at.over(&mut scene, |scene| scene.fill_rect(bounds, Color::WHITE));
        let out = SoftwareRenderer::new()
            .background(Color::BLACK)
            .render(scene, ScaleFactor::IDENTITY);
        assert_eq!(
            out.pixel(50, 40),
            Some([0, 0, 0, 255]),
            "not over the header"
        );
        assert_eq!(
            out.pixel(50, 60),
            Some([255, 255, 255, 255]),
            "where it shows"
        );
        assert_eq!(out.pixel(50, 90), Some([0, 0, 0, 255]), "nor below it");
        // Nothing for an element that isn't drawn.
        let mut hidden = tree.clone();
        hidden.children[0].opacity = 0.0;
        assert!(Drawn::find(&hidden, &|n| n.action == Some(ActionId(1))).is_none());
        assert!(Drawn::find(&tree, &|n| n.action == Some(ActionId(2))).is_none());
    }

    #[test]
    fn drawn_over_an_element_in_a_rounded_card_keeps_its_corners() {
        use crate::geometry::{Rect, ScaleFactor, Size};
        use crate::render::{Color, SoftwareRenderer};
        // A 100×100 card rounded by 20, clipping a row as big as itself.
        let mut row = LayoutNode::container(Rect::from_xywh(0.0, 0.0, 100.0, 100.0), vec![]);
        row.action = Some(ActionId(1));
        let mut card = LayoutNode::container(Rect::from_xywh(0.0, 0.0, 100.0, 100.0), vec![row]);
        card.clip = true;
        card.decoration.radius = 20.0;
        let tree = LayoutNode::container(Rect::from_xywh(0.0, 0.0, 100.0, 100.0), vec![card]);
        let at = Drawn::find(&tree, &|n| n.action == Some(ActionId(1))).expect("the row");
        let mut scene = Scene::new(Size::new(100.0, 100.0));
        let bounds = at.node().bounds;
        at.over(&mut scene, |scene| scene.fill_rect(bounds, Color::WHITE));
        let out = SoftwareRenderer::new()
            .background(Color::BLACK)
            .render(scene, ScaleFactor::IDENTITY);
        assert_eq!(out.pixel(1, 1), Some([0, 0, 0, 255]), "past the corner");
        assert_eq!(out.pixel(98, 98), Some([0, 0, 0, 255]), "past the corner");
        assert_eq!(out.pixel(50, 1), Some([255, 255, 255, 255]), "the top edge");
        assert_eq!(out.pixel(50, 50), Some([255, 255, 255, 255]));
    }
}
