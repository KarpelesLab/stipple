//! What a window keeps from one build to the next by the handles a build
//! hands out, given to the same elements' handles in the next (see
//! `core::runtime::follow`): the keyboard focus and what hangs on it (the
//! caret last scrolled into view, the field composing input-method text,
//! the focus a drawn message box gives back, the field whose touch handles
//! show), the control pressed and the one hovered with their fading
//! highlights, the slider dragged, the text being selected, the drag and
//! drop, the pointer's capture and the element a touch pinches; and the
//! context menu open, which the frame declares before it is laid out.

use crate::Pane;
use crate::core::runtime::Who;
use crate::core::{ContextId, Element, ElementKey, FocusId, Follow, LayoutNode, OverlaySpec};
use crate::widgets::menus::MenuRoot;

/// The element focused in a window, to be told again in a later frame (a
/// paste whose text comes later goes to it if it still has the focus): by
/// who it is, or by its handle where it has no identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FocusMark {
    Who(Who),
    Id(Option<FocusId>),
}

impl<S> Pane<S> {
    /// The element focused now, as [`FocusMark`] tells it.
    pub(crate) fn focus_mark(&self) -> FocusMark {
        let who = self
            .focused
            .zip(self.tree.as_ref())
            .and_then(|(f, tree)| Who::of(tree, &|n| n.focus == Some(f)));
        match who {
            Some(who) => FocusMark::Who(who),
            None => FocusMark::Id(self.focused),
        }
    }

    /// After a build's layout, before anything works from its handles:
    /// move what the window keeps by handle from the tree before
    /// (`self.tree`) to the elements' handles in `new`. What was on an
    /// element that went is dropped, not handed to the element now in its
    /// place. Returns whether that lost the focus (its element went, or
    /// takes no focus now).
    pub(crate) fn follow_handles(&mut self, new: &LayoutNode) -> bool {
        let Some(old) = self.tree.as_ref() else {
            return false;
        };
        let f = Follow { old, new };
        let focus = |n: &LayoutNode| n.focus;
        let action = |n: &LayoutNode| n.action;
        let had = self.focused.is_some();
        self.focused = f.opt(self.focused, focus);
        self.revealed = self
            .revealed
            .and_then(|(id, at, inset)| Some((f.id(id, focus)?, at, inset)));
        self.preedit_owner = f.opt(self.preedit_owner, focus);
        if let Some(back) = &mut self.alert_return {
            *back = f.opt(*back, focus);
        }
        self.pressed = f.opt(self.pressed, action);
        self.hovered = f.opt(self.hovered, action);
        self.highlights.follow(|id| f.id(id, action));
        self.dragging = self.dragging.and_then(|(id, bounds, parent, at, rtl)| {
            Some((f.id(id, |n| n.drag)?, bounds, parent, at, rtl))
        });
        if self.dragging.is_none() {
            self.drag_held = false;
        }
        self.text_selecting = f.opt(self.text_selecting, |n| n.text_pos);
        self.text_touch.follow(&f);
        self.dnd.follow(&f);
        self.pointer.follow(&f);
        self.touch.follow(|id| f.id(id, |n| n.pointer));
        had && self.focused.is_none()
    }

    /// While the frame is declared, before its open context menu is: give
    /// the menu to its element's context menu in this frame, found by the
    /// identity the element had in the frame before among the view's tree
    /// (`element`) and the overlays declared so far, or close it when the
    /// element went. The selection's menu (`was_select` in the frame before)
    /// is the selection's.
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
                .and_then(|old| crate::core::runtime::Who::of(old, &|n| n.context == Some(id)))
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
