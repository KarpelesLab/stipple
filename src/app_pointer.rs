//! Raw pointer and wheel events in the [`App`]: every button, move and wheel
//! scroll reaches the [`Element::on_pointer`](crate::core::Element::on_pointer)
//! and [`Element::on_wheel`](crate::core::Element::on_wheel) handler under
//! the pointer (or the one holding the capture) ahead of the app's own
//! handling, with click counts, the buttons held and the modifiers; the
//! pointer leaving the window clears every hover. The pointer lock (relative
//! motion with the cursor hidden and held in place) is kept here too. See
//! `docs/pointer-events.md`.
//!
//! A pointer at rest is over whatever comes under it: after a frame is
//! built, the hover is taken again where the pointer is, as a move there
//! would take it (see [`Pane::rest_hover`]). So after a list scrolls under a
//! mouse that doesn't move (by the wheel, the keys, a scroll bar or the
//! app), or content grows or shrinks under it, the hover highlight,
//! `.hovered` looks, the cursor and the pointer handlers' `Leave` follow
//! what is under the pointer now, not what was.

use std::collections::HashMap;

use crate::core::{
    ElementKey, LayoutNode, PointerButtons, PointerEvent, PointerEventKind, PointerId, ScrollId,
    WheelEvent, WheelTarget, hit_test, pointer_at, pointer_local, wheel_target_at,
};
use crate::geometry::{Point, Vec2};
use crate::platform::time::Instant;
use crate::platform::{ButtonState, Event, PointerButton, ScrollDelta, Window, WindowId};
use crate::style::Theme;
use crate::{App, ClickCounter, Pane, press_layer};

/// The pointer as the pointer handlers of one window see it.
#[derive(Debug, Default)]
pub(crate) struct PointerTrack {
    /// The buttons held.
    buttons: PointerButtons,
    /// The element a press went down on, which gets the moves and releases
    /// until the last button is up.
    capture: Option<PointerId>,
    /// The element the pointer is over, to tell it when it leaves.
    hover: Option<PointerId>,
    /// Consecutive presses of `last_button`, and the last one's count (for its
    /// release).
    clicks: ClickCounter,
    last_button: Option<PointerButton>,
    count: u32,
    /// Whether the pointer is locked to the window (see
    /// [`App::pane_pointer_lock`]).
    pub(crate) locked: bool,
    /// Whether the pointer hovers where it is (`Pane::last_pointer`): a
    /// mouse (or a pen) moved there. What a build puts under it is hovered
    /// then (see [`Pane::rest_hover`]); a finger has no hover.
    pub(crate) hovering: bool,
    /// The elements the primary press went down on (see
    /// [`press_path`](crate::core::interact::press_path)): pressed while
    /// `Pane::press_at` holds and the pointer is over them.
    pub(crate) press_path: Vec<ElementKey>,
    /// Where the pointer was and how far each container was scrolled when
    /// the states of a pointer at rest last asked for a build (see
    /// [`Pane::rest_states`]).
    rest_built: Option<(Point, HashMap<ScrollId, f64>)>,
}

impl PointerTrack {
    /// Forget the buttons held and the capture: their releases won't come
    /// here (a drag handed to the system took the pointer).
    pub(crate) fn release_all(&mut self) {
        self.buttons = PointerButtons::NONE;
        self.capture = None;
    }

    /// Hand the capture and the hover to their elements' pointer handlers in
    /// the frame just built (see `core::runtime::follow`). An element that
    /// went loses them, as a removed element loses a browser's pointer
    /// capture: what follows goes to whatever is under the pointer.
    pub(crate) fn follow(
        &mut self,
        pointer: &crate::core::runtime::Handles<
            '_,
            PointerId,
            impl Fn(&crate::core::LayoutNode) -> Option<PointerId>,
        >,
    ) {
        self.capture = pointer.opt(self.capture);
        self.hover = pointer.opt(self.hover);
    }
}

/// What [`App::pane_pointer_input`] did with an event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PointerInput {
    /// A handler ran, or a hover changed: repaint.
    pub(crate) redraw: bool,
    /// Nothing else handles the event (the wheel went to a handler, or a
    /// button the app has no use for of its own).
    pub(crate) done: bool,
}

