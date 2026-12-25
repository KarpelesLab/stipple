//! Implicit transitions: an element's animatable properties ease (or spring)
//! to new values between builds instead of jumping.
//!
//! An element declares a [`Transition`] with
//! [`Element::transition`](crate::core::Element::transition). Each build, the
//! app reads the element's animatable properties ([`AnimProp`]) after its
//! per-state overrides have been applied; when one differs from the last
//! build's target, it heads there from wherever it is now, and the element is
//! drawn with the in-flight value. [`Transitions`] keeps an
//! [`Animated`] per property by element identity ([`ElementKey`]) and reports
//! whether anything still moves, so the app asks for frames only until
//! everything is at rest.
//!
//! The motion itself is [`crate::anim`]'s: a [`Transition`] wraps a
//! [`Motion`], each property is an [`Animatable`] value (colors blend in
//! premultiplied sRGB, a transform part by part like [`Transform::lerp`]), and
//! a change mid-flight keeps the current value and velocity. Adding a
//! property is adding an [`AnimProp`] variant and a `Tracks` field: how to
//! read it from an [`Element`], write it back, and what it fades from and to
//! when absent.

use std::collections::HashMap;
use std::time::Duration;

use crate::anim::{Animatable, Animated, Easing, Motion, SpringParams};
use crate::core::element::{Element, ElementKind};
use crate::core::interact::ElementKey;
use crate::core::runtime::{LayoutNode, NodeContent};
use crate::geometry::{Insets, Transform};
use crate::render::Color;

/// How an element's properties move to new values: a [`Motion`] (a tween with
/// an easing curve, a spring, or a jump).
///
/// ```
/// use stipple::prelude::*;
/// let theme = Theme::light();
/// let cx = &Cx::<()>::new(&theme);
/// let card = label(cx, "Hover me")
///     .fill(theme.palette.surface)
///     .hovered(|e| e.fill(theme.palette.primary))
///     .transition(Transition::ease(Duration::from_millis(150)));
/// # let _ = card;
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transition(pub Motion);

impl Transition {
    /// Move to a new value over `duration`, along `easing`. A change mid-way
    /// starts from the current value, carrying its velocity in.
    pub const fn tween(duration: Duration, easing: Easing) -> Self {
        Self(Motion::Tween {
            duration: duration.as_secs_f64(),
            easing,
        })
    }

    /// [`tween`](Self::tween) with [`Easing::EaseOut`], the usual choice for
    /// state changes.
    pub const fn ease(duration: Duration) -> Self {
        Self::tween(duration, Easing::EaseOut)
    }

    /// Move on a spring ([`SpringParams::SNAPPY`], [`SpringParams::BOUNCY`],
    /// `SpringParams::new(stiffness, damping)`…). A change mid-flight keeps
    /// the current value and velocity.
    pub const fn spring(params: SpringParams) -> Self {
        Self(Motion::Spring(params))
    }

    /// Change at once: no transition (to switch one property off when the
    /// rest animate, with [`Element::transition_for`](crate::core::Element::transition_for)).
    pub const fn instant() -> Self {
        Self(Motion::Instant)
    }
}

impl Default for Transition {
    /// A 150 ms ease-out.
    fn default() -> Self {
        Self::ease(Duration::from_millis(150))
    }
}

impl From<Motion> for Transition {
    fn from(motion: Motion) -> Self {
        Self(motion)
    }
}

impl From<SpringParams> for Transition {
    fn from(params: SpringParams) -> Self {
        Self::spring(params)
    }
}

