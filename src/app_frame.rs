//! Animation frames that skip the view: when the only thing that changed
//! since the frame on screen is the passing of time, and what moves are
//! implicit [transitions](crate::core::Transition) of looks that don't
//! affect layout (colors, borders, corner radius, opacity, transforms) and
//! hover or press highlights fading, the next frame is the laid-out tree on
//! screen with those looks written on it. The view isn't built, nothing is
//! laid out, and the damage is the moved elements' old and new extents.
//!
//! Anything else falls back to a full build: a view that asked for the frame
//! itself ([`Cx::request_frame`](crate::core::Cx::request_frame)), padding or
//! sizes in motion, enter/exit/layout animations, OS-drawn controls
//! cross-fading, a fling, a drag's drop-target fade, or an element moving into or out of the pointer's way
//! when its look, the view or the theme's hover highlight depends on that.

use crate::core::ActionId;
use crate::core::{Damage, ElementKey, LayoutNode, transition::Painted};
use crate::geometry::{Affine, Rect};
use crate::platform::time::Instant;
use crate::render::{Font, Scene};
use crate::style::Theme;
use crate::{App, Pane};
use std::collections::HashMap;

impl<S: 'static> App<S> {
    /// A wake reaches the windows one by one. Mark every due view at
    /// once, without invalidating windows that did not request a frame.
    pub(crate) fn wake_views(&mut self, now: Instant) -> Option<Instant> {
        self.panes.iter_mut().filter_map(|p| p.wake_view(now)).min()
    }
}

impl<S: 'static> Pane<S> {
    pub(crate) fn wake_view(&mut self, now: Instant) -> Option<Instant> {
        if self.redraw_at.is_some_and(|at| at <= now) {
            self.redraw_at = None;
            self.dirty = true;
        }
        self.redraw_at
    }

    /// The next animation frame drawn from the tree on screen, and its damage,
    /// or `None` when it has to be built.
    pub(crate) fn animation_frame(
        &mut self,
        theme: &Theme,
        font: Option<&Font>,
    ) -> Option<(Scene, Damage)> {
        crate::platform::frame::now()?;
        let now = crate::platform::frame::elapsed().unwrap_or_default();
        if self.dirty
            || self.view_animating
            || self.tree.is_none()
            || self.presented.is_none()
            || self.built_theme != Some(*theme)
            || self.presence.animating()
            || self.native_fades.animating()
            || self.touch.flinging()
            || self.dnd.fades.animating(Some(now))
            || self.transitions.layout_moving()
        {
            return None;
        }
        // Something moving may move a live OS control, or move over one:
        // the frame is planned again (`core::native_host`).
        if self.native_host.any_live() && self.transitions.animating() {
            return None;
        }
        let painted = self.transitions.advance(now);
        let mut rects = Vec::new();
        if !painted.is_empty() {
            let tree = self.tree.as_mut()?;
            patch(tree, &painted, Affine::IDENTITY, &mut Some(&mut rects));
            // Something moving under the pointer may change what is hovered:
            // rebuild if a look or the view depends on that. (The frame on
            // screen is still the baseline to diff against.)
            if !self.watch.is_empty() && self.watch.changed(&self.interactions()) {
                return None;
            }
            // And the hover (the theme's highlight, the pointer handlers')
            // goes to what is under it now: built for that.
            if self.rest_moved() {
                return None;
            }
            let presented = self.presented.as_mut()?;
            patch(presented, &painted, Affine::IDENTITY, &mut None);
        }
        self.update_highlights(theme, Some(now));
        self.crossfade.advance(Some(now));
        // Overlay scroll bars fading out.
        rects.extend(self.restamp_scroll_bars(theme, now));
        self.animating = self.transitions.animating()
            || self.highlights.animating(Some(now))
            || self.crossfade.active()
            || self.scroll_bars.animating(theme, Some(now));
        if self.animating {
            crate::platform::frame::request();
        }
        // What is drawn over the tree, as `take_damage` would.
        let hover_changed = self.highlight_alphas != self.painted_highlights;
        let (old, new) = (self.presented.as_ref()?, self.tree.as_ref()?);
        let damage = match self.overlay_damage_rects(old, new, hover_changed, false) {
            Some(more) => {
                rects.extend(more);
                if rects.is_empty() {
                    Damage::None
                } else {
                    Damage::Regions(crate::core::coalesce(rects))
                }
            }
            None => Damage::Full,
        };
        let changed = match &damage {
            Damage::Regions(rects) => rects.clone(),
            _ => Vec::new(),
        };
        let damage = crate::merge_regions(damage, self.take_content_damage(&changed));
        self.painted_highlights = self.highlight_alphas.clone();
        crate::app_dbg(format_args!("present: animated without a build"));
        Some((self.paint_scene(theme, font), damage))
    }

    /// Point the hover and press highlights at the elements hovered and
    /// pressed, as of `now`, and work out how strongly each is drawn: the
    /// theme's overlay lightens the hovered tappable element, twice over while
    /// pressed, fading between states. (Not on the press-outside catchers of
    /// overlays, nor on elements that style their own hover and press looks.)
    pub(crate) fn update_highlights(&mut self, theme: &Theme, now: Option<std::time::Duration>) {
        let lit = |id: Option<ActionId>| {
            id.filter(|id| !self.catchers.contains(id) && !self.styled_actions.contains(id))
        };
        let (hovered, pressed) = (lit(self.hovered), lit(self.pressed));
        self.highlights.update(hovered, pressed, now);
        let overlay = theme.palette.hover_overlay;
        self.highlight_alphas = self
            .highlights
            .levels(now)
            .into_iter()
            .map(|(id, level)| (id, (overlay.a as f64 * level).round().min(255.0) as u8))
            .filter(|(_, a)| *a > 0)
            .collect();
    }
}