impl<S: 'static> Pane<S> {
    /// The element with a pointer handler under `pos`, in the layer a press
    /// there reaches.
    fn pointer_target(&self, pos: Point) -> Option<PointerId> {
        let tree = self.tree.as_ref()?;
        let layer = press_layer(tree, self.overlay_active, pos).0;
        let pointers = &self.handlers;
        pointer_at(layer, pos, &|id| pointers.pointers_ref().has_pointer(id))
    }

    /// Run `id`'s pointer handler with an event at `pos`. Returns whether it
    /// ran.
    #[allow(clippy::too_many_arguments)]
    fn send_pointer(
        &mut self,
        state: &mut S,
        id: PointerId,
        kind: PointerEventKind,
        button: Option<PointerButton>,
        pos: Point,
        click_count: u32,
    ) -> bool {
        self.send_pointer_moving(state, id, kind, button, pos, click_count, Vec2::ZERO)
    }

    /// Move the pointer's capture to `id` mid-press, at `at`: the element
    /// holding it gets a release (its press is over), and `id` a press, so
    /// it follows the moves from here (a touch pull handed from a list row
    /// to the list pulled to refresh around it).
    pub(crate) fn hand_pointer_to(&mut self, state: &mut S, id: PointerId, at: Point) {
        if self.pointer.capture == Some(id) {
            return;
        }
        let left = Some(PointerButton::Left);
        if let Some(held) = self.pointer.capture.take() {
            self.send_pointer(state, held, PointerEventKind::Up, left, at, 1);
        }
        self.pointer.capture = Some(id);
        self.pointer.hover = Some(id);
        self.send_pointer(state, id, PointerEventKind::Down, left, at, 1);
    }

    /// [`send_pointer`](Self::send_pointer), with the locked pointer's
    /// `movement`.
    #[allow(clippy::too_many_arguments)]
    fn send_pointer_moving(
        &mut self,
        state: &mut S,
        id: PointerId,
        kind: PointerEventKind,
        button: Option<PointerButton>,
        pos: Point,
        click_count: u32,
        movement: Vec2,
    ) -> bool {
        let Some((position, size)) = self.tree.as_ref().and_then(|t| pointer_local(t, id, pos))
        else {
            return false;
        };
        let ev = PointerEvent {
            kind,
            button,
            buttons_held: self.pointer.buttons,
            position,
            window_position: pos,
            size,
            modifiers: crate::platform::pointer_modifiers(),
            click_count,
            movement,
        };
        crate::app_dbg(format_args!("pointer {ev:?} to {id:?}"));
        let ran = self.handlers.pointers().dispatch_pointer(id, &ev, state);
        if ran {
            self.handlers.settle(state);
            self.dirty = true;
        }
        // The handler took the press for a drag of its own (a sheet): the
        // release taps or focuses nothing.
        if crate::core::take_press_claimed() {
            self.cancel_press();
        }
        ran
    }

    /// Tell the element the pointer was over that it left. Returns whether a
    /// handler ran.
    fn pointer_leave(&mut self, state: &mut S, pos: Point) -> bool {
        match self.pointer.hover.take() {
            Some(id) => self.send_pointer(state, id, PointerEventKind::Leave, None, pos, 0),
            None => false,
        }
    }

    /// The pointer moved to `pos` with no capture: leave the element it was
    /// over if it's on another now, and move over the one under it.
    fn pointer_hover(&mut self, state: &mut S, pos: Point) -> bool {
        let under = self.pointer_target(pos);
        let mut ran = false;
        if under != self.pointer.hover {
            ran |= self.pointer_leave(state, pos);
            self.pointer.hover = under;
        }
        if let Some(id) = under {
            ran |= self.send_pointer(state, id, PointerEventKind::Move, None, pos, 0);
        }
        ran
    }

    /// Whether `pos` is outside the window.
    fn outside_window(&self, pos: Point) -> bool {
        let size = self.attrs.logical_size;
        pos.x < 0.0 || pos.y < 0.0 || pos.x >= size.width || pos.y >= size.height
    }
}