/// An animatable property of an element: what
/// [`Element::transition_for`](crate::core::Element::transition_for) names.
/// [`Element::transition`](crate::core::Element::transition) animates them all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AnimProp {
    /// The background fill. Appearing or going away, it fades from or to
    /// transparent.
    Fill,
    /// The border's color and width. Appearing or going away, it grows from
    /// or shrinks to nothing.
    Border,
    /// The corner radius.
    Radius,
    /// The padding (which moves the content and, for an element sized by its
    /// content, its size).
    Padding,
    /// A fixed [`width`](crate::core::Element::width). Animates only between
    /// two fixed widths; to or from "sized by content" it switches.
    Width,
    /// A fixed [`height`](crate::core::Element::height), as for
    /// [`Width`](Self::Width).
    Height,
    /// A text element's color.
    TextColor,
    /// The group [`opacity`](crate::core::Element::opacity) of the element
    /// and its subtree.
    Opacity,
    /// The element's [`transform`](crate::core::Element::transform), part by
    /// part (as [`Transform::lerp`]); no transform is the identity.
    Transform,
}

impl AnimProp {
    /// Every property.
    pub const ALL: [AnimProp; 9] = [
        AnimProp::Fill,
        AnimProp::Border,
        AnimProp::Radius,
        AnimProp::Padding,
        AnimProp::Width,
        AnimProp::Height,
        AnimProp::TextColor,
        AnimProp::Opacity,
        AnimProp::Transform,
    ];
}

/// One property in motion: `None` while the element doesn't have it (and
/// nothing is fading out).
type Track<T> = Option<Animated<T>>;

/// Head `track` for `target` (`None`: the element doesn't have the property;
/// it fades to `absent` if there is one, else switches) with `motion`, the
/// change counting from `head`. Returns the value to draw at `now`.
fn drive<T: Animatable>(
    track: &mut Option<Track<T>>,
    target: Option<T>,
    absent: Option<T>,
    motion: Motion,
    now: Option<Duration>,
    head: Duration,
) -> Option<T> {
    let (Some(now), Some(slot)) = (now, track.as_mut()) else {
        // First sight, or no clock: as it is.
        *track = Some(target.map(Animated::new));
        return target;
    };
    match (target, slot.as_mut()) {
        (Some(v), Some(anim)) => {
            anim.animate_to(v, motion, head);
            Some(anim.value(now))
        }
        (Some(v), None) => {
            // Appearing: from its faded-out look, or at once.
            let mut anim = Animated::new(absent.unwrap_or(v));
            anim.animate_to(v, motion, head);
            let value = anim.value(now);
            *slot = Some(anim);
            Some(value)
        }
        (None, Some(anim)) => match absent {
            Some(a) => {
                anim.animate_to(a, motion, head);
                if anim.is_animating(now) {
                    Some(anim.value(now))
                } else {
                    *slot = None;
                    None
                }
            }
            None => {
                *slot = None;
                None
            }
        },
        (None, None) => None,
    }
}

fn moving<T: Animatable>(track: &Option<Track<T>>, now: Duration) -> bool {
    matches!(track, Some(Some(a)) if a.is_animating(now))
}

/// Whether [`drive`] would change `track` for `target` with `motion`
/// (`None`: not animated) at `now`: what a build that may be built again
/// keeps the element's tracks from before for (see
/// [`Transitions::rollback`]).
fn changes<T: Animatable>(
    track: &Option<Track<T>>,
    target: Option<T>,
    absent: Option<T>,
    motion: Option<Motion>,
    now: Option<Duration>,
) -> bool {
    let (Some(_), Some(now), Some(slot)) = (motion, now, track.as_ref()) else {
        // Dropped, or set to the target at first sight.
        return motion.is_some() || track.is_some();
    };
    let heads = |anim: &Animated<T>, to: T| anim.is_dragging() || anim.target() != to;
    match (target, slot) {
        (Some(v), Some(anim)) => heads(anim, v),
        (Some(_), None) => true,
        (None, Some(anim)) => match absent {
            Some(a) => heads(anim, a) || !anim.is_animating(now),
            None => true,
        },
        (None, None) => false,
    }
}

