//! What a window keeps from one build to the next by the handles a build
//! hands out, given to the same elements' handles in the next (see
//! `core::runtime::follow`). Each is followed by one of two rules, by what
//! losing it, or handing it to the wrong element, would cost:
//!
//! - **Kept** ([`Follow::kept`]): losing it would drop the user's work or a
//!   live control, so an unkeyed element whose place moved (a label above
//!   an unkeyed form) is taken to be the element now holding its number, as
//!   before identities. The keyboard focus and what hangs on it (the caret
//!   last scrolled into view, the field composing input-method text, the
//!   focus a drawn message box gives back, the field whose touch handles
//!   show and the handle being dragged), a paste whose text comes later
//!   (it goes where the focus went), the scroll containers' offsets with
//!   their bars' state and a finger scrolling or flinging one, and the live
//!   OS controls (see `core::native_host`).
//! - **By identity only** ([`Follow::id`]): handed to another element it
//!   would act on that one, and losing it costs a gesture at most. The
//!   control pressed (released, it would click another) and the one
//!   hovered with their fading highlights, the slider dragged, the text
//!   being selected with the pointer, the drag and drop (its source and the
//!   target under it), the pointer's capture and hover, the element a pinch
//!   goes to, and the open context menu (another row's would delete that
//!   row). The OS controls' fades between pictures go by identity too:
//!   losing one only snaps a picture.

use crate::Pane;
use crate::core::runtime::{ScrollMoves, Who};
use crate::core::{ContextId, Element, ElementKey, Follow, LayoutNode, OverlaySpec};
use crate::widgets::menus::MenuRoot;

/// What following the handles into a new frame did that the frame must
/// answer.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Carried {
    /// The focus was lost: its element went (or takes no focus now).
    pub(crate) lost_focus: bool,
    /// Scroll containers' handles moved: the view read their offsets by the
    /// handles they had, and is built again with them.
    pub(crate) scrolls_moved: bool,
}

impl<S> Pane<S> {
    /// A number that changes whenever the focus goes to another element,
    /// and not when it follows its element into a new frame: what a paste
    /// answered later checks it still has the focus by.
    pub(crate) fn focus_serial(&mut self) -> u64 {
        if self.focused != self.focus_seen.0 {
            self.focus_seen = (self.focused, self.focus_seen.1 + 1);
        }
        self.focus_seen.1
    }

    /// After a build's layout, before anything works from its handles:
    /// move what the window keeps by handle from the tree before
    /// (`self.tree`, and where its scroll containers were) to the elements'
    /// handles in `new`, by each one's rule (see the [module docs](self)).
    pub(crate) fn follow_handles(&mut self, new: &LayoutNode) -> Carried {
        // A focus moved since the last frame counts as moved.
        self.focus_serial();
        let mut carried = Carried::default();
        // The scroll containers (theirs were noted before pages went off
        // stage, so those keep their offsets too).
        let moves = ScrollMoves::new(&self.scroll_marks, new);
        if !moves.is_still() {
            carried.scrolls_moved = true;
            self.scroll_offsets = moves.map(std::mem::take(&mut self.scroll_offsets));
            self.scroll_bars.follow(&moves);
            self.touch.follow_scroll(|id| moves.get(id));
        }
        let Some(old) = self.tree.as_ref() else {
            return carried;
        };
        let f = Follow { old, new };
        // Each handle followed once, however many hold it.
        let focus = f.handles(|n: &LayoutNode| n.focus);
        let action = f.handles(|n: &LayoutNode| n.action);
        let pointer = f.handles(|n: &LayoutNode| n.pointer);
        // Kept: the focus and what hangs on it.
        let had = self.focused.is_some();
        self.focused = focus.opt_kept(self.focused);
        if self.focused.is_some() {
            // The same element: the focus didn't move.
            self.focus_seen.0 = self.focused;
        }
        self.revealed = self
            .revealed
            .and_then(|(id, at, inset)| Some((focus.kept(id)?, at, inset)));
        self.preedit_owner = focus.opt_kept(self.preedit_owner);
        if let Some(back) = &mut self.alert_return {
            *back = focus.opt_kept(*back);
        }
        self.text_touch.follow(&f, &focus);
        // By identity only: what would act on another element.
        self.pressed = action.opt(self.pressed);
        self.hovered = action.opt(self.hovered);
        self.highlights.follow(|id| action.id(id));
        self.dragging = self.dragging.and_then(|(id, bounds, parent, at, rtl)| {
            Some((f.id(id, |n| n.drag)?, bounds, parent, at, rtl))
        });
        if self.dragging.is_none() {
            self.drag_held = false;
        }
        self.text_selecting = f.opt(self.text_selecting, |n| n.text_pos);
        self.dnd.follow(&f);
        self.pointer.follow(&pointer);
        self.touch.follow(|id| pointer.id(id));
        carried.lost_focus = had && self.focused.is_none();
        carried
    }

    /// While the frame is declared, before its open context menu is: give
    /// the menu to its element's context menu in this frame, found by the
    /// identity the element had in the frame before among the view's tree
    /// (`element`) and the overlays declared so far, or close it when the
    /// element went (by identity only: another row's menu could delete that
    /// row). The selection's menu (`was_select` in the frame before) is the
    /// selection's.
    pub(crate) fn follow_context_menu(
        &self,
        element: &Element,
        overlays: &[OverlaySpec],
        was_select: Option<ContextId>,
    ) {
        let Some(MenuRoot::Context { id, at }) = self.menu_ui.borrow().root else {
            return;
        };
        let now = if Some(id) == was_select {
            self.select_menu
        } else {
            let Some(who) = self
                .tree
                .as_ref()
                .and_then(|old| Who::of(old, &|n| n.context == Some(id)))
            else {
                // Not one of the frame's elements: kept as it is.
                return;
            };
            let identity = who.identity();
            let keys = ElementKey::layers(overlays);
            crate::core::runtime::element_with(element, ElementKey::root(0), identity)
                .or_else(|| {
                    overlays.iter().zip(keys).find_map(|(o, key)| {
                        crate::core::runtime::element_with(&o.content, key, identity)
                    })
                })
                .and_then(|el| el.context)
        };
        let mut ui = self.menu_ui.borrow_mut();
        match now {
            Some(now) => ui.root = Some(MenuRoot::Context { id: now, at }),
            None => ui.close(),
        }
    }
}