impl<S: 'static> App<S> {
    /// Deliver a pointer button, move or wheel `event` to the pointer and
    /// wheel handlers (ahead of the app's own handling, which still follows
    /// unless [`PointerInput::done`]).
    pub(crate) fn pane_pointer_input(
        &mut self,
        idx: usize,
        event: &Event,
        now: Instant,
    ) -> PointerInput {
        let out = self.pane_pointer_input_inner(idx, event, now);
        // A press held on a scroll bar repeats on a timer.
        self.sync_scroll_bar_timer(idx);
        out
    }

    fn pane_pointer_input_inner(
        &mut self,
        idx: usize,
        event: &Event,
        now: Instant,
    ) -> PointerInput {
        let App {
            state,
            theme,
            font,
            panes,
            ..
        } = self;
        let pane = &mut panes[idx];
        let mut out = PointerInput::default();
        match *event {
            Event::PointerButton {
                button,
                state: ButtonState::Pressed,
                position,
            } => {
                pane.ensure_tree(state, theme, font.get());
                pane.pointer_in = true;
                pane.last_pointer = position;
                // A left press on a scroll bar is the bar's.
                if button == PointerButton::Left
                    && pane.pointer.capture.is_none()
                    && pane.scroll_bar_press(theme, position)
                {
                    out.redraw = true;
                    out.done = true;
                    return out;
                }
                let track = &mut pane.pointer;
                if track.buttons.contains(button) {
                    // Its release never came (the window lost the pointer):
                    // start afresh.
                    track.release_all();
                }
                track.buttons = track.buttons.with(button);
                if track.last_button != Some(button) {
                    track.clicks.reset();
                }
                track.last_button = Some(button);
                track.count = track.clicks.press(now, position);
                let count = track.count;
                let target = pane
                    .pointer
                    .capture
                    .or_else(|| pane.pointer_target(position));
                if let Some(id) = target {
                    pane.pointer.capture = Some(id);
                    pane.pointer.hover = Some(id);
                    out.redraw = pane.send_pointer(
                        state,
                        id,
                        PointerEventKind::Down,
                        Some(button),
                        position,
                        count,
                    );
                }
                // The app presses with the left button and opens context
                // menus with the right one; the middle one pastes the primary
                // selection into editable text, unless an `on_pointer`
                // element took it. Nothing else.
                out.done = match button {
                    PointerButton::Left | PointerButton::Right => false,
                    PointerButton::Middle => target.is_some(),
                    _ => true,
                };
            }
            Event::PointerButton {
                button,
                state: ButtonState::Released,
                position,
            } => {
                pane.ensure_tree(state, theme, font.get());
                pane.last_pointer = position;
                if button == PointerButton::Left && pane.scroll_bars.holding() {
                    out.redraw = pane.scroll_bar_release(theme, position);
                    out.done = true;
                    return out;
                }
                pane.pointer.buttons = pane.pointer.buttons.without(button);
                let count = if pane.pointer.last_button == Some(button) {
                    pane.pointer.count
                } else {
                    1
                };
                let target = pane
                    .pointer
                    .capture
                    .or_else(|| pane.pointer_target(position));
                if let Some(id) = target {
                    out.redraw |= pane.send_pointer(
                        state,
                        id,
                        PointerEventKind::Up,
                        Some(button),
                        position,
                        count,
                    );
                }
                if pane.pointer.buttons.is_empty() {
                    pane.pointer.capture = None;
                    if pane.outside_window(position) {
                        // Released outside the window: the pointer left it
                        // while the press held it.
                        out.redraw |= pane.pointer_leave(state, position);
                        out.redraw |= pane.hovered.take().is_some();
                        pane.pointer_in = false;
                        pane.pointer.hovering = false;
                    } else if pane.pointer_target(position) != pane.pointer.hover {
                        // Released over something else: that's where it is.
                        out.redraw |= pane.pointer_hover(state, position);
                    }
                }
                out.done = button != PointerButton::Left;
            }
            // The locked pointer stays put: a move (a backend's own warp)
            // means nothing.
            Event::PointerMoved { .. } if pane.pointer.locked => out.done = true,
            Event::PointerDelta { dx, dy } => {
                pane.ensure_tree(state, theme, font.get());
                let at = pane.last_pointer;
                let target = pane.pointer.capture.or_else(|| pane.pointer_target(at));
                if let Some(id) = target {
                    out.redraw = pane.send_pointer_moving(
                        state,
                        id,
                        PointerEventKind::Motion,
                        None,
                        at,
                        0,
                        Vec2::new(dx, dy),
                    );
                }
                out.done = true;
            }
            Event::PointerMoved { position } => {
                pane.ensure_tree(state, theme, font.get());
                // A dragged scroll bar thumb follows the pointer.
                if pane.scroll_bars.holding() {
                    pane.last_pointer = position;
                    out.redraw = pane.scroll_bar_drag(theme, position);
                    out.done = true;
                    return out;
                }
                out.redraw = pane.scroll_bar_hover(theme, Some(position));
                match pane.pointer.capture {
                    Some(id) => {
                        out.redraw |=
                            pane.send_pointer(state, id, PointerEventKind::Move, None, position, 0);
                    }
                    None => out.redraw |= pane.pointer_hover(state, position),
                }
            }
            Event::PointerLeft if !pane.scroll_bars.holding() => {
                out.redraw = pane.scroll_bar_hover(theme, None);
            }
            Event::Scroll { delta } => {
                pane.ensure_tree(state, theme, font.get());
                let at = pane.last_pointer;
                let target = pane.tree.as_ref().and_then(|t| {
                    let layer = press_layer(t, pane.overlay_active, at).0;
                    let pointers = &pane.handlers;
                    let (dx, dy) = (delta.dx, delta.dy);
                    wheel_target_at(layer, at, &|id| {
                        pointers.pointers_ref().takes_wheel(id, dx, dy)
                    })
                });
                if let Some(WheelTarget::Handler(id)) = target {
                    out.redraw = pane.send_wheel(state, id, delta, at);
                    out.done = true;
                }
            }
            _ => {}
        }
        out
    }

    /// The pointer left window `idx`: nothing is hovered any more, unless a
    /// press holds the pointer (its release outside the window ends the
    /// hover then). Returns whether to repaint.
    pub(crate) fn pane_pointer_left(&mut self, idx: usize) -> bool {
        let App { state, panes, .. } = self;
        let pane = &mut panes[idx];
        if pane.pointer_latched() || pane.press_at.is_some() || !pane.pointer.buttons.is_empty() {
            return false;
        }
        let at = pane.last_pointer;
        let mut redraw = pane.pointer_leave(state, at);
        // The theme's hover highlight, and `.hovered` looks.
        redraw |= pane.hovered.take().is_some();
        pane.pointer_in = false;
        pane.pointer.hovering = false;
        redraw | pane.refresh_interactions()
    }
}