/// The tracks of one element, by property (`None`: not animated).
#[derive(Clone, Debug, Default)]
struct Tracks {
    fill: Option<Track<Color>>,
    border: Option<Track<(Color, f64)>>,
    radius: Option<Track<f64>>,
    padding: Option<Track<Insets>>,
    width: Option<Track<f64>>,
    height: Option<Track<f64>>,
    text_color: Option<Track<Color>>,
    opacity: Option<Track<f64>>,
    transform: Option<Track<Transform>>,
    /// The frame time of the last build that animated the element.
    last: Option<Duration>,
    /// `last` before this frame's build.
    before: Option<Duration>,
    /// Built this frame (entries that weren't are dropped).
    seen: bool,
    /// Its tracks as they were before this frame's build changed them are
    /// kept (see [`Transitions::rollback`]).
    kept: bool,
}

impl Tracks {
    /// Animate `el`'s properties with the motion `motion_of` gives each
    /// (`None`: not animated), from `head`, as of `now`. With `keep`, the
    /// tracks as they were go there before the first one changes.
    fn animate(
        &mut self,
        el: &mut Element,
        motion_of: impl Fn(AnimProp) -> Option<Motion>,
        now: Option<Duration>,
        head: Duration,
        mut keep: Option<&mut Option<Tracks>>,
    ) {
        // Drive one track: the value to draw, or `None` (and the track
        // dropped) when the property has no motion.
        macro_rules! go {
            ($prop:expr, $field:ident, $target:expr, $absent:expr) => {{
                if keep.is_some() && changes(&self.$field, $target, $absent, motion_of($prop), now)
                {
                    if let Some(kept) = keep.take() {
                        *kept = Some(self.clone());
                    }
                }
                match motion_of($prop) {
                    Some(m) => Some(drive(&mut self.$field, $target, $absent, m, now, head)),
                    None => {
                        self.$field = None;
                        None
                    }
                }
            }};
        }
        let fill = el.decoration.fill;
        if let Some(v) = go!(AnimProp::Fill, fill, fill, Some(Color::TRANSPARENT)) {
            el.decoration.fill = v;
        }
        let border = el.decoration.border;
        let gone = Some((Color::TRANSPARENT, 0.0));
        if let Some(v) = go!(AnimProp::Border, border, border, gone) {
            el.decoration.border = v.map(|(c, w)| (c, w.max(0.0)));
        }
        let radius = Some(el.decoration.radius);
        if let Some(Some(v)) = go!(AnimProp::Radius, radius, radius, None) {
            el.decoration.radius = v.max(0.0);
        }
        let padding = Some(el.layout.padding);
        if let Some(Some(v)) = go!(AnimProp::Padding, padding, padding, None) {
            el.layout.padding = v;
        }
        let width = el.layout.size.width;
        if let Some(v) = go!(AnimProp::Width, width, width, None) {
            el.layout.size.width = v.map(|w| w.max(0.0));
        }
        let height = el.layout.size.height;
        if let Some(v) = go!(AnimProp::Height, height, height, None) {
            el.layout.size.height = v.map(|h| h.max(0.0));
        }
        let text = match &el.kind {
            ElementKind::Text { color, .. } => Some(*color),
            _ => None,
        };
        if let (Some(Some(v)), ElementKind::Text { color, .. }) = (
            go!(AnimProp::TextColor, text_color, text, None),
            &mut el.kind,
        ) {
            *color = v;
        }
        let opacity = Some(el.opacity as f64);
        if let Some(Some(v)) = go!(AnimProp::Opacity, opacity, opacity, None) {
            el.opacity = v.clamp(0.0, 1.0) as f32;
        }
        let transform = Some(el.transform.unwrap_or(Transform::IDENTITY));
        if let Some(Some(t)) = go!(AnimProp::Transform, transform, transform, None) {
            el.transform = (!t.is_identity()).then_some(t);
        }
    }