/// Write the `painted` looks on the nodes of `node`'s subtree with their
/// identities (`outer` maps its parent's coordinates to the window), adding
/// where each change shows, before and after, to `rects` if given.
fn patch(
    node: &mut LayoutNode,
    painted: &HashMap<ElementKey, Painted>,
    outer: Affine,
    rects: &mut Option<&mut Vec<Rect>>,
) {
    if let Some(p) = node.key.and_then(|k| painted.get(&k)) {
        let whole = p.moves(node);
        if let Some(rects) = rects {
            rects.push(crate::core::diff::changed_extent(node, outer, whole));
        }
        p.apply(node);
        if let Some(rects) = rects {
            rects.push(crate::core::diff::changed_extent(node, outer, whole));
        }
    }
    let inner = crate::core::diff::to_window(node, outer);
    for child in &mut node.children {
        patch(child, painted, inner, rects);
    }
}

#[cfg(test)]
mod deadline_tests {
    use crate::platform::time::{self, test_clock};
    use crate::prelude::*;
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    #[test]
    fn timed_builds_keep_the_first_deadline_and_rebuild_memos() {
        let builds = Rc::new(Cell::new(0));
        let count = builds.clone();
        let mut app = App::new((), move |_, cx: &mut Cx<()>| {
            cx.memo("clock", (), |cx| {
                let n = count.get();
                count.set(n + 1);
                if n == 0 {
                    cx.request_frame_after(Duration::from_secs(1));
                    cx.request_frame_at(cx.frame_time() + Duration::from_millis(250));
                    cx.request_frame_after(Duration::from_secs(2));
                }
                label(cx, format!("{n}"))
            })
        })
        .logical_size(Size::new(80., 40.))
        .no_font();
        app.render_once();
        assert!(!app.animating());
        assert_eq!(app.next_frame_delay(), Some(Duration::from_millis(250)));
        test_clock::advance(Duration::from_millis(249));
        assert_eq!(app.next_frame_delay(), Some(Duration::from_millis(1)));
        assert_eq!(
            app.wake_views(time::now()),
            Some(time::now() + Duration::from_millis(1))
        );
        assert!(!app.panes[0].dirty);
        test_clock::advance(Duration::from_millis(1));
        assert_eq!(app.next_frame_delay(), Some(Duration::ZERO));
        assert_eq!(app.wake_views(time::now()), None);
        assert!(app.panes[0].dirty);
        app.render_once();
        assert_eq!(builds.get(), 2);
        assert_eq!(app.next_frame_delay(), None);
        app.render_once();
        assert_eq!(builds.get(), 2, "the idle subtree can be reused");
    }

    #[test]
    fn a_new_build_can_cancel_or_bring_forward_its_wake() {
        let mut app = App::new(0, |n: &i32, cx| {
            match n {
                0 => cx.request_frame_after(Duration::from_millis(100)),
                1 => (),
                2 => cx.request_frame_at(cx.frame_time()),
                _ => cx.request_frame_after(Duration::ZERO),
            }
            label(cx, "clock")
        })
        .logical_size(Size::new(80., 40.))
        .no_font();
        app.render_once();
        assert!(app.next_frame_delay().is_some());
        app.state = 1;
        app.render_once();
        assert_eq!(app.next_frame_delay(), None);
        for n in [2, 3] {
            app.state = n;
            app.render_once();
            assert!(app.animating());
            assert_eq!(app.next_frame_delay(), Some(Duration::ZERO));
        }
    }
}