impl<S: 'static> Pane<S> {
    /// Whether the hover follows what comes under the pointer where it
    /// rests (`last_pointer`), as it follows the pointer's moves: a mouse's
    /// in the window, its moves not held by a gesture (a drag, a text
    /// selection, a press on a scroll bar), not locked, with no drag from
    /// another application over the window. Not a finger's: touch has no
    /// hover.
    pub(crate) fn hover_follows(&self) -> bool {
        self.pointer.hovering
            && self.pointer_in
            && !self.pointer.locked
            && self.touch.primary().is_none()
            && !self.pointer_latched()
            && !self.scroll_bars.holding()
            && !self.dnd.offered()
    }

    /// The frame just laid out (`tree`, scrolled) may have put something
    /// else under a pointer at rest (a scroll by the wheel, the keys, a
    /// scroll bar or the app, content that grew or shrank): the hovered
    /// element is the tappable one under it now, as a move there would
    /// make it, so the theme's hover highlight (and an OS-drawn control's
    /// hover) is on that one in this very frame; the scroll bar part under
    /// it shows its hover look. A press keeps what it pressed (`pressed`),
    /// as when the pointer moves off it. Returns whether the view must be
    /// built again: an open menu follows the hover to the row under the
    /// pointer.
    pub(crate) fn rest_hover(&mut self, tree: &LayoutNode, theme: &Theme) -> bool {
        if !self.hover_follows() {
            return false;
        }
        let at = self.last_pointer;
        self.rest_bar_hover(tree, theme, at);
        let under = hit_test(press_layer(tree, self.overlay_active, at).0, at);
        if under == self.hovered {
            return false;
        }
        crate::app_dbg(format_args!(
            "pointer at rest at {at:?}: hover {:?} -> {under:?}",
            self.hovered
        ));
        self.hovered = under;
        under.is_some_and(|id| self.menu_ui.borrow_mut().hover(id))
    }

    /// After a build, with the frame on `self.tree`: whether the states a
    /// look or the view depends on (`.hovered`, `.pressed`,
    /// `Cx::interaction`) differ for a pointer at rest over what moved
    /// under it, so the view is built again with them (the build worked
    /// them out on the frame before). Once for the same pointer and scroll
    /// offsets: a look that takes its element from under the pointer, and
    /// gives it back when it goes, rests there.
    pub(crate) fn rest_states(&mut self) -> bool {
        let built = self.pointer.rest_built.take();
        if !self.hover_follows()
            || self.watch.is_empty()
            || !self.watch.changed(&self.interactions())
        {
            return false;
        }
        let now = (self.last_pointer, self.scroll_offsets.clone());
        if built.as_ref() == Some(&now) {
            return false;
        }
        self.pointer.rest_built = Some(now);
        true
    }

    /// Whether the element under a pointer at rest is no longer the hovered
    /// one on the tree on screen (an animation frame moved them), the
    /// tappable one or the one with `on_pointer`: the frame is built then,
    /// to hover it.
    pub(crate) fn rest_moved(&self) -> bool {
        if !self.hover_follows() {
            return false;
        }
        let at = self.last_pointer;
        self.tap_at(at) != self.hovered
            || (self.pointer.capture.is_none() && self.pointer_target(at) != self.pointer.hover)
    }

    /// After a frame is built, the pointer handlers' side of
    /// [`rest_hover`](Self::rest_hover): when the element with `on_pointer`
    /// under a pointer at rest is another one now, the one it was over gets
    /// its `Leave` and the one under it a `Move`, as a move there would send
    /// them. One still under it gets nothing (the pointer didn't move). A
    /// press holding the capture keeps it. Returns whether a handler ran
    /// (the view is built again, next frame).
    pub(crate) fn pointer_rest(&mut self, state: &mut S) -> bool {
        if !self.hover_follows() || self.pointer.capture.is_some() {
            return false;
        }
        let at = self.last_pointer;
        if self.pointer_target(at) == self.pointer.hover {
            return false;
        }
        let ran = self.pointer_hover(state, at);
        if ran {
            crate::platform::frame::request();
        }
        ran
    }
}