    fn moving(&self, now: Duration) -> bool {
        moving(&self.fill, now)
            || moving(&self.border, now)
            || moving(&self.radius, now)
            || moving(&self.padding, now)
            || moving(&self.width, now)
            || moving(&self.height, now)
            || moving(&self.text_color, now)
            || moving(&self.opacity, now)
            || moving(&self.transform, now)
    }
}

/// The in-flight property values of one window's transitioning elements, by
/// element identity.
#[derive(Clone, Debug, Default)]
pub(crate) struct Transitions {
    entries: HashMap<ElementKey, Tracks>,
    /// The frame time of the build (`None`: no clock).
    now: Option<Duration>,
    /// What the build since [`begin`](Self::begin) changed, each element as
    /// it was before (`None`: it was new), for
    /// [`rollback`](Self::rollback).
    undo: Vec<(ElementKey, Option<Tracks>)>,
}

impl Transitions {
    /// Start a build at `now`: elements not animated before
    /// [`end`](Self::end) are forgotten.
    pub(crate) fn begin(&mut self, now: Option<Duration>) {
        self.now = now;
        self.undo.clear();
        for e in self.entries.values_mut() {
            e.seen = false;
            e.kept = false;
        }
    }

    /// Finish a build, forgetting the elements it didn't have.
    pub(crate) fn end(&mut self) {
        self.entries.retain(|_, e| e.seen);
        self.undo.clear();
    }

    /// Undo the build since [`begin`](Self::begin), before [`end`](Self::end):
    /// the frame is built again (its view read what the frame before
    /// numbered another way), so what this build changed is put back, and
    /// the next build in the same frame heads from where the frame before
    /// left everything, as if this one hadn't been.
    pub(crate) fn rollback(&mut self) {
        while let Some((id, was)) = self.undo.pop() {
            match was {
                Some(tracks) => self.entries.insert(id, tracks),
                None => self.entries.remove(&id),
            };
        }
        for e in self.entries.values_mut() {
            if std::mem::take(&mut e.seen) {
                e.last = e.before;
            }
        }
    }

    /// Animate element `id`'s properties as `specs` say (a transition for
    /// every property, `None`, or for one; later ones win). `el` holds the
    /// targets on entry and the values to draw on return. An element seen
    /// for the first time starts at its targets.
    pub(crate) fn animate(
        &mut self,
        id: ElementKey,
        el: &mut Element,
        specs: &[(Option<AnimProp>, Transition)],
    ) {
        let now = self.now;
        let entry = match self.entries.entry(id) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                // New: a rollback forgets it.
                self.undo.push((id, None));
                e.insert(Tracks {
                    kept: true,
                    ..Tracks::default()
                })
            }
        };
        if !entry.seen {
            entry.before = entry.last;
        }
        entry.seen = true;
        // A change counts from one frame before this one (but not before the
        // last build), so it already shows on the frame that sees it.
        let head = now.map_or(Duration::ZERO, |now| {
            let frame = now.saturating_sub(crate::platform::frame::interval());
            entry.last.map_or(frame, |last| frame.max(last.min(now)))
        });
        let motion_of = |prop: AnimProp| {
            specs
                .iter()
                .rev()
                .find(|(p, _)| p.is_none_or(|p| p == prop))
                .map(|(_, t)| t.0)
        };
        // Kept as it was before its first change in this build (with no
        // clock, nothing is in motion to keep).
        let mut was = None;
        let keep = (!entry.kept && now.is_some()).then_some(&mut was);
        entry.animate(el, motion_of, now, head, keep);
        entry.last = now;
        if let Some(was) = was {
            entry.kept = true;
            self.undo.push((id, Some(was)));
        }
    }

    /// Whether anything is still moving (as of the last build).
    pub(crate) fn animating(&self) -> bool {
        self.now
            .is_some_and(|now| self.entries.values().any(|e| e.moving(now)))
    }

    /// Whether a property that moves things in the layout (padding, a fixed
    /// size) was still moving at the last frame: then a frame has to be laid
    /// out again, not just painted.
    pub(crate) fn layout_moving(&self) -> bool {
        self.now.is_some_and(|now| {
            self.entries
                .values()
                .any(|e| moving(&e.padding, now) || moving(&e.width, now) || moving(&e.height, now))
        })
    }

    /// Move to `now` without a build: the painted values, at `now`, of the
    /// elements that were still moving at the last frame (the ones whose look
    /// changed since). Only for frames where nothing else changed and no
    /// [`layout_moving`](Self::layout_moving).
    pub(crate) fn advance(&mut self, now: Duration) -> HashMap<ElementKey, Painted> {
        let Some(before) = self.now.replace(now) else {
            return HashMap::new();
        };
        let value = |track: &Option<Track<Color>>| match track {
            Some(Some(anim)) => Some(anim.value(now)),
            _ => None,
        };
        self.entries
            .iter()
            .filter(|(_, e)| e.moving(before))
            .map(|(&id, e)| {
                let painted = Painted {
                    fill: value(&e.fill),
                    border: match &e.border {
                        Some(Some(anim)) => {
                            let (c, w): (Color, f64) = anim.value(now);
                            Some((c, w.max(0.0)))
                        }
                        _ => None,
                    },
                    radius: match &e.radius {
                        Some(Some(anim)) => Some(anim.value(now).max(0.0)),
                        _ => None,
                    },
                    text_color: value(&e.text_color),
                    opacity: match &e.opacity {
                        Some(Some(anim)) => Some(anim.value(now).clamp(0.0, 1.0) as f32),
                        _ => None,
                    },
                    transform: match &e.transform {
                        Some(Some(anim)) => Some(anim.value(now)),
                        _ => None,
                    },
                };
                (id, painted)
            })
            .collect()
    }
}