impl<S: 'static> Pane<S> {
    /// Run `id`'s wheel handler with `delta`, the pointer at `pos`.
    fn send_wheel(&mut self, state: &mut S, id: PointerId, delta: ScrollDelta, pos: Point) -> bool {
        let Some((position, _)) = self.tree.as_ref().and_then(|t| pointer_local(t, id, pos)) else {
            return false;
        };
        let ev = WheelEvent {
            dx: delta.dx,
            dy: delta.dy,
            unit: delta.unit,
            phase: delta.phase,
            position,
            window_position: pos,
            modifiers: crate::platform::pointer_modifiers(),
        };
        crate::app_dbg(format_args!("wheel {ev:?} to {id:?}"));
        let ran = self.handlers.pointers().dispatch_wheel(id, &ev, state);
        if ran {
            self.handlers.settle(state);
            self.dirty = true;
        }
        ran
    }
}

impl<S: 'static> App<S> {
    /// Hear when the pointer lock starts (`true`) or ends (`false`) in a
    /// window, with its id: ended by the app, lost to the system (the window
    /// lost focus, Escape in a browser, the compositor took it back), or
    /// refused (no pointer lock on the platform, or no user gesture on the
    /// web). A game shows "click to resume" on `false`. The view reads the
    /// same through [`Cx::pointer_locked`](crate::core::Cx::pointer_locked).
    /// Lock and unlock with
    /// [`AppHandle::set_pointer_lock`](crate::core::AppHandle::set_pointer_lock).
    pub fn on_pointer_lock(mut self, hook: impl FnMut(&mut S, WindowId, bool) + 'static) -> Self {
        self.lifecycle.pointer_lock = Some(Box::new(hook));
        self
    }

    /// Lock (`true`) or release the pointer of window `idx`, asking the
    /// platform through `apply` (which answers whether the pointer is locked
    /// as asked). Returns whether anything changed (the pane then rebuilds).
    pub(crate) fn pane_pointer_lock(
        &mut self,
        idx: usize,
        locked: bool,
        apply: impl FnOnce(bool) -> bool,
    ) -> bool {
        let Some(pane) = self.panes.get_mut(idx) else {
            return false;
        };
        if pane.pointer.locked == locked {
            return false;
        }
        let ok = apply(locked);
        let now = locked && ok;
        crate::app_dbg(format_args!("pointer lock {locked} -> {now}"));
        pane.pointer.locked = now;
        let id = pane.id;
        self.pointer_lock_report(idx, id, now);
        true
    }

    fn pointer_lock_report(&mut self, idx: usize, id: WindowId, locked: bool) {
        self.panes[idx].dirty = true;
        if let Some(hook) = self.lifecycle.pointer_lock.as_mut() {
            hook(&mut self.state, id, locked);
            for pane in &mut self.panes {
                pane.dirty = true;
            }
        }
    }

    /// Ask `window` (pane `idx`) to lock or release the pointer, as
    /// [`WindowRequest::PointerLock`](crate::platform::WindowRequest::PointerLock)
    /// and the window losing focus or the lock do. Returns whether anything
    /// changed.
    pub(crate) fn window_pointer_lock(
        &mut self,
        idx: usize,
        window: &dyn Window,
        locked: bool,
    ) -> bool {
        self.pane_pointer_lock(idx, locked, |on| window.set_pointer_lock(on))
    }

    /// Whether the primary window has the pointer locked, as far as the app
    /// knows.
    pub fn pointer_locked(&self) -> bool {
        self.panes[0].pointer.locked
    }

    /// Lock or release the primary window's pointer as a platform with a
    /// pointer lock would (for tests): `granted` is what the platform
    /// answers. Returns whether that changed anything.
    pub fn set_pointer_locked(&mut self, locked: bool, granted: bool) -> bool {
        self.pane_pointer_lock(0, locked, |_| granted)
    }
}