/// An element's animated looks at one frame (`None`: not animating that):
/// what a frame that is only painted, not built, writes on its laid-out node.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Painted {
    fill: Option<Color>,
    border: Option<(Color, f64)>,
    radius: Option<f64>,
    text_color: Option<Color>,
    opacity: Option<f32>,
    transform: Option<Transform>,
}

impl Painted {
    /// Whether writing these on `node` moves or fades it (with everything
    /// inside it), rather than only recoloring it.
    pub(crate) fn moves(&self, node: &LayoutNode) -> bool {
        self.opacity.is_some_and(|o| o != node.opacity)
            || self
                .transform
                .is_some_and(|t| node.transform.unwrap_or(Transform::IDENTITY) != t)
    }

    /// Write these looks on `node`, as building would have.
    pub(crate) fn apply(&self, node: &mut LayoutNode) {
        if let Some(fill) = self.fill {
            node.decoration.fill = Some(fill);
        }
        if let Some(border) = self.border {
            node.decoration.border = Some(border);
        }
        if let Some(radius) = self.radius {
            node.decoration.radius = radius;
        }
        if let (Some(c), NodeContent::Text { color, .. }) = (self.text_color, &mut node.content) {
            *color = c;
        }
        if let Some(opacity) = self.opacity {
            node.opacity = opacity;
        }
        if let Some(t) = self.transform {
            node.transform = (!t.is_identity()).then_some(t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Axis;

    const MS: Duration = Duration::from_millis(1);

    fn frame() -> Duration {
        crate::platform::frame::interval()
    }

    fn boxed(fill: Color, pad: f64) -> Element {
        Element::stack(Axis::Vertical, vec![])
            .fill(fill)
            .padding(Insets::uniform(pad))
    }

    const LINEAR: [(Option<AnimProp>, Transition); 1] = [(
        None,
        Transition::tween(Duration::from_millis(100), Easing::Linear),
    )];

    /// Animate `el` as element 1 at `now` with `specs`, returning what to draw.
    fn run(
        tr: &mut Transitions,
        specs: &[(Option<AnimProp>, Transition)],
        mut el: Element,
        now: Duration,
    ) -> Element {
        tr.begin(Some(now));
        tr.animate(ElementKey::new(1), &mut el, specs);
        tr.end();
        el
    }

    fn step(tr: &mut Transitions, el: Element, now: Duration) -> Element {
        run(tr, &LINEAR, el, now)
    }

    #[test]
    fn a_build_rolled_back_leaves_the_transitions_as_the_frame_before_left_them() {
        let (black, white) = (Color::rgb(0, 0, 0), Color::rgb(255, 255, 255));
        let mut tr = Transitions::default();
        let t0 = Duration::from_secs(1);
        tr.begin(Some(t0));
        for (id, pad) in [(1, 10.0), (3, 4.0)] {
            tr.animate(ElementKey::new(id), &mut boxed(black, pad), &LINEAR);
        }
        tr.end();
        // Element 3 is on its way from 4 to 8 when the frame comes.
        let t1 = t0 + 500 * MS;
        tr.begin(Some(t1 - 40 * MS));
        tr.animate(ElementKey::new(1), &mut boxed(black, 10.0), &LINEAR);
        tr.animate(ElementKey::new(3), &mut boxed(black, 8.0), &LINEAR);
        tr.end();
        // The frame as one build would make it: element 1 grows, element 3
        // goes on.
        let mut alone = tr.clone();
        let build = |tr: &mut Transitions, now| {
            tr.begin(Some(now));
            let mut one = boxed(black, 20.0);
            tr.animate(ElementKey::new(1), &mut one, &LINEAR);
            let mut three = boxed(black, 8.0);
            tr.animate(ElementKey::new(3), &mut three, &LINEAR);
            tr.end();
            (one, three)
        };
        let want = build(&mut alone, t1);
        // A first build that read by the wrong numbers: element 1 white,
        // element 2 new, element 3 missing. Rolled back, the build after it
        // makes the frame one build would have.
        tr.begin(Some(t1));
        tr.animate(ElementKey::new(1), &mut boxed(white, 20.0), &LINEAR);
        tr.animate(ElementKey::new(2), &mut boxed(white, 1.0), &LINEAR);
        tr.rollback();
        let got = build(&mut tr, t1);
        assert_eq!(got.0.decoration.fill, want.0.decoration.fill, "not white");
        assert_eq!(got.0.layout.padding, want.0.layout.padding);
        assert_eq!(got.1.layout.padding, want.1.layout.padding, "3 goes on");
        assert!(got.1.layout.padding.top < 8.0, "3 still moving");
        assert!(!tr.entries.contains_key(&ElementKey::new(2)));
        // And the frames after go on alike.
        let t2 = t1 + 30 * MS;
        let (a, b) = (build(&mut tr, t2), build(&mut alone, t2));
        assert_eq!(a.0.decoration.fill, b.0.decoration.fill);
        assert_eq!(a.0.layout.padding, b.0.layout.padding);
        assert_eq!(a.1.layout.padding, b.1.layout.padding);
    }

    #[test]
    fn a_change_tweens_and_settles() {
        let mut tr = Transitions::default();
        let t0 = Duration::from_secs(1);
        let first = step(&mut tr, boxed(Color::rgb(0, 0, 0), 10.0), t0);
        assert_eq!(first.layout.padding.top, 10.0, "first sight: no motion");
        assert!(!tr.animating(), "at rest: no frames");

        // The padding goes to 20: on the change's own frame it is one frame
        // in, then halfway at 50 ms (linear), then there.
        let t1 = t0 + 500 * MS;
        let a = step(&mut tr, boxed(Color::rgb(0, 0, 0), 20.0), t1);
        let one = frame().as_secs_f64() / 0.1;
        assert!((a.layout.padding.top - (10.0 + 10.0 * one)).abs() < 1e-9);
        assert!(tr.animating());
        let mid_t = t1 + 50 * MS - frame();
        let mid = step(&mut tr, boxed(Color::rgb(0, 0, 0), 20.0), mid_t);
        assert!((mid.layout.padding.top - 15.0).abs() < 1e-9, "{mid:?}");
        let end_t = t1 + 100 * MS - frame();
        let end = step(&mut tr, boxed(Color::rgb(0, 0, 0), 20.0), end_t);
        assert_eq!(end.layout.padding.top, 20.0);
        assert!(!tr.animating(), "settled: no more frames");
    }

    #[test]
    fn colors_interpolate() {
        let mut tr = Transitions::default();
        let t0 = Duration::from_secs(1);
        step(&mut tr, boxed(Color::rgb(0, 0, 0), 0.0), t0);
        let t1 = t0 + frame();
        step(&mut tr, boxed(Color::rgb(200, 100, 0), 0.0), t1);
        let mid = step(
            &mut tr,
            boxed(Color::rgb(200, 100, 0), 0.0),
            t1 + 50 * MS - frame(),
        );
        assert_eq!(mid.decoration.fill, Some(Color::rgb(100, 50, 0)));
    }

    #[test]
    fn retargeting_mid_flight_continues_from_the_current_value() {
        let mut tr = Transitions::default();
        let t0 = Duration::from_secs(1);
        step(&mut tr, boxed(Color::rgb(0, 0, 0), 0.0), t0);
        let t1 = t0 + frame();
        step(&mut tr, boxed(Color::rgb(0, 0, 0), 100.0), t1);
        let t2 = t1 + 50 * MS - frame();
        let mid = step(&mut tr, boxed(Color::rgb(0, 0, 0), 100.0), t2);
        assert!((mid.layout.padding.top - 50.0).abs() < 1e-9);
        // Back to 0 from 50, a frame later: it is still near 50 (no jump back
        // to 100 or to 0), and it turns round smoothly.
        let t3 = t2 + frame();
        let back = step(&mut tr, boxed(Color::rgb(0, 0, 0), 0.0), t3);
        let p = back.layout.padding.top;
        assert!((p - 50.0).abs() < 20.0, "{p}");
        assert!(tr.animating());
        let done = step(&mut tr, boxed(Color::rgb(0, 0, 0), 0.0), t3 + 100 * MS);
        assert_eq!(done.layout.padding.top, 0.0);
        assert!(!tr.animating());
    }

    #[test]
    fn a_spring_keeps_its_velocity_when_retargeted() {
        let spring = [(None, Transition::spring(SpringParams::new(200.0, 0.5)))];
        let mut tr = Transitions::default();
        let pad = |tr: &mut Transitions, p: f64, now: Duration| {
            run(tr, &spring, boxed(Color::rgb(0, 0, 0), p), now)
                .layout
                .padding
                .top
        };
        let t0 = Duration::from_secs(1);
        pad(&mut tr, 0.0, t0);
        let mut t = t0 + frame();
        let mut last = pad(&mut tr, 10.0, t);
        assert!(last > 0.0 && last < 10.0);
        // Underdamped: it overshoots 10.
        let mut peak = last;
        for _ in 0..30 {
            t += frame();
            last = pad(&mut tr, 10.0, t);
            peak = peak.max(last);
        }
        assert!(peak > 10.0, "overshoots: {peak}");
        // Retarget while moving: the next value is close to the last one (no
        // jump), and it settles at the new target.
        let before = last;
        t += frame();
        let after = pad(&mut tr, 0.0, t);
        assert!((after - before).abs() < 2.0, "{before} -> {after}");
        for _ in 0..600 {
            t += frame();
            last = pad(&mut tr, 0.0, t);
            if !tr.animating() {
                break;
            }
        }
        assert!(!tr.animating(), "the spring comes to rest");
        assert!(last.abs() < 0.01, "{last}");
    }

    #[test]
    fn a_fill_fades_in_and_out() {
        let mut tr = Transitions::default();
        let t0 = Duration::from_secs(1);
        let bare = Element::stack(Axis::Vertical, vec![]);
        step(&mut tr, bare.clone(), t0);
        let t1 = t0 + frame();
        let red = bare.clone().fill(Color::rgb(255, 0, 0));
        let a = step(&mut tr, red.clone(), t1);
        let fill = a.decoration.fill.expect("fading in");
        assert_eq!((fill.r, fill.g, fill.b), (255, 0, 0), "keeps its hue");
        assert!(fill.a > 0 && fill.a < 255, "{fill:?}");
        step(&mut tr, red, t1 + 200 * MS);
        let t2 = t1 + 300 * MS;
        let out = step(&mut tr, bare.clone(), t2).decoration.fill;
        assert!(out.is_some_and(|c| c.r == 255 && c.a < 255), "{out:?}");
        let gone = step(&mut tr, bare, t2 + 200 * MS);
        assert_eq!(gone.decoration.fill, None, "faded out, then gone");
        assert!(!tr.animating());
    }

    #[test]
    fn opacity_and_transforms_animate() {
        let mut tr = Transitions::default();
        let t0 = Duration::from_secs(1);
        let plain = Element::stack(Axis::Vertical, vec![]);
        step(&mut tr, plain.clone(), t0);
        let t1 = t0 + frame();
        let to = Transform::IDENTITY.scale(2.0).rotate(1.0);
        let moved = plain.clone().opacity(0.0).transform(to);
        step(&mut tr, moved.clone(), t1);
        let mid = step(&mut tr, moved.clone(), t1 + 50 * MS - frame());
        assert!((mid.opacity - 0.5).abs() < 1e-6, "{}", mid.opacity);
        let want = Transform::lerp(Transform::IDENTITY, to, 0.5);
        let got = mid.transform.expect("mid-way");
        assert!((got.scale.dx - want.scale.dx).abs() < 1e-9);
        assert!((got.rotate - want.rotate).abs() < 1e-9);
        // Back to none: it ends at the identity, drawn as no transform.
        step(&mut tr, moved, t1 + 200 * MS);
        let t2 = t1 + 300 * MS;
        step(&mut tr, plain.clone(), t2);
        let back = step(&mut tr, plain, t2 + 200 * MS);
        assert_eq!(back.transform, None);
        assert_eq!(back.opacity, 1.0);
        assert!(!tr.animating());
    }

    #[test]
    fn one_property_can_switch_while_the_rest_animate() {
        let specs = [
            (None, LINEAR[0].1),
            (Some(AnimProp::Fill), Transition::instant()),
        ];
        let mut tr = Transitions::default();
        let t0 = Duration::from_secs(1);
        run(&mut tr, &specs, boxed(Color::rgb(0, 0, 0), 0.0), t0);
        let t1 = t0 + 50 * MS;
        let el = run(&mut tr, &specs, boxed(Color::rgb(9, 9, 9), 10.0), t1);
        assert_eq!(el.decoration.fill, Some(Color::rgb(9, 9, 9)));
        assert!(el.layout.padding.top < 10.0);
    }

    #[test]
    fn without_a_clock_changes_switch() {
        let mut tr = Transitions::default();
        let mut el = boxed(Color::rgb(0, 0, 0), 0.0);
        tr.begin(None);
        tr.animate(ElementKey::new(1), &mut el, &LINEAR);
        let mut el = boxed(Color::rgb(0, 0, 0), 30.0);
        tr.animate(ElementKey::new(1), &mut el, &LINEAR);
        assert_eq!(el.layout.padding.top, 30.0);
        assert!(!tr.animating());
    }

    #[test]
    fn elements_that_go_away_are_forgotten() {
        let mut tr = Transitions::default();
        step(
            &mut tr,
            boxed(Color::rgb(0, 0, 0), 0.0),
            Duration::from_secs(1),
        );
        tr.begin(None);
        tr.end();
        assert!(tr.entries.is_empty());
    }
}