/// App-level helpers for tests and headless drivers.
impl<S: 'static> App<S> {
    /// Feed the primary window a pointer `event` (a button, move, leave or
    /// scroll) as the run loop would, minus repainting. Returns whether the
    /// window needs a repaint.
    pub fn pointer_event(&mut self, event: Event) -> bool {
        let now = crate::platform::time::now();
        let input = self.pane_pointer_input(0, &event, now);
        if input.done {
            return input.redraw;
        }
        input.redraw
            | match event {
                Event::PointerButton {
                    button: PointerButton::Left,
                    state: ButtonState::Pressed,
                    position,
                } => self.pane_pointer_down(0, position),
                Event::PointerButton {
                    button: PointerButton::Left,
                    state: ButtonState::Released,
                    position,
                } => self.pane_pointer_up(0, position),
                Event::PointerButton {
                    button: PointerButton::Right,
                    state: ButtonState::Pressed,
                    position,
                } => self.pane_context_at(0, position),
                Event::PointerMoved { position } => {
                    self.panes[0].last_pointer = position;
                    self.pane_pointer_move(0, position)
                }
                Event::PointerLeft => self.pane_pointer_left(0),
                Event::Scroll { delta } => {
                    let (dx, dy) = delta.in_pixels();
                    self.pane_scroll_by(0, dx, dy)
                }
                _ => false,
            }
    }
}
