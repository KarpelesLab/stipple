//! The reactive runtime: interaction context, retained layout tree, and event
//! dispatch.
//!
//! Turns the static [`Element`](crate::core::Element) IR into an interactive UI. A
//! [`Cx`] is threaded through the view-building closure so widgets can register
//! `on_tap` (pointer) and `on_key` (keyboard/focus) handlers; building yields
//! an [`Element`] tree plus a parallel [`Handlers`] table. Laying the tree out
//! produces a retained [`LayoutNode`] tree that [`hit_test`] (pointer) and
//! [`focus_at`] / [`collect_focusables`] (keyboard focus) query to route events
//! back to the registered handlers.
//!
//! Handlers stay out of the [`Element`] IR (they live in the `Cx` tables,
//! addressed by [`ActionId`] / [`FocusId`]) so `Element` stays `Clone`/`Debug`
//! and the IR remains diff-friendly for a future reconciler.

use crate::core::a11y::Semantics;
use crate::core::element::{Align, BoxStyle, Element};
use crate::core::handle::AppHandle;
use crate::geometry::{Affine, Point, Rect, Size};
use crate::platform::{CursorIcon, DragOffer, DropData};
use crate::render::Color;
use crate::style::Theme;
use std::collections::HashMap;

mod back;
mod focus;
mod follow;
mod memo;
pub use back::BackHandler;
pub(crate) use focus::{DefaultAction, FocusRequest, SharedFn};
#[cfg(test)]
pub(crate) use follow::lower;
pub(crate) use follow::{Follow, Handles, Mark, ScrollMarks, ScrollMoves, Who, element_with};
pub(crate) use memo::MemoCache;
pub(crate) use memo::MemoMark;

/// A boxed pointer-tap handler that mutates the app state `S`.
type TapFn<S> = Box<dyn FnMut(&mut S)>;
/// A boxed keyboard handler: receives the [`KeyInput`] for the focused element.
type KeyFn<S> = Box<dyn FnMut(&mut S, &KeyInput)>;
/// A boxed raw key handler (see
/// [`Element::on_raw_key`](crate::core::Element::on_raw_key)).
type RawKeyFn<S> = Box<dyn FnMut(&mut S, &crate::platform::KeyEvent) -> crate::core::keys::Handled>;
/// A boxed drag handler: receives the [`DragMotion`] (fraction handlers
/// registered with [`Cx::register_drag`] read [`DragMotion::fraction_x`]).
type DragFn<S> = Box<dyn FnMut(&mut S, &DragMotion)>;

/// A press or drag on editable text, resolved against its layout, delivered
/// to handlers registered with
/// [`Element::on_text_hit`](crate::core::Element::on_text_hit): the caret
/// position under the pointer, the pointer itself, and where the text's
/// images are, so an editor can tell a press on an image (or its resize
/// handles) from one in the text.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TextHit {
    /// The caret position under the pointer: a byte index into the text.
    pub index: usize,
    /// The pointer, relative to the text's box.
    pub point: Point,
    /// The width the text is laid out in.
    pub width: f64,
    /// Each image in the text (inline or floating): the byte of its U+FFFC
    /// and its box, relative to the text's box.
    pub objects: Vec<(usize, Rect)>,
    /// Which of the texts under the element the hit is in, counted in
    /// order from 0, when it holds more than one (a stack of lines, as
    /// [`text_view`](crate::widgets::text_view) builds): the one level with
    /// the pointer, or the first or last when the pointer is above or below
    /// them all. `index`, `point` and `objects` are that text's.
    pub leaf: usize,
}

impl TextHit {
    /// A hit at caret `index`, the pointer at `point` in a text `width`
    /// wide, with no images (to fake one in a test).
    pub fn new(index: usize, point: Point, width: f64) -> Self {
        Self {
            index,
            point,
            width,
            objects: Vec::new(),
            leaf: 0,
        }
    }

    /// In the `leaf`th text under the element.
    pub fn leaf(mut self, leaf: usize) -> Self {
        self.leaf = leaf;
        self
    }

    /// With `objects`: images' bytes and boxes.
    pub fn objects(mut self, objects: Vec<(usize, Rect)>) -> Self {
        self.objects = objects;
        self
    }
}

/// A pointer drag in progress, delivered to handlers registered with
/// [`Element::on_drag_motion`](crate::core::Element::on_drag_motion) on the
/// press and on every move until release. Positions are window logical pixels;
/// both rectangles are as laid out when the press landed, so they don't move
/// under the pointer while the drag reshapes the UI.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct DragMotion {
    /// Where the pointer is now.
    pub position: Point,
    /// Where the press landed.
    pub origin: Point,
    /// The dragged element's bounds at the press.
    pub bounds: Rect,
    /// The bounds of the dragged element's parent at the press (the track a
    /// divider or thumb moves along); the element's own bounds at the root.
    pub parent: Rect,
}

impl DragMotion {
    /// A motion with the pointer at `position` after a press at `origin`, on
    /// an element laid out at `bounds` inside `parent` (to fake one in a test).
    pub fn new(position: Point, origin: Point, bounds: Rect, parent: Rect) -> Self {
        DragMotion {
            position,
            origin,
            bounds,
            parent,
        }
    }

    /// The pointer's x position as a fraction (0..=1) across the element's
    /// press-time bounds: what [`Element::on_drag`](crate::core::Element::on_drag)
    /// handlers receive.
    pub fn fraction_x(&self) -> f64 {
        if self.bounds.width() > 0.0 {
            ((self.position.x - self.bounds.min_x()) / self.bounds.width()).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// How far the pointer has moved since the press.
    pub fn delta(&self) -> (f64, f64) {
        (
            self.position.x - self.origin.x,
            self.position.y - self.origin.y,
        )
    }

    /// This motion reflected left to right about the middle of
    /// [`parent`](Self::parent): every x measured from the other side. The
    /// `App` hands this to the handlers of an element laid out right to left,
    /// so a handler written for a left-to-right layout works in a mirrored
    /// one unchanged: [`fraction_x`](Self::fraction_x) counts from the right
    /// edge, and dragging left is a positive x [`delta`](Self::delta).
    pub fn mirrored(&self) -> DragMotion {
        let axis = self.parent.min_x() + self.parent.max_x();
        let point = |p: Point| Point::new(axis - p.x, p.y);
        let rect = |r: Rect| Rect::from_xywh(axis - r.max_x(), r.min_y(), r.width(), r.height());
        DragMotion {
            position: point(self.position),
            origin: point(self.origin),
            bounds: rect(self.bounds),
            parent: rect(self.parent),
        }
    }
}
/// A boxed text-pointer handler: receives a resolved byte index into the
/// element's text and whether the gesture *extends* a selection (drag) or
/// *places* the caret (initial press).
type TextPosFn<S> = Box<dyn FnMut(&mut S, &TextHit, bool)>;
/// A boxed secondary-click (context) handler: receives the click position in
/// logical pixels, so it can open a context menu there.
type ContextFn<S> = Box<dyn FnMut(&mut S, Point)>;
/// A boxed drop handler: receives the dropped data and the drop position.
type DropFn<S> = Box<dyn FnMut(&mut S, &DropData, Point)>;
/// A boxed drag-hover handler: told when a drag starts (`true`) and stops
/// (`false`) hovering its drop target.
type DropHoverFn<S> = Box<dyn FnMut(&mut S, bool)>;
/// A boxed drag-source handler: returns the payload of an in-app drag starting
/// on its element (`None` declines the drag).
type DragSourceFn<S> = Box<dyn FnMut(&mut S) -> Option<DropData>>;
/// A boxed drop-outside handler: told the payload of an in-app drag from its
/// drag source released outside every window of the app, and where on the
/// desktop (logical pixels), if known.
type DropOutsideFn<S> = Box<dyn FnMut(&mut S, &DropData, Option<Point>)>;

/// A registered drag source: its payload and what to do when it's dropped
/// outside the app's windows.
struct DragSource<S> {
    payload: DragSourceFn<S>,
    outside: Option<DropOutsideFn<S>>,
}

/// A registered drop target: what it accepts and its handlers.
struct DropTarget<S> {
    accepts: DragOffer,
    on_drop: DropFn<S>,
    on_hover: Option<DropHoverFn<S>>,
}

/// An opaque handle to a registered tap handler, stamped onto the element that
/// owns it and resolved against the [`Cx`] tap table on dispatch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ActionId(pub(crate) u32);

/// An opaque handle to a focusable element: one with a registered key
/// handler, or a button (or another control a tap activates) taking keyboard
/// focus through its tap handler.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FocusId(pub(crate) u32);

impl FocusId {
    /// The bit that marks a button's focus, made from its [`ActionId`]: the
    /// key handlers' ids count from 0 and never reach it.
    const TAP: u32 = 1 << 31;

    /// The focus of the control whose tap handler is `action`.
    pub(crate) fn tap(action: ActionId) -> Self {
        FocusId(Self::TAP | action.0)
    }

    /// Whether this is a button's focus ([`tap`](Self::tap)), with no key
    /// handler behind it.
    pub(crate) fn is_tap(self) -> bool {
        self.0 & Self::TAP != 0
    }
}

/// An opaque handle to an element with a registered drag handler.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DragId(pub(crate) u32);

/// An opaque handle to an editable text element with a registered text-pointer
/// handler (click-to-position / drag-to-select).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextPosId(pub(crate) u32);

/// An opaque handle to an element with a registered secondary-click (context)
/// handler, resolved against the [`Cx`] context table on a right-click.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ContextId(pub(crate) u32);

/// An opaque handle to an element registered as a drop target (see
/// [`Element::on_drop`](crate::core::Element::on_drop)), resolved against the
/// [`Cx`] drop table while a drag hovers it and when it is dropped on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DropId(pub(crate) u32);

/// An opaque handle to an element that starts in-app drags (see
/// [`Element::drag_source`](crate::core::Element::drag_source)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DragSourceId(pub(crate) u32);

/// An opaque handle to a scroll container. The app keeps a scroll offset per id
/// (adjusted by wheel events) and re-applies it each frame. Ids are handed out
/// in registration order; between builds the app moves each offset to its
/// container's id in the new build, found by the container's identity (see
/// [`Element::key`](crate::core::Element::key)), so a container inserted
/// before a keyed one doesn't take its offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ScrollId(pub(crate) u32);

/// A node whose children move with another container's sideways scrolling
/// (by [`ScrollId`] `id`), or against it (`pin`): see
/// [`Element::scroll_follow`](crate::core::Element::scroll_follow).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ScrollFollow {
    pub(crate) id: ScrollId,
    pub(crate) pin: bool,
}

/// A cloneable handle for asking the app to move scroll containers, from an
/// event handler (which only sees the state). Get one from
/// [`Cx::scroll_requests`]; requests apply before the next frame is built, so
/// [`Cx::scroll_offset`] reads them back. Used by the virtualized list to keep
/// the keyboard cursor in view.
#[derive(Clone, Debug, Default)]
pub struct ScrollRequests(std::rc::Rc<std::cell::RefCell<Vec<(ScrollId, f64)>>>);

impl ScrollRequests {
    /// Ask for container `id` to scroll to `offset` logical pixels from the top
    /// (clamped to its content when applied).
    pub fn scroll_to(&self, id: ScrollId, offset: f64) {
        self.0.borrow_mut().push((id, offset));
    }

    /// Take the pending requests, oldest first.
    pub(crate) fn take(&self) -> Vec<(ScrollId, f64)> {
        std::mem::take(&mut self.0.borrow_mut())
    }
}

/// A **caller-chosen** handle to an embedded-content viewport — a rectangle the
/// app fills with externally-rendered pixels (a browser page, video frame, or a
/// sandboxed content process's GPU surface). Unlike the auto-registered handler
/// ids, the value is chosen by the app so it stays stable across frames and can
/// be correlated with the content source that feeds it (see
/// [`Element::viewport`](crate::core::Element::viewport)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ViewportId(pub u32);

/// Where an [`OverlaySpec`] is positioned within the window.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Anchor {
    /// Place the overlay's top-left at an absolute window point (e.g. a menu
    /// dropped below its button).
    At(Point),
    /// Center the overlay in the window (e.g. a modal dialog).
    Center,
    /// Drop the overlay just below the element carrying this tap action (a
    /// select's option list under its button), at least as wide as it. It
    /// flips above when there's no room below, and is kept inside the window.
    /// Use [`Element::anchor_id`] to anchor to a button. When the button
    /// lives in another overlay, that overlay is laid out first.
    /// Falls back to the window's top-left when no such element is laid out.
    Below(ActionId),
    /// [`Below`](Self::Below) the element with this keyboard focus (a combo
    /// box's suggestions under its text field), which needn't take taps.
    BelowFocus(FocusId),
    /// Place the overlay's top-left at a window point (a context menu at the
    /// pointer), moved left or up as needed to keep it inside the window.
    Popup(Point),
    /// Place the overlay to the right of the element carrying this tap action,
    /// top-aligned with it (a submenu beside its item), or to its left when
    /// there's no room on the right. Kept inside the window. Falls back to the
    /// window's top-left when no such element is laid out (in the main tree or
    /// another overlay).
    RightOf(ActionId),
    /// Place the overlay against the window's edges: `horizontal` and
    /// `vertical` pick start, center or end (`Stretch` counts as start), inset
    /// by `margin` logical pixels (e.g. toasts in the bottom-right corner).
    Aligned {
        horizontal: Align,
        vertical: Align,
        margin: f64,
    },
    /// Like [`Aligned`](Self::Aligned), with a separate inset from each edge
    /// (logical pixels; `left` is the leading edge, `right` the trailing one,
    /// so they swap in a right-to-left layout). `Center` centers within the
    /// inset area. Toasts use it to sit above a bottom navigation bar.
    Inset {
        horizontal: Align,
        vertical: Align,
        insets: crate::geometry::Insets,
    },
}

impl Anchor {
    fn targets(self, el: &Element) -> bool {
        use crate::core::element::ElementKind;
        let here = match self {
            Self::Below(id) | Self::RightOf(id) => el.action == Some(id),
            Self::BelowFocus(id) => el.focus == Some(id),
            _ => return false,
        };
        here || match &el.kind {
            ElementKind::Stack { children, .. }
            | ElementKind::Grid { children, .. }
            | ElementKind::Layers { children, .. } => children.iter().any(|c| self.targets(c)),
            _ => false,
        }
    }
}

/// A floating layer drawn above the main tree — a menu, popover, tooltip, or
/// dialog. Declared during a build via [`Cx::overlay`]; the app lays it out at
/// its [`Anchor`] and paints it last (topmost). Its `content`'s handlers
/// register through the same [`Cx`], so taps/keys inside it work normally.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct OverlaySpec {
    pub content: Element,
    pub anchor: Anchor,
    /// When `true`, a translucent scrim is painted behind the overlay and blocks
    /// pointer events from reaching the main tree (a modal dialog).
    pub modal: bool,
    /// Action fired when the scrim (modal) or the area outside the overlay
    /// (non-modal) is pressed — typically a dismiss handler.
    pub dismiss: Option<ActionId>,
}

impl OverlaySpec {
    /// `content` placed at `anchor`: not modal, nothing fired when the
    /// pointer presses outside it.
    pub fn new(content: Element, anchor: Anchor) -> Self {
        OverlaySpec {
            content,
            anchor,
            modal: false,
            dismiss: None,
        }
    }

    /// Paint a scrim behind the overlay and keep the pointer from the main
    /// tree (`true`: a modal dialog).
    pub fn modal(mut self, modal: bool) -> Self {
        self.modal = modal;
        self
    }

    /// Fire `action` when the scrim, or the area outside the overlay, is
    /// pressed.
    pub fn dismiss(mut self, action: ActionId) -> Self {
        self.dismiss = Some(action);
        self
    }
}

/// A platform-neutral keyboard input, delivered to the focused element. The
/// app/platform layer translates raw key events into these.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeyInput {
    /// Committed text (one or more characters), e.g. from a key press or IME.
    Text(String),
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    /// Caret motion that *extends the selection* (Shift held). The `Select*`
    /// variants mirror the plain motions but keep the selection anchor.
    SelectLeft,
    SelectRight,
    SelectUp,
    SelectDown,
    SelectHome,
    SelectEnd,
    /// Select everything (e.g. Ctrl/Cmd+A).
    SelectAll,
    /// Copy the selection to the clipboard (Ctrl/Cmd+C).
    Copy,
    /// Cut the selection to the clipboard (Ctrl/Cmd+X).
    Cut,
    /// Paste the clipboard at the caret, replacing the selection (Ctrl+V;
    /// Cmd+V on an Apple host, where Ctrl+V is [`PageDown`](KeyInput::PageDown)).
    Paste,
    /// Move the caret to the previous word start (Ctrl+Left; Alt+Left on macOS).
    WordLeft,
    /// Move the caret to the next word end (Ctrl+Right; Alt+Right on macOS).
    WordRight,
    /// Extend the selection to the previous word start (with Shift).
    SelectWordLeft,
    /// Extend the selection to the next word end (with Shift).
    SelectWordRight,
    /// Delete the selection, or back to the previous word start
    /// (Ctrl+Backspace; Alt+Backspace on macOS).
    DeleteWordBackward,
    /// Delete the selection, or forward to the next word end
    /// (Ctrl+Delete; Alt+Delete on macOS).
    DeleteWordForward,
    /// Move the caret to the start of the text (Ctrl+Home; Cmd+Up on
    /// macOS). An element that doesn't edit text gets
    /// [`Home`](KeyInput::Home) for it.
    DocumentStart,
    /// Move the caret to the end of the text (Ctrl+End; Cmd+Down on macOS).
    /// An element that doesn't edit text gets [`End`](KeyInput::End).
    DocumentEnd,
    /// Extend the selection to the start of the text (with Shift). An
    /// element that doesn't edit text gets
    /// [`SelectHome`](KeyInput::SelectHome).
    SelectDocumentStart,
    /// Extend the selection to the end of the text (with Shift). An element
    /// that doesn't edit text gets [`SelectEnd`](KeyInput::SelectEnd).
    SelectDocumentEnd,
    /// Move the caret to the start of its paragraph (the text between line
    /// breaks), or, already there, to the previous paragraph's start
    /// (Option+Up on an Apple host, Cocoa's `moveBackward:` then
    /// `moveToBeginningOfParagraph:`). A single-line field's paragraph is
    /// the whole field. An element that doesn't edit text gets
    /// [`Up`](KeyInput::Up), as the key was before.
    ParagraphStart,
    /// Move the caret to the end of its paragraph, or, already there, to the
    /// next paragraph's end (Option+Down on an Apple host). An element that
    /// doesn't edit text gets [`Down`](KeyInput::Down).
    ParagraphEnd,
    /// Extend the selection to the start of the paragraph, then the
    /// previous one's (with Shift). An element that doesn't edit text gets
    /// [`SelectUp`](KeyInput::SelectUp).
    SelectParagraphStart,
    /// Extend the selection to the end of the paragraph, then the next
    /// one's (with Shift). An element that doesn't edit text gets
    /// [`SelectDown`](KeyInput::SelectDown).
    SelectParagraphEnd,
    /// Move the caret down a page: as many lines as the focused field shows,
    /// to the text's end from its last page (PageDown; on an Apple host
    /// Option+PageDown or Ctrl+V, Cocoa's `pageDown:`, where Cmd+V pastes).
    /// In a single-line field, to its end. In an element that doesn't edit
    /// text, the App scrolls a page down (see
    /// [`ScrollPageDown`](KeyInput::ScrollPageDown)) and the element gets
    /// the key too.
    PageDown,
    /// Extend the selection down a page (Shift+PageDown, or Ctrl+Shift+V on
    /// an Apple host).
    SelectPageDown,
    /// Move the caret up a page: as many lines as the focused field shows,
    /// to the text's start from its first page (PageUp; Option+PageUp on an
    /// Apple host, Cocoa's `pageUp:`). In a single-line field, to its start.
    /// In an element that doesn't edit text, the App scrolls a page up and
    /// the element gets the key too.
    PageUp,
    /// Extend the selection up a page (Shift+PageUp).
    SelectPageUp,
    /// Scroll a page down and leave the caret where it is (PageDown on an
    /// Apple host, Cocoa's `scrollPageDown:`). The App scrolls the vertical
    /// scroll container the focused element is or holds (a text area's
    /// lines), else, when that can't move, the innermost one around it that
    /// can, by its height less a little, so a line stays in view; a text
    /// field moves nothing. An element that doesn't edit text gets
    /// [`PageDown`](KeyInput::PageDown) for it.
    ScrollPageDown,
    /// Scroll a page up and leave the caret where it is (PageUp on an Apple
    /// host, Cocoa's `scrollPageUp:`). An element that doesn't edit text
    /// gets [`PageUp`](KeyInput::PageUp) for it.
    ScrollPageUp,
    /// Scroll to the text's start and leave the caret where it is (Home on
    /// an Apple host, Cocoa's `scrollToBeginningOfDocument:`; Shift+Home
    /// selects to the start, as
    /// [`SelectDocumentStart`](KeyInput::SelectDocumentStart)). The App
    /// scrolls the containers [`ScrollPageUp`](KeyInput::ScrollPageUp) does,
    /// to their top; a text field moves nothing. An element that doesn't
    /// edit text gets [`Home`](KeyInput::Home) for it.
    ScrollToStart,
    /// Scroll to the text's end and leave the caret where it is (End on an
    /// Apple host, Cocoa's `scrollToEndOfDocument:`). An element that
    /// doesn't edit text gets [`End`](KeyInput::End) for it.
    ScrollToEnd,
    /// Delete the selection, or from the caret to the end of its line; at
    /// the line's end, the line break (Ctrl+K on macOS, Cocoa's
    /// `deleteToEndOfParagraph:`).
    DeleteToLineEnd,
    /// Delete the selection, or from the start of the caret's line to the
    /// caret; at the line's start, the line break before it (Cmd+Backspace
    /// on macOS).
    DeleteToLineStart,
    /// Select the word (or run of punctuation / spaces) at the caret, as a
    /// double-click does.
    SelectWord,
    /// Select the line containing the caret, as a triple-click does. Single-line
    /// fields treat it as [`SelectAll`](KeyInput::SelectAll).
    SelectLine,
    /// Undo the last edit group (Ctrl/Cmd+Z).
    Undo,
    /// Redo the last undone edit group (Ctrl+Y, Ctrl/Cmd+Shift+Z).
    Redo,
    Enter,
    Escape,
    /// Input-method composition (preedit) text to show at the caret, not yet
    /// part of the text; `cursor` is the byte range within it the IME
    /// highlights. Empty `text` ends the composition. A following
    /// [`Text`](KeyInput::Text) commits the final text in its place.
    Preedit {
        text: String,
        cursor: Option<(usize, usize)>,
    },
    /// Delete `before` bytes before the selection and `after` bytes after it
    /// (around the caret when nothing is selected), as an input method asks
    /// (Wayland's `delete_surrounding_text`, Android's
    /// `deleteSurroundingText`). The selection stays, and stays selected: the
    /// text that follows replaces it. What is asked
    /// is deleted, widened to whole code points but not to grapheme clusters
    /// (unlike [`Backspace`](Self::Backspace) and [`Delete`](Self::Delete)):
    /// the input method counted what it means to replace.
    DeleteSurrounding {
        before: usize,
        after: usize,
    },
    /// Select `anchor..caret` (byte indices into the text; equal for a plain
    /// caret, which clears the selection), as a keyboard or assistive technology asks.
    SetSelection {
        anchor: usize,
        caret: usize,
    },
}

/// A platform-neutral input event forwarded to an embedded
/// [`viewport`](crate::core::Element::viewport)'s content — a sandboxed browser/content
/// process that renders into the viewport. Pointer positions are in
/// **viewport-local** logical pixels (origin at the viewport's top-left), so the
/// content can route them without knowing where the viewport sits in the window.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ViewportEvent {
    /// Pointer pressed at `local`. `button`: 0 = primary/left, 1 = secondary/
    /// right, 2 = middle.
    PointerDown { local: Point, button: u8 },
    /// Pointer released at `local` (same `button` encoding as [`PointerDown`]).
    ///
    /// [`PointerDown`]: ViewportEvent::PointerDown
    PointerUp { local: Point, button: u8 },
    /// Pointer moved to `local` while over the viewport.
    PointerMove { local: Point },
    /// Wheel scrolled by `delta_y` logical pixels with the pointer at `local`.
    Wheel { local: Point, delta_y: f64 },
    /// Keyboard input delivered while this viewport held input focus (acquired
    /// when the content was last pressed).
    Key(KeyInput),
}

/// Build context threaded through a view closure.
///
/// Carries the active [`Theme`] and accumulates event handlers. Registering a
/// handler returns an id the caller stamps onto an element (see
/// [`Element::on_tap`](crate::core::Element::on_tap) /
/// [`Element::on_key`](crate::core::Element::on_key)).
pub struct Cx<'a, S> {
    theme: &'a Theme,
    /// The theme a [`Cx::themed`] scope put in place of `theme`.
    themed: Option<Theme>,
    /// Text fields' submit and change handlers, by the field's focus id.
    field_hooks: Vec<(FocusId, std::rc::Rc<crate::widgets::FieldHooks<S>>)>,
    focus_events: Vec<(FocusId, bool, SharedFn<S>)>,
    taps: Vec<TapFn<S>>,
    keys: Vec<KeyFn<S>>,
    raw_keys: Vec<RawKeyFn<S>>,
    drags: Vec<DragFn<S>>,
    text_pos: Vec<TextPosFn<S>>,
    contexts: Vec<ContextFn<S>>,
    drops: Vec<DropTarget<S>>,
    drag_sources: Vec<DragSource<S>>,
    pointers: crate::core::PointerHandlers<S>,
    /// The drag-over state of drop targets as of this build (seeded by the
    /// app), and the targets whose view read theirs.
    drop_states: HashMap<DropId, crate::core::dnd::DropState>,
    drop_queried: Vec<DropId>,
    /// Keyed elements' interaction states as of this build (seeded by the
    /// app), and the keys the view read.
    interactions: HashMap<crate::core::ElementKey, crate::core::Interaction>,
    interaction_queried: Vec<crate::core::ElementKey>,
    /// Next scroll-container id to hand out (scroll offsets live in the app, not
    /// here, so we only need a stable per-frame counter).
    next_scroll: u32,
    /// Floating layers (menus/dialogs/…) declared this frame via [`Cx::overlay`].
    overlays: Vec<OverlaySpec>,
    /// Context menus attached this frame with
    /// [`Element::context_menu`](crate::core::Element::context_menu).
    context_menus: Vec<(ContextId, crate::core::menu::Menu<S>)>,
    /// Memoized subtrees and derived values ([`Cx::memo`], [`Cx::derive`]):
    /// the cache from the last build, what this one used, and the last
    /// build's handlers for reused subtrees to take theirs from.
    memo: memo::MemoFrame<S>,
    /// Scroll offsets as of this build (seeded by the app), and the queue
    /// handlers push scroll requests onto.
    scroll_offsets: HashMap<ScrollId, f64>,
    scroll_requests: ScrollRequests,
    /// The containers whose offsets the view read (a memoized subtree kept
    /// counts its own), maybe more than once each: if one of them turns out
    /// to be another container's in this build, the app builds it again.
    scroll_read: std::cell::RefCell<Vec<ScrollId>>,
    /// The viewport sizes of the scroll containers that fill their parent, as
    /// the last frame laid them out (seeded by the app), and the heights
    /// this build assumed for them ([`Cx::fit_scroll_height`]).
    scroll_viewports: HashMap<ScrollId, Size>,
    scroll_fits: Vec<(ScrollId, f64)>,
    /// The widths this build assumed for scroll containers it built only
    /// part of sideways ([`Cx::fit_scroll_width`]).
    scroll_width_fits: Vec<(ScrollId, f64)>,
    /// The running app's handle, for timers and background work.
    handle: AppHandle<S>,
    /// The frame's time on the animation timeline, and whether the view asked
    /// for another frame. See [`Cx::frame_time`] and [`Cx::request_frame`].
    frame: FrameInfo,
    /// The window being built, what is known of it, whether the view read
    /// that, whether it has keyboard focus, and the title the view gave it.
    window: crate::platform::WindowId,
    window_info: crate::platform::WindowInfo,
    window_info_read: bool,
    /// Whether the view read the safe area (and only that, as far as the
    /// window goes, unless `window_info_read`).
    safe_area_read: bool,
    window_focused: bool,
    pointer_locked: bool,
    window_title: Option<String>,
    /// The window's size in logical pixels; zero when unknown.
    window_size: Size,
    /// Whether the view read [`window_size`](Self::window_size).
    window_size_read: std::cell::Cell<bool>,
    /// What Back does while this build is on screen ([`Cx::on_back`]).
    backs: Vec<BackHandler<S>>,
    /// Focus changes asked for ([`Cx::focus`], [`Cx::blur`]) and what Enter
    /// runs in a dialog (see `focus`).
    focus_requests: Vec<FocusRequest>,
    defaults: Vec<DefaultAction<S>>,
    /// What runs after each of this build's handlers (see [`Cx::watch`]).
    watchers: Vec<TapFn<S>>,
    /// This build's number (see [`build_id`](Self::build_id)).
    build: u64,
}

/// Per-build animation bookkeeping for a [`Cx`].
#[derive(Clone, Copy, Debug, Default)]
struct FrameInfo {
    time: std::time::Duration,
    requested: bool,
    redraw_at: Option<std::time::Duration>,
    /// How many times the build asked (a memoized subtree that asks is
    /// never kept).
    requests: u32,
}

impl<'a, S> Cx<'a, S> {
    /// Create a context borrowing `theme`, with a handle not attached to any app.
    pub fn new(theme: &'a Theme) -> Self {
        Self::with_handle(theme, AppHandle::new())
    }

    /// Create a context for the app that `handle` belongs to.
    pub fn with_handle(theme: &'a Theme, handle: AppHandle<S>) -> Self {
        Self {
            handle,
            theme,
            themed: None,
            field_hooks: Vec::new(),
            focus_events: Vec::new(),
            taps: Vec::new(),
            keys: Vec::new(),
            raw_keys: Vec::new(),
            drags: Vec::new(),
            text_pos: Vec::new(),
            contexts: Vec::new(),
            drops: Vec::new(),
            drag_sources: Vec::new(),
            pointers: Default::default(),
            drop_states: HashMap::new(),
            drop_queried: Vec::new(),
            interactions: HashMap::new(),
            interaction_queried: Vec::new(),
            next_scroll: 0,
            overlays: Vec::new(),
            context_menus: Vec::new(),
            memo: Default::default(),
            scroll_offsets: HashMap::new(),
            scroll_requests: ScrollRequests::default(),
            scroll_read: Default::default(),
            scroll_viewports: HashMap::new(),
            scroll_fits: Vec::new(),
            scroll_width_fits: Vec::new(),
            frame: FrameInfo {
                time: crate::platform::frame::elapsed().unwrap_or_default(),
                requested: false,
                redraw_at: None,
                requests: 0,
            },
            window: crate::platform::WindowId::PRIMARY,
            window_info: Default::default(),
            window_info_read: false,
            safe_area_read: false,
            window_focused: true,
            pointer_locked: false,
            window_title: None,
            window_size: Size::new(0.0, 0.0),
            window_size_read: std::cell::Cell::new(false),
            backs: Vec::new(),
            focus_requests: Vec::new(),
            defaults: Vec::new(),
            watchers: Vec::new(),
            build: {
                static BUILDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
                BUILDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            },
        }
    }

    /// Tell the view which window it builds, what is known of it, and
    /// whether it has keyboard focus.
    pub(crate) fn set_window(
        &mut self,
        id: crate::platform::WindowId,
        info: crate::platform::WindowInfo,
        focused: bool,
    ) {
        self.window = id;
        self.window_info = info;
        self.window_focused = focused;
    }

    /// The window this view is being built for: [`WindowId::PRIMARY`]
    /// for the app's first window, or the id
    /// [`App::open_window`](crate::App::open_window) /
    /// [`AppHandle::open_window`] returned. Lets one view function show
    /// different content in different windows. It is the id
    /// [`App::on_close_requested`](crate::App::on_close_requested) and
    /// [`App::on_window_focus`](crate::App::on_window_focus) are given, and
    /// [`AppHandle::close_window`] takes.
    ///
    /// [`WindowId::PRIMARY`]: crate::platform::WindowId::PRIMARY
    pub fn window_id(&self) -> crate::platform::WindowId {
        self.window
    }

    /// Where the window being built is and what state it is in (its size,
    /// position, maximized or fullscreen...). A view that reads it is built
    /// again when it changes.
    pub fn window_info(&mut self) -> crate::platform::WindowInfo {
        self.window_info_read = true;
        self.memo.read_window_info(self.window_info);
        self.window_info
    }

    /// How far in from each edge of the window the system draws over the
    /// app (the status bar, a notch, the home indicator or navigation bar),
    /// in logical pixels: what the view keeps its controls clear of when the
    /// app draws [edge to edge](crate::App::edge_to_edge). Zero otherwise,
    /// and on desktops. A view that reads it is built again when it changes
    /// (the phone turned, say). [`safe_area`](crate::widgets::safe_area)
    /// pads its children by it.
    pub fn safe_area(&mut self) -> crate::geometry::Insets {
        let insets = self.window_info.safe_area;
        self.safe_area_read = true;
        self.memo.read_safe_area(insets);
        insets
    }

    /// How far up from the window's bottom the on-screen keyboard reaches,
    /// in logical pixels: zero while it is hidden, and on desktops. The view
    /// is already laid out above it (the window's root gets the height left
    /// over, and [`safe_area`](Self::safe_area)'s bottom shrinks by it), and
    /// the focused text field is scrolled into view; read it to change the
    /// view while the user types (hide a bottom bar, say). A view that reads
    /// it is built again when it changes.
    pub fn keyboard_inset(&mut self) -> f64 {
        let inset = self.window_info.keyboard_inset;
        self.memo.read_keyboard_inset(inset);
        inset
    }

    /// Whether the view read [`safe_area`](Self::safe_area) this build.
    pub(crate) fn safe_area_read(&self) -> bool {
        self.safe_area_read
    }

    /// Whether the view read [`window_info`](Self::window_info) this build.
    pub(crate) fn window_info_read(&self) -> bool {
        self.window_info_read
    }

    /// Set the title of the window being built, as a function of the state:
    /// the app retitles the window whenever the title a build gives differs
    /// from the last one. A view that never calls this leaves the title to
    /// [`WindowAttributes::title`](crate::platform::WindowAttributes::title)
    /// and [`WindowRequest::Title`](crate::platform::WindowRequest::Title).
    ///
    /// ```no_run
    /// # use stipple::prelude::*;
    /// # struct State { file: String, dirty: bool }
    /// fn view(s: &State, cx: &mut Cx<State>) -> Element {
    ///     cx.set_window_title(format!("{}{} — Editor", s.file, if s.dirty { "*" } else { "" }));
    ///     // ...
    /// #   spacer()
    /// }
    /// ```
    pub fn set_window_title(&mut self, title: impl Into<String>) {
        self.window_title = Some(title.into());
    }

    /// Take the title the view set with [`set_window_title`](Self::set_window_title).
    pub(crate) fn take_window_title(&mut self) -> Option<String> {
        self.window_title.take()
    }

    /// Whether the window being built has keyboard focus (it is the active
    /// window). Draw a hollow caret, or dim the selection, while it hasn't.
    /// `true` until the platform says otherwise, and always on platforms that
    /// don't report focus. The app rebuilds the view when it changes; see
    /// also [`App::on_window_focus`](crate::App::on_window_focus).
    pub fn window_focused(&self) -> bool {
        self.window_focused
    }

    /// Whether the window being built has the pointer locked (see
    /// [`AppHandle::set_pointer_lock`]): show a "click to resume" overlay
    /// while it hasn't. The app rebuilds the view when it changes; see also
    /// [`App::on_pointer_lock`](crate::App::on_pointer_lock).
    pub fn pointer_locked(&self) -> bool {
        self.pointer_locked
    }

    /// Set what [`pointer_locked`](Self::pointer_locked) reports (the app
    /// does this before each build).
    pub(crate) fn set_pointer_locked(&mut self, locked: bool) {
        self.pointer_locked = locked;
    }

    /// The size of the window being built for, in logical pixels: what a
    /// widget that fits itself to the window (a [`tab_bar`] deciding how many
    /// tabs fit) measures against. Zero outside a running app.
    ///
    /// Where Stipple draws the menu bar in the window (Linux, or
    /// [`App::menu_bar_in_window`](crate::App::menu_bar_in_window)) it's the
    /// window's size, the bar included: the view has the bar's height less.
    /// In full screen the bar is put away and the view has the whole window
    /// (see `docs/menus.md`).
    ///
    /// [`tab_bar`]: crate::widgets::tab_bar
    pub fn window_size(&self) -> Size {
        self.window_size_read.set(true);
        self.window_size
    }

    /// Whether the view sized anything from the window: it read
    /// [`window_size`](Self::window_size) or
    /// [`window_info`](Self::window_info). Its layout then follows the
    /// window, so the window takes no size limits from it.
    pub(crate) fn window_size_read(&self) -> bool {
        self.window_size_read.get() || self.window_info_read
    }

    /// Set what [`window_size`](Self::window_size) reports (the app does
    /// this before each build).
    pub(crate) fn set_window_size(&mut self, size: Size) {
        self.window_size = size;
    }

    /// The time of the frame being built, on the app's animation timeline (it
    /// starts when the first frame is built). The same for the whole build, so
    /// every animated widget in a frame agrees. On the web the clock uses
    /// the page's `performance.now()`.
    pub fn frame_time(&self) -> std::time::Duration {
        self.frame.time
    }

    /// Build at `time` on the animation timeline: the frame's, for each
    /// build of it (one built again is built at the first one's time), or
    /// a fixed one in tests that check animations.
    pub(crate) fn set_frame_time(&mut self, time: std::time::Duration) {
        self.frame.time = time;
    }

    /// Ask for another frame at the display's next refresh, to animate. Call it
    /// in every build that still has motion to show; once builds stop asking,
    /// frames stop and an idle app uses no CPU. See `docs/animation.md`.
    pub fn request_frame(&mut self) {
        self.frame.requested = true;
        self.frame.requests += 1;
    }

    /// Ask this window to rebuild once at `time`, on the timeline of
    /// [`Self::frame_time`]. The earliest request in this build wins.
    /// A new build replaces the previous requests, so keep asking until
    /// the view no longer needs the frame. A time already reached asks
    /// for the next display refresh.
    ///
    /// For example, to update an elapsed-seconds label without drawing
    /// on every refresh:
    ///
    /// ```
    /// use std::time::Duration;
    /// use stipple::prelude::*;
    /// let app = App::new((), |_, cx: &mut Cx<()>| {
    ///     let seconds = cx.frame_time().as_secs();
    ///     cx.request_frame_at(Duration::from_secs(seconds + 1));
    ///     label(cx, format!("{seconds} s"))
    /// });
    /// ```
    pub fn request_frame_at(&mut self, time: std::time::Duration) {
        if time <= self.frame.time {
            self.request_frame();
            return;
        }
        self.frame.requests += 1;
        self.frame.redraw_at = Some(self.frame.redraw_at.map_or(time, |t| t.min(time)));
    }

    /// Like [`Self::request_frame_at`], relative to this frame's time.
    /// A zero delay requests the next refresh. Use [`AppHandle::after`]
    /// for work that changes app state even when the view goes away.
    pub fn request_frame_after(&mut self, delay: std::time::Duration) {
        self.request_frame_at(self.frame.time.saturating_add(delay));
    }

    pub(crate) fn frame_deadline(&self) -> Option<crate::platform::time::Instant> {
        self.frame
            .redraw_at
            .and_then(crate::platform::frame::instant_at)
    }

    /// Whether motion is reduced: the OS asks for it, or the app said so with
    /// [`anim::set_reduced_motion`](crate::anim::set_reduced_motion). Snap or
    /// cross-fade instead of moving things; durations scaled with
    /// [`anim::motion_duration`](crate::anim::motion_duration) are already
    /// zero.
    pub fn reduced_motion(&self) -> bool {
        let reduced = crate::anim::reduced_motion();
        self.memo.read_reduced_motion(reduced);
        reduced
    }

    /// Whether this build called [`request_frame`](Self::request_frame).
    pub(crate) fn frame_requested(&self) -> bool {
        self.frame.requested
    }

    /// A number no other build has had (of any window), rising from one
    /// build to the next: what state kept across builds (an
    /// [`ImageLoader`](crate::widgets::ImageLoader)'s queue) tells builds
    /// apart by, the frame time being the same for a frame built twice and
    /// zero where nothing animates.
    pub(crate) fn build_id(&self) -> u64 {
        self.build
    }

    /// The window's scale factor as last known, without the view being built
    /// again when it changes (as reading [`window_info`](Self::window_info)
    /// would): a hint for how many pixels a picture needs.
    pub(crate) fn scale_hint(&self) -> f64 {
        self.window_info.scale.get()
    }

    /// A handle to the running app, to change its state from a timer or another
    /// thread. Clone it into a handler to start background work from there.
    pub fn handle(&self) -> AppHandle<S> {
        self.handle.clone()
    }

    /// The active theme: the app's, or the one a [`themed`](Cx::themed)
    /// scope put in its place. Widgets read their colors and metrics from it.
    pub fn theme(&self) -> &Theme {
        self.themed.as_ref().unwrap_or(self.theme)
    }

    /// Build part of the view under another theme: widgets made with the `cx`
    /// that `build` is given read `theme`, and the app's theme is back once it
    /// returns. For previews and theme galleries, which show one card under
    /// several themes side by side.
    ///
    /// ```
    /// use stipple::prelude::*;
    /// fn view(_: &(), cx: &mut Cx<()>) -> Element {
    ///     row(vec![
    ///         cx.themed(Theme::light(), |cx| panel(cx).children(vec![label(cx, "Light")])),
    ///         cx.themed(Theme::dark(), |cx| panel(cx).children(vec![label(cx, "Dark")])),
    ///     ])
    /// }
    /// # let theme = Theme::light();
    /// # let _ = view(&(), &mut Cx::new(&theme));
    /// ```
    pub fn themed<R>(&mut self, theme: Theme, build: impl FnOnce(&mut Self) -> R) -> R {
        let outer = self.themed.replace(theme);
        let result = build(self);
        self.themed = outer;
        result
    }

    /// The submit and change handlers of the text field focused as `id`.
    pub(crate) fn field_hooks(
        &self,
        id: FocusId,
    ) -> Option<std::rc::Rc<crate::widgets::FieldHooks<S>>> {
        self.field_hooks
            .iter()
            .rev()
            .find(|(f, _)| *f == id)
            .map(|(_, h)| h.clone())
    }

    /// Note the submit and change handlers of the text field focused as `id`.
    pub(crate) fn set_field_hooks(
        &mut self,
        id: FocusId,
        hooks: std::rc::Rc<crate::widgets::FieldHooks<S>>,
    ) {
        self.field_hooks.push((id, hooks));
    }

    /// Register a pointer-tap handler, returning its [`ActionId`].
    pub fn register(&mut self, handler: impl FnMut(&mut S) + 'static) -> ActionId {
        let id = ActionId(self.taps.len() as u32);
        self.taps.push(Box::new(handler));
        id
    }

    /// Register a keyboard handler for a focusable element, returning its
    /// [`FocusId`].
    pub fn register_key(&mut self, handler: impl FnMut(&mut S, &KeyInput) + 'static) -> FocusId {
        let id = FocusId(self.keys.len() as u32);
        self.keys.push(Box::new(handler));
        id
    }

    /// Register a raw key handler (see
    /// [`Element::on_raw_key`](crate::core::Element::on_raw_key)), returning
    /// its [`RawKeyId`](crate::core::keys::RawKeyId).
    pub fn register_raw_key(
        &mut self,
        handler: impl FnMut(&mut S, &crate::platform::KeyEvent) -> crate::core::keys::Handled + 'static,
    ) -> crate::core::keys::RawKeyId {
        let id = crate::core::keys::RawKeyId(self.raw_keys.len() as u32);
        self.raw_keys.push(Box::new(handler));
        id
    }

    /// Register a drag handler, returning its [`DragId`]. The handler receives
    /// the pointer's fractional x position (0..=1) across the element.
    pub fn register_drag(&mut self, mut handler: impl FnMut(&mut S, f64) + 'static) -> DragId {
        self.register_drag_motion(move |s, m| handler(s, m.fraction_x()))
    }

    /// Register a drag handler that receives the full [`DragMotion`], returning
    /// its [`DragId`].
    pub fn register_drag_motion(
        &mut self,
        handler: impl FnMut(&mut S, &DragMotion) + 'static,
    ) -> DragId {
        let id = DragId(self.drags.len() as u32);
        self.drags.push(Box::new(handler));
        id
    }

    /// Register a text-pointer handler, returning its [`TextPosId`]. The handler
    /// receives a resolved byte index into the element's text and an `extend`
    /// flag (`false` = place caret, `true` = extend selection).
    pub fn register_text_pos(
        &mut self,
        mut handler: impl FnMut(&mut S, usize, bool) + 'static,
    ) -> TextPosId {
        self.register_text_hit(move |s, hit, extend| handler(s, hit.index, extend))
    }

    /// Register a text-pointer handler receiving the whole [`TextHit`] (the
    /// index, the pointer in the text's box, the box's width and where its
    /// images are), returning its [`TextPosId`].
    pub fn register_text_hit(
        &mut self,
        handler: impl FnMut(&mut S, &TextHit, bool) + 'static,
    ) -> TextPosId {
        let id = TextPosId(self.text_pos.len() as u32);
        self.text_pos.push(Box::new(handler));
        id
    }

    /// Register a secondary-click (context) handler, returning its
    /// [`ContextId`]. The handler receives the right-click position in logical
    /// pixels — typically used to open a context menu there via [`Cx::overlay`].
    pub fn register_context(&mut self, handler: impl FnMut(&mut S, Point) + 'static) -> ContextId {
        let id = ContextId(self.contexts.len() as u32);
        self.contexts.push(Box::new(handler));
        id
    }

    /// Register a drop target accepting the kinds in `accepts`, returning its
    /// [`DropId`]. `handler` receives the dropped data and the drop position
    /// in logical pixels. Prefer [`Element::on_drop`](crate::core::Element::on_drop).
    pub fn register_drop(
        &mut self,
        accepts: DragOffer,
        handler: impl FnMut(&mut S, &DropData, Point) + 'static,
    ) -> DropId {
        let id = DropId(self.drops.len() as u32);
        self.drops.push(DropTarget {
            accepts,
            on_drop: Box::new(handler),
            on_hover: None,
        });
        id
    }

    /// Tell drop target `id` when an acceptable drag starts (`true`) and stops
    /// (`false`) hovering it, replacing any earlier hover handler. Prefer
    /// [`Element::on_drop_hover`](crate::core::Element::on_drop_hover).
    pub fn set_drop_hover(&mut self, id: DropId, handler: impl FnMut(&mut S, bool) + 'static) {
        if let Some(target) = self.drops.get_mut(id.0 as usize) {
            target.on_hover = Some(Box::new(handler));
        }
    }

    /// What a drag is doing to drop target `id` in this frame: whether it is
    /// over it, whether the target accepts it, the pointer within it, and an
    /// eased `level` to animate with. Register the target first (its id is
    /// stable across builds as long as the view registers drop targets in the
    /// same order), read its state, build the element from it and stamp the
    /// id with [`Element::drop_target`](crate::core::Element::drop_target).
    /// The app then leaves the drawing of the drag-over look to the view (it
    /// paints its own highlight only on targets whose state isn't read), and
    /// rebuilds on every change. See `docs/drag-and-drop.md`.
    ///
    /// ```
    /// use stipple::prelude::*;
    /// struct St { dropped: usize }
    /// fn view(_: &St, cx: &mut Cx<St>) -> Element {
    ///     let theme = *cx.theme();
    ///     let zone = cx.register_drop(DragOffer::FILES, |s, _, _| s.dropped += 1);
    ///     let drag = cx.drop_state(zone);
    ///     let grow = 8.0 * drag.level;
    ///     label(cx, "Drop here")
    ///         .padding(Insets::uniform(16.0 + grow))
    ///         .drop_target(zone)
    /// }
    /// # let theme = Theme::light();
    /// # let mut cx = Cx::new(&theme);
    /// # let _ = view(&St { dropped: 0 }, &mut cx);
    /// ```
    pub fn drop_state(&mut self, id: DropId) -> crate::core::dnd::DropState {
        if !self.drop_queried.contains(&id) {
            self.drop_queried.push(id);
        }
        let state = self.drop_states.get(&id).copied().unwrap_or_default();
        self.memo.read_drop(id, state);
        state
    }

    /// Seed this frame's drop-target states (the app does this before each
    /// build).
    pub(crate) fn set_drop_states(&mut self, states: HashMap<DropId, crate::core::dnd::DropState>) {
        self.drop_states = states;
    }

    /// The drop targets whose state the view read this build. Call before
    /// [`into_handlers`](Cx::into_handlers).
    pub(crate) fn take_drop_queried(&mut self) -> Vec<DropId> {
        std::mem::take(&mut self.drop_queried)
    }

    /// The interaction states of the element keyed `key` (see
    /// [`Element::key`](crate::core::Element::key)) as of this frame: whether
    /// it is hovered, pressed, focused (and focus-visible), dragged, or
    /// dragged over (accepted or refused). They come from where the element
    /// was in the frame on screen, so build it with the same key each time.
    /// The app rebuilds when any of them changes for an element whose states
    /// the view read. `DISABLED` and `SELECTED` are the view's own to set and
    /// aren't reported here. See `docs/animation.md`.
    ///
    /// ```
    /// use stipple::prelude::*;
    /// fn view(_: &(), cx: &mut Cx<()>) -> Element {
    ///     let theme = *cx.theme();
    ///     let states = cx.interaction("card");
    ///     let text = if states.pressed() { "Let go to open" } else { "Open" };
    ///     label(cx, text).key("card").on_tap(cx, |_| {})
    /// }
    /// # let theme = Theme::light();
    /// # let mut cx = Cx::new(&theme);
    /// # let _ = view(&(), &mut cx);
    /// ```
    pub fn interaction(&mut self, key: impl std::hash::Hash) -> crate::core::Interaction {
        let key = crate::core::ElementKey::new(key);
        if !self.interaction_queried.contains(&key) {
            self.interaction_queried.push(key);
        }
        let states = self.interactions.get(&key).copied().unwrap_or_default();
        self.memo.read_interaction(key, states);
        states
    }

    /// Seed this frame's interaction states (the app does this before each
    /// build).
    pub(crate) fn set_interactions(
        &mut self,
        states: HashMap<crate::core::ElementKey, crate::core::Interaction>,
    ) {
        self.interactions = states;
    }

    /// The keys whose states the view read this build, with those states.
    pub(crate) fn take_interaction_queried(
        &mut self,
    ) -> Vec<(crate::core::ElementKey, crate::core::Interaction)> {
        let keys = std::mem::take(&mut self.interaction_queried);
        keys.into_iter()
            .map(|k| (k, self.interactions.get(&k).copied().unwrap_or_default()))
            .collect()
    }

    /// Register a drag source, returning its [`DragSourceId`]. `handler` runs
    /// when a press on the element moves far enough to start a drag, and
    /// returns its payload (`None` declines). Prefer
    /// [`Element::drag_source`](crate::core::Element::drag_source).
    pub fn register_drag_source(
        &mut self,
        handler: impl FnMut(&mut S) -> Option<DropData> + 'static,
    ) -> DragSourceId {
        let id = DragSourceId(self.drag_sources.len() as u32);
        self.drag_sources.push(DragSource {
            payload: Box::new(handler),
            outside: None,
        });
        id
    }

    /// Set what drag source `id` does when its in-app drag is released
    /// outside every window of the app: `handler` gets the payload and the
    /// point on the desktop (logical pixels; `None` where the system doesn't
    /// tell where windows are, as on Wayland). Prefer
    /// [`Element::on_drop_outside`](crate::core::Element::on_drop_outside).
    pub fn set_drop_outside(
        &mut self,
        id: DragSourceId,
        handler: impl FnMut(&mut S, &DropData, Option<Point>) + 'static,
    ) {
        if let Some(source) = self.drag_sources.get_mut(id.0 as usize) {
            source.outside = Some(Box::new(handler));
        }
    }

    /// Register a pointer handler on `id` (an element's existing
    /// [`PointerId`](crate::core::PointerId), or `None` for a new one),
    /// returning the id. Prefer
    /// [`Element::on_pointer`](crate::core::Element::on_pointer).
    pub fn register_pointer(
        &mut self,
        id: Option<crate::core::PointerId>,
        handler: impl FnMut(&crate::core::PointerEvent, &mut S) + 'static,
    ) -> crate::core::PointerId {
        self.pointers.set_pointer(id, handler)
    }

    /// Have the element with pointer handler `id` take a downward touch drag
    /// that starts on a vertical scroll container inside it while that is
    /// scrolled to its top (a bottom sheet dragged down by its content).
    pub(crate) fn pull_down(&mut self, id: crate::core::PointerId) {
        self.pointers.set_pull(id);
    }

    /// Have the wheel handler of `id` take only sideways scrolls, leaving
    /// vertical ones to the scroll container around it (a list row a
    /// trackpad swipes).
    pub(crate) fn wheel_sideways(&mut self, id: crate::core::PointerId) {
        self.pointers.set_sideways(id);
    }

    /// Register a wheel handler on `id` (or a new id), returning the id.
    /// Prefer [`Element::on_wheel`](crate::core::Element::on_wheel).
    pub fn register_wheel(
        &mut self,
        id: Option<crate::core::PointerId>,
        handler: impl FnMut(&crate::core::WheelEvent, &mut S) + 'static,
    ) -> crate::core::PointerId {
        self.pointers.set_wheel(id, handler)
    }

    /// Register a pinch handler on `id` (or a new id), returning the id.
    /// Prefer [`Element::on_pinch`](crate::core::Element::on_pinch).
    pub fn register_pinch(
        &mut self,
        id: Option<crate::core::PointerId>,
        handler: impl FnMut(&crate::core::PinchEvent, &mut S) + 'static,
    ) -> crate::core::PointerId {
        self.pointers.set_pinch(id, handler)
    }

    /// Register `menu` as the context menu of an element, returning the
    /// [`ContextId`] to stamp on it. The app opens it on a right-click (or the
    /// Menu key) over the element. Prefer
    /// [`Element::context_menu`](crate::core::Element::context_menu).
    pub fn register_context_menu(&mut self, menu: crate::core::menu::Menu<S>) -> ContextId {
        let id = self.register_context(|_, _| {});
        self.context_menus.push((id, menu));
        id
    }

    /// Take the context menus registered this frame (the app keeps the one
    /// that is open). Call before [`into_handlers`](Cx::into_handlers).
    pub(crate) fn take_context_menus(&mut self) -> Vec<(ContextId, crate::core::menu::Menu<S>)> {
        std::mem::take(&mut self.context_menus)
    }

    /// Register a scroll container, returning a stable [`ScrollId`]. The app
    /// keeps the scroll offset for this id and re-applies it each frame; there is
    /// no handler closure (scrolling adjusts the offset directly).
    pub fn register_scroll(&mut self) -> ScrollId {
        let id = ScrollId(self.next_scroll);
        self.next_scroll += 1;
        id
    }

    /// Register a scroll container under a key of the app's choosing, so it
    /// keeps its scroll position whatever other containers the view builds
    /// before it (a page of a [`page_stack`](crate::widgets::page_stack)
    /// that shows a scroll only some of the time shifts the ids
    /// [`register_scroll`](Self::register_scroll) hands out after it, and
    /// their offsets with them). Two containers built with the same key in
    /// one frame share an offset.
    ///
    /// ```
    /// use stipple::prelude::*;
    /// let theme = Theme::light();
    /// let mut cx = Cx::<()>::new(&theme);
    /// let id = cx.register_scroll_keyed("history");
    /// assert_eq!(id, cx.register_scroll_keyed("history"));
    /// let list = Element::stack(Axis::Vertical, Vec::new()).scrollable(id);
    /// # let _ = list;
    /// ```
    pub fn register_scroll_keyed(&mut self, key: impl std::hash::Hash) -> ScrollId {
        use std::hash::Hasher;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut h);
        // Positional ids count up from zero; keyed ones live in the top half.
        ScrollId((h.finish() as u32) | 0x8000_0000)
    }

    /// The height to build scroll container `id`'s visible content for, when
    /// nothing fixes its height (it fills its parent, as
    /// [`widgets::scroll`](crate::widgets::scroll) does): its height in the
    /// last frame, or the window's before it was ever laid out. If the
    /// layout gives it another height, the app builds the frame again.
    pub(crate) fn fit_scroll_height(&mut self, id: ScrollId) -> f64 {
        let h = match self.scroll_viewports.get(&id) {
            Some(size) => size.height,
            None if self.window_size.height > 0.0 => self.window_size.height,
            None => 240.0,
        };
        self.scroll_fits.push((id, h));
        h
    }

    /// The width to build scroll container `id`'s visible content for,
    /// sideways (a wide table builds only the columns in view): its width
    /// in the last frame, or the window's before it was ever laid out. If
    /// the layout gives it another width, the app builds the frame again.
    pub(crate) fn fit_scroll_width(&mut self, id: ScrollId) -> f64 {
        let w = match self.last_scroll_viewport(id) {
            Some(size) => size.width,
            None if self.window_size.width > 0.0 => self.window_size.width,
            None => 320.0,
        };
        self.scroll_width_fits.push((id, w));
        w
    }

    /// The widths this build assumed for the containers that
    /// [`fit_scroll_width`](Self::fit_scroll_width) asked about.
    pub(crate) fn take_scroll_width_fits(&mut self) -> Vec<(ScrollId, f64)> {
        std::mem::take(&mut self.scroll_width_fits)
    }

    /// The size scroll container `id` was laid out at in the last frame, if
    /// it was asked about then too (asking keeps it known for the next
    /// frame; nothing is built again when this one's differs).
    pub(crate) fn last_scroll_viewport(&mut self, id: ScrollId) -> Option<Size> {
        // A NaN guess never differs from the laid-out height, so it asks
        // for the size without asking for a rebuild.
        self.scroll_fits.push((id, f64::NAN));
        self.scroll_viewports.get(&id).copied()
    }

    /// Seed the viewport sizes of last frame's scroll containers that
    /// [`fit_scroll_height`](Self::fit_scroll_height) asks about.
    pub(crate) fn set_scroll_viewports(&mut self, viewports: HashMap<ScrollId, Size>) {
        self.scroll_viewports = viewports;
    }

    /// The heights this build assumed for the containers that fill their
    /// parent.
    pub(crate) fn take_scroll_fits(&mut self) -> Vec<(ScrollId, f64)> {
        std::mem::take(&mut self.scroll_fits)
    }

    /// The current offset of scroll container `id` (logical pixels from the
    /// top; 0 if it hasn't scrolled). Not yet clamped to the content, so a
    /// widget that depends on it clamps it itself. A widget that builds only
    /// what is visible (see [`virtual_list`](crate::widgets::virtual_list))
    /// reads it right after [`register_scroll`](Cx::register_scroll).
    pub fn scroll_offset(&self, id: ScrollId) -> f64 {
        let offset = self.raw_scroll_offset(id);
        self.memo.read_scroll(id, offset);
        self.scroll_read.borrow_mut().push(id);
        offset
    }

    /// The scroll containers whose offsets the view read this build (see
    /// [`scroll_offset`](Self::scroll_offset)), maybe more than once each.
    pub(crate) fn take_scroll_read(&mut self) -> Vec<ScrollId> {
        std::mem::take(self.scroll_read.get_mut())
    }

    /// [`scroll_offset`](Self::scroll_offset), not counted as read.
    fn raw_scroll_offset(&self, id: ScrollId) -> f64 {
        self.scroll_offsets
            .get(&id)
            .copied()
            .unwrap_or(0.0)
            .max(0.0)
    }

    /// A handle for handlers to move scroll containers (see [`ScrollRequests`]).
    pub fn scroll_requests(&self) -> ScrollRequests {
        self.scroll_requests.clone()
    }

    /// Seed this frame's scroll offsets and the request queue (the app does
    /// this before each build).
    pub(crate) fn set_scroll_state(
        &mut self,
        offsets: HashMap<ScrollId, f64>,
        requests: ScrollRequests,
    ) {
        self.scroll_offsets = offsets;
        self.scroll_requests = requests;
    }

    /// Declare a floating overlay layer (menu/popover/tooltip/dialog) drawn above
    /// the main tree this frame. Build `spec.content` with this same `Cx` first
    /// so its handlers register normally.
    pub fn overlay(&mut self, spec: OverlaySpec) {
        self.overlays.push(spec);
    }

    /// Take the overlays declared this frame (the app lays them out + paints them
    /// on top). Call before [`into_handlers`](Cx::into_handlers).
    pub(crate) fn take_overlays(&mut self) -> Vec<OverlaySpec> {
        // A widget declares its popup as it is built. Its containing
        // dialog may therefore be registered *after* the popup. Lay out
        // owners first so their children paint and hit-test above them.
        let mut layers = std::mem::take(&mut self.overlays);
        for i in 0..layers.len().saturating_sub(1) {
            let pending = &mut layers[i..];
            let Some(next) = pending.iter().position(|layer| {
                !pending
                    .iter()
                    .any(|owner| layer.anchor.targets(&owner.content))
            }) else {
                // Cyclic anchors cannot all be placed. Keep declaration order.
                break;
            };
            pending[..=next].rotate_right(1);
        }
        layers
    }

    /// The overlays declared so far this frame, in order.
    pub(crate) fn overlays(&self) -> &[OverlaySpec] {
        &self.overlays
    }

    /// Run `watcher` after each handler of this build runs (a tap, a key, a
    /// drag, a pointer event, Back), until the next build: how a widget
    /// hears its state changed by the app's handlers as well as its own
    /// (a nav stack's `on_change`). It should check that something changed,
    /// and remember what it saw.
    pub(crate) fn watch(&mut self, watcher: impl FnMut(&mut S) + 'static) {
        self.watchers.push(Box::new(watcher));
    }

    /// Consume the context, yielding the accumulated [`Handlers`] table.
    pub fn into_handlers(self) -> Handlers<S> {
        Handlers {
            watchers: self.watchers,
            focus_events: self.focus_events,
            taps: self.taps,
            keys: self.keys,
            raw_keys: self.raw_keys,
            drags: self.drags,
            text_pos: self.text_pos,
            contexts: self.contexts,
            drops: self.drops,
            drag_sources: self.drag_sources,
            pointers: self.pointers,
        }
    }
}

/// Driving animations from a build: sample at the frame time, and ask for the
/// next frame only while something still moves.
impl<S> Cx<'_, S> {
    /// The value of `anim` at this frame, asking for another frame while it's
    /// still moving. See `docs/animation.md`.
    pub fn animate<T: crate::anim::Animatable>(&mut self, anim: &crate::anim::Animated<T>) -> T {
        let now = self.frame_time();
        if anim.is_animating(now) {
            self.request_frame();
        }
        anim.value(now)
    }

    /// Sample `anim`, started at `started` on the frame timeline (a
    /// `frame_time()` or `anim::now()` taken when it began), asking for
    /// another frame until it finishes.
    pub fn play<A: crate::anim::Animation>(
        &mut self,
        anim: &A,
        started: std::time::Duration,
    ) -> A::Value {
        let t = self.frame_time().as_secs_f64() - started.as_secs_f64();
        if !anim.is_finished(t) {
            self.request_frame();
        }
        anim.sample(t)
    }
}

impl<S> core::fmt::Debug for Cx<'_, S> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Cx")
            .field("taps", &self.taps.len())
            .field("keys", &self.keys.len())
            .field("drags", &self.drags.len())
            .finish_non_exhaustive()
    }
}

/// The handler tables produced by building a frame. Dispatch resolves an
/// [`ActionId`] (from [`hit_test`]) to its handler and invokes it against the
/// app state.
pub struct Handlers<S> {
    focus_events: Vec<(FocusId, bool, SharedFn<S>)>,
    taps: Vec<TapFn<S>>,
    keys: Vec<KeyFn<S>>,
    raw_keys: Vec<RawKeyFn<S>>,
    drags: Vec<DragFn<S>>,
    text_pos: Vec<TextPosFn<S>>,
    contexts: Vec<ContextFn<S>>,
    drops: Vec<DropTarget<S>>,
    drag_sources: Vec<DragSource<S>>,
    pointers: crate::core::PointerHandlers<S>,
    watchers: Vec<TapFn<S>>,
}

impl<S> Handlers<S> {
    /// Run the watchers (see [`Cx::watch`]): a handler just ran.
    pub(crate) fn settle(&mut self, state: &mut S) {
        for watcher in &mut self.watchers {
            watcher(state);
        }
    }

    /// Invoke the tap handler for `id`. Returns `true` if one existed and ran.
    pub fn dispatch(&mut self, id: ActionId, state: &mut S) -> bool {
        if let Some(handler) = self.taps.get_mut(id.0 as usize) {
            handler(state);
            self.settle(state);
            true
        } else {
            false
        }
    }

    /// Invoke the key handler for focused element `id` with `input`. Returns
    /// `true` if one existed and ran.
    pub(crate) fn dispatch_key(&mut self, id: FocusId, input: &KeyInput, state: &mut S) -> bool {
        if let Some(handler) = self.keys.get_mut(id.0 as usize) {
            handler(state, input);
            self.settle(state);
            true
        } else {
            false
        }
    }

    /// Invoke raw key handler `id` with `event`. `None` if there is no such
    /// handler.
    pub(crate) fn dispatch_raw_key(
        &mut self,
        id: crate::core::keys::RawKeyId,
        event: &crate::platform::KeyEvent,
        state: &mut S,
    ) -> Option<crate::core::keys::Handled> {
        let handler = self.raw_keys.get_mut(id.0 as usize)?;
        let handled = handler(state, event);
        self.settle(state);
        Some(handled)
    }

    /// Invoke the drag handler for `id` with `motion`. Returns `true` if one
    /// existed and ran.
    pub(crate) fn dispatch_drag_motion(
        &mut self,
        id: DragId,
        motion: &DragMotion,
        state: &mut S,
    ) -> bool {
        if let Some(handler) = self.drags.get_mut(id.0 as usize) {
            handler(state, motion);
            self.settle(state);
            true
        } else {
            false
        }
    }

    /// Invoke the text-pointer handler for `id` with a resolved byte `index` and
    /// the `extend` flag (and no more of a [`TextHit`]: a touch handle moving
    /// the caret). Returns `true` if one existed and ran.
    pub(crate) fn dispatch_text_pos(
        &mut self,
        id: TextPosId,
        index: usize,
        extend: bool,
        state: &mut S,
    ) -> bool {
        let hit = TextHit::new(index, Point::new(0.0, 0.0), 0.0);
        self.dispatch_text_hit(id, &hit, extend, state)
    }

    /// Invoke the text-pointer handler for `id` with a whole [`TextHit`]
    /// and the `extend` flag. Returns `true` if one existed and ran.
    pub(crate) fn dispatch_text_hit(
        &mut self,
        id: TextPosId,
        hit: &TextHit,
        extend: bool,
        state: &mut S,
    ) -> bool {
        if let Some(handler) = self.text_pos.get_mut(id.0 as usize) {
            handler(state, hit, extend);
            self.settle(state);
            true
        } else {
            false
        }
    }

    /// Invoke the context (secondary-click) handler for `id` with the click
    /// `pos`. Returns `true` if one existed and ran.
    pub(crate) fn dispatch_context(&mut self, id: ContextId, pos: Point, state: &mut S) -> bool {
        if let Some(handler) = self.contexts.get_mut(id.0 as usize) {
            handler(state, pos);
            self.settle(state);
            true
        } else {
            false
        }
    }

    /// Whether drop target `id` exists and accepts something `offer` carries.
    pub(crate) fn drop_accepts(&self, id: DropId, offer: DragOffer) -> bool {
        self.drops
            .get(id.0 as usize)
            .is_some_and(|t| t.accepts.accepts(offer))
    }

    /// Invoke drop target `id`'s drop handler. Returns `true` if it ran.
    pub(crate) fn dispatch_drop(
        &mut self,
        id: DropId,
        data: &DropData,
        pos: Point,
        state: &mut S,
    ) -> bool {
        match self.drops.get_mut(id.0 as usize) {
            Some(target) => {
                (target.on_drop)(state, data, pos);
                self.settle(state);
                true
            }
            None => false,
        }
    }

    /// Tell drop target `id` a drag started (`true`) or stopped (`false`)
    /// hovering it. Returns `true` if it has a hover handler, which ran.
    pub(crate) fn dispatch_drop_hover(
        &mut self,
        id: DropId,
        hovering: bool,
        state: &mut S,
    ) -> bool {
        match self
            .drops
            .get_mut(id.0 as usize)
            .and_then(|t| t.on_hover.as_mut())
        {
            Some(handler) => {
                handler(state, hovering);
                true
            }
            None => false,
        }
    }

    /// Ask drag source `id` for its payload. `None` if it declined or doesn't
    /// exist.
    pub(crate) fn dispatch_drag_source(
        &mut self,
        id: DragSourceId,
        state: &mut S,
    ) -> Option<DropData> {
        (self.drag_sources.get_mut(id.0 as usize)?.payload)(state)
    }

    /// Whether drag source `id` has a drop-outside handler.
    pub(crate) fn drops_outside(&self, id: DragSourceId) -> bool {
        self.drag_sources
            .get(id.0 as usize)
            .is_some_and(|s| s.outside.is_some())
    }

    /// Tell drag source `id` its drag (carrying `data`) was released outside
    /// the app's windows, at `screen`. Returns whether it has a handler.
    pub(crate) fn dispatch_drop_outside(
        &mut self,
        id: DragSourceId,
        data: &DropData,
        screen: Option<Point>,
        state: &mut S,
    ) -> bool {
        match self
            .drag_sources
            .get_mut(id.0 as usize)
            .and_then(|s| s.outside.as_mut())
        {
            Some(f) => {
                f(state, data, screen);
                true
            }
            None => false,
        }
    }

    /// The pointer and wheel handlers.
    pub(crate) fn pointers(&mut self) -> &mut crate::core::PointerHandlers<S> {
        &mut self.pointers
    }

    pub(crate) fn pointers_ref(&self) -> &crate::core::PointerHandlers<S> {
        &self.pointers
    }

    /// Total number of registered handlers (taps + keys + drags + text-pointer
    /// + context + pointer).
    pub fn len(&self) -> usize {
        self.taps.len()
            + self.keys.len()
            + self.drags.len()
            + self.text_pos.len()
            + self.contexts.len()
            + self.pointers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl<S> Default for Handlers<S> {
    fn default() -> Self {
        Self {
            focus_events: Vec::new(),
            taps: Vec::new(),
            keys: Vec::new(),
            raw_keys: Vec::new(),
            drags: Vec::new(),
            text_pos: Vec::new(),
            contexts: Vec::new(),
            drops: Vec::new(),
            drag_sources: Vec::new(),
            pointers: Default::default(),
            watchers: Vec::new(),
        }
    }
}

impl<S> core::fmt::Debug for Handlers<S> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Handlers")
            .field("taps", &self.taps.len())
            .field("keys", &self.keys.len())
            .field("drags", &self.drags.len())
            .field("text_pos", &self.text_pos.len())
            .finish()
    }
}

/// How far a text node's lines run past their box (see
/// [`NodeContent::Text`]); small, as the variant is already the largest.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct TextOverflow {
    /// Past each side (a too-long line may be centered or right-aligned).
    pub(crate) across: f32,
    /// Past the bottom (more lines than its height holds).
    pub(crate) below: f32,
}

/// Paintable leaf content carried by a [`LayoutNode`] beyond its decoration.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum NodeContent {
    /// Decoration only (the common case).
    #[default]
    None,
    /// Text, painted from the origin of the node's bounds less `padding`
    /// (right-to-left paragraphs against that box's right edge); see
    /// [`LayoutNode::text_rect`].
    Text {
        text: String,
        size: f64,
        color: Color,
        direction: crate::render::TextDirection,
        /// A byte range drawn underlined (see [`Element::underline`]).
        ///
        /// [`Element::underline`]: crate::core::Element::underline
        underline: Option<(usize, usize)>,
        /// Font, weight, slant and decoration lines.
        style: crate::core::TextStyle,
        /// The element's padding (mirrored, right to left): the text sits
        /// inside it, as an image does.
        padding: crate::geometry::Insets,
        /// How far its lines run past the box they're laid out in, when
        /// they don't fit: drawn there too, so damaged there too.
        overflow: TextOverflow,
    },
    /// An embedded-content viewport: the node's bounds reserve an area the
    /// compositor fills with externally-rendered pixels for this
    /// [`ViewportId`]. Painted via
    /// [`Scene::fill_viewport`](crate::render::Scene::fill_viewport).
    Viewport(ViewportId),
    /// An image placed per `fit` in the node's bounds less `padding`. Compares
    /// by image identity, so swapping the image damages the node.
    Image {
        source: crate::render::ImageSource,
        region: Option<Rect>,
        fit: crate::render::ImageFit,
        padding: crate::geometry::Insets,
    },
    /// A custom-paint canvas: the node's bounds are painted by `paint` (see
    /// [`Element::canvas`](crate::core::Element::canvas)). Compares by id and
    /// revision only, so it is damaged by invalidation, not by a rebuild.
    Canvas {
        id: crate::core::CanvasId,
        paint: crate::core::CanvasPainter,
        revision: u64,
    },
}

/// A laid-out, retained node: absolute bounds, paint decoration, optional text
/// content, the optional tap/focus handles it routes to, and laid-out children.
/// Produced by [`layout`](crate::core::layout) and consumed by paint, [`hit_test`],
/// and the focus queries.
#[derive(Clone, Debug)]
pub struct LayoutNode {
    pub(crate) bounds: Rect,
    pub(crate) decoration: BoxStyle,
    /// The element's [background image](crate::core::Element::background_image).
    pub(crate) background: Option<Box<crate::render::BackgroundImage>>,
    pub(crate) content: NodeContent,
    pub(crate) action: Option<ActionId>,
    pub(crate) focus: Option<FocusId>,
    pub(crate) drag: Option<DragId>,
    /// Secondary-click (context) handle: this element opens a context menu on
    /// right-click.
    pub(crate) context: Option<ContextId>,
    /// Drop-target handle: drags from other apps (and in-app drags) can be
    /// dropped here.
    pub(crate) drop: Option<DropId>,
    /// Drag-source handle: a press-and-move here starts an in-app drag.
    pub(crate) drag_source: Option<DragSourceId>,
    /// Pointer and wheel handle: raw pointer events and wheel scrolls over
    /// this node go to its handlers (see `Element::on_pointer`).
    pub(crate) pointer: Option<crate::core::PointerId>,
    /// Caret byte index for an editable text leaf (drawn by the focus overlay).
    pub(crate) caret: Option<usize>,
    /// Selected byte range `[start, end)` for an editable text leaf (the focus
    /// overlay highlights it).
    pub(crate) selection: Option<(usize, usize)>,
    /// Byte range of input-method composition (preedit) text inside an editable
    /// text leaf (the focus overlay underlines it).
    pub(crate) preedit: Option<(usize, usize)>,
    /// The element's keyboard settings (raw key handler, Tab, IME, Option as
    /// Meta), copied from [`Element::keyboard`](crate::core::Element::keyboard).
    pub(crate) keyboard: Option<Box<crate::core::keys::KeyConfig>>,
    /// Text-pointer handle: this element resolves pointer presses/drags to a
    /// byte index in its text (click-to-position / drag-to-select).
    pub(crate) text_pos: Option<TextPosId>,
    /// When `true`, the text content word-wraps to `bounds.width` when painted.
    pub(crate) wrap: bool,
    /// When set, the OS draws this node's chrome. See [`Element::native`].
    ///
    /// [`Element::native`]: crate::core::Element
    pub(crate) native: Option<crate::platform::native::NativeDeco>,
    /// While an OS-drawn control fades from one state's picture to the next:
    /// the picture it fades from, drawn over [`native`](Self::native) with
    /// this opacity (from 1 down to 0).
    pub(crate) native_from: Option<(crate::platform::native::NativeDeco, f32)>,
    /// When the OS shows this control live, as a real control over its box
    /// (see `core::native_host`): its id. The painter skips the node and its
    /// subtree (its label is the OS control's title).
    pub(crate) native_live: Option<u64>,
    /// The live OS control a screen reader reads this node as (a
    /// checkbox's row, whose box is the control), by id.
    pub(crate) native_a11y: Option<u64>,
    /// Scroll container handle: wheel events over this node adjust the app's
    /// offset for `id`, and its children are laid out at natural size + shifted.
    pub(crate) scroll: Option<ScrollId>,
    /// A vertical scroll container's sideways scrolling, if it has one (see
    /// [`Element::scrollable_x`](crate::core::Element::scrollable_x)): its
    /// children are shifted left by this id's offset too.
    pub(crate) scroll_x: Option<ScrollId>,
    /// Its children follow another container's sideways scrolling, or are
    /// pinned against it (see
    /// [`Element::scroll_follow`](crate::core::Element::scroll_follow)).
    pub(crate) scroll_follow: Option<crate::core::ScrollFollow>,
    /// How much further than its content a container that scrolls both ways
    /// scrolls sideways and down: the gutters its vertical and horizontal
    /// bars keep (see [`widgets::scroll_both`](crate::widgets::scroll_both)),
    /// so neither covers the content's last column or row. (0, 0) for
    /// every other node.
    pub(crate) scroll_tail: (f64, f64),
    /// Whether the scroll container scrolls sideways: a horizontal stack made
    /// [`scrollable`](crate::core::Element::scrollable) (its offset then
    /// counts from the left, or from the right when laid out right to left).
    pub(crate) scroll_horizontal: bool,
    /// When `true`, children are clipped to this node's `bounds` when painted
    /// (set for scroll containers and overlay panels).
    pub(crate) clip: bool,
    /// The cursor this element asked for (see [`Element::cursor`]); `None`
    /// picks one from its handlers in [`cursor_at`].
    ///
    /// [`Element::cursor`]: crate::core::Element::cursor
    pub(crate) cursor: Option<CursorIcon>,
    /// Declared accessibility semantics (role, name, item state), copied from
    /// the element. See [`Element::role`].
    ///
    /// [`Element::role`]: crate::core::Element::role
    pub(crate) semantics: Option<Semantics>,
    /// Whether this node was laid out right to left (its effective
    /// [`LayoutDirection`](crate::layout::LayoutDirection)): its children are
    /// mirrored, `Auto` text in it lines up on the right, and a drag on it
    /// reports mirrored x positions.
    pub(crate) rtl: bool,
    /// How this node and its subtree are drawn moved, scaled or rotated (see
    /// [`Element::transform`]). `bounds` stay the laid-out box; the transform
    /// is resolved against them by [`LayoutNode::affine`], so scrolling a
    /// transformed node keeps its origin in place. Pointer queries map points
    /// through its inverse.
    ///
    /// [`Element::transform`]: crate::core::Element::transform
    pub(crate) transform: Option<crate::geometry::Transform>,
    /// Group opacity of this node and its subtree (see [`Element::opacity`]).
    ///
    /// [`Element::opacity`]: crate::core::Element::opacity
    pub(crate) opacity: f32,
    /// The element's identity, if it uses interaction states or transitions
    /// (see [`Element::key`](crate::core::Element::key)): what the app finds
    /// it by to work out its [`Interaction`](crate::core::Interaction).
    pub(crate) key: Option<crate::core::ElementKey>,
    /// Who the element is across builds, whatever it uses (its key, or its
    /// path below the nearest keyed element; see
    /// [`Element::key`](crate::core::Element::key)): what its accessibility
    /// node is known by. `None` for a node laid out from an element the app
    /// didn't lower (a modal's scrim), whose node takes one from its place.
    pub(crate) identity: Option<crate::core::ElementKey>,
    /// Whether the element has a [key](crate::core::Element::key) of its
    /// own: its identity is the key, not its place (an unkeyed element
    /// below a keyed one is known by its place below it).
    pub(crate) keyed: bool,
    /// A copy of an element that has left, drawn while its
    /// [exit](crate::core::Element::exit) effect runs: stripped of handlers,
    /// identity and semantics, and skipped by hover and accessibility.
    pub(crate) ghost: bool,
    /// Laid out but kept off stage (see [`Element::offstage`]): once the app
    /// has applied scroll offsets and presence to the tree, the node's
    /// subtree is made a handler-less, invisible [ghost](Self::ghost).
    ///
    /// [`Element::offstage`]: crate::core::Element::offstage
    pub(crate) offstage: bool,
    /// The element lets pointer input through (see
    /// [`Element::hit_through`](crate::core::Element::hit_through)): its
    /// own handlers aren't hit, and as an overlay layer it takes no press
    /// that none of its children take.
    pub(crate) hit_through: bool,
    /// The part of a labeled control that shows its hover and press (see
    /// `Element::indicator`).
    pub(crate) indicator: bool,
    /// A scroll container's scroll bar as this frame draws it over its
    /// content (see [`core::scroll_bar`](crate::core::scroll_bar)); `None`
    /// when its content fits, or for any other node.
    pub(crate) scroll_bar: Option<Box<crate::core::scroll_bar::BarPaint>>,
    /// The bar of its sideways scrolling ([`scroll_x`](Self::scroll_x)),
    /// along its bottom.
    pub(crate) scroll_bar_x: Option<Box<crate::core::scroll_bar::BarPaint>>,
    pub(crate) children: Vec<LayoutNode>,
}

impl LayoutNode {
    /// A bare container: bounds + `children`, no decoration or handlers. Used to
    /// stack the main tree and overlay layers under one routable/paintable root.
    pub(crate) fn container(bounds: Rect, children: Vec<LayoutNode>) -> LayoutNode {
        LayoutNode {
            bounds,
            decoration: BoxStyle::default(),
            background: None,
            content: NodeContent::None,
            action: None,
            focus: None,
            drag: None,
            context: None,
            drop: None,
            drag_source: None,
            pointer: None,
            caret: None,
            selection: None,
            preedit: None,
            keyboard: None,
            text_pos: None,
            wrap: false,
            native: None,
            native_from: None,
            native_live: None,
            native_a11y: None,
            scroll: None,
            scroll_x: None,
            scroll_follow: None,
            scroll_tail: (0.0, 0.0),
            scroll_horizontal: false,
            clip: false,
            cursor: None,
            semantics: None,
            rtl: false,
            transform: None,
            opacity: 1.0,
            key: None,
            identity: None,
            keyed: false,
            ghost: false,
            offstage: false,
            hit_through: false,
            scroll_bar: None,
            scroll_bar_x: None,
            indicator: false,
            children,
        }
    }

    /// The box a text node's lines are laid out in: its bounds less its
    /// padding. Just the bounds for any other node.
    pub(crate) fn text_rect(&self) -> Rect {
        match &self.content {
            NodeContent::Text { padding, .. } => self.bounds.inset(*padding),
            _ => self.bounds,
        }
    }
}

impl LayoutNode {
    /// The node's laid-out box, in its own layout coordinates (before its
    /// [`transform`](Self::transform)).
    pub fn bounds(&self) -> Rect {
        self.bounds
    }

    /// The laid-out children, in source order.
    pub fn children(&self) -> &[LayoutNode] {
        &self.children
    }

    /// Whether this node was laid out right to left (its children mirrored).
    pub fn rtl(&self) -> bool {
        self.rtl
    }

    /// The transform the node is drawn with, if any.
    pub fn transform(&self) -> Option<crate::geometry::Transform> {
        self.transform
    }

    /// The node's group opacity, `0.0..=1.0`.
    pub fn opacity(&self) -> f32 {
        self.opacity
    }

    /// The matrix mapping this node's layout coordinates (its `bounds` and its
    /// subtree's) to where they are drawn in its parent's coordinates, or
    /// `None` when it has no transform.
    pub fn affine(&self) -> Option<Affine> {
        self.transform.map(|t| t.to_affine(self.bounds))
    }

    /// `point`, given in the parent's coordinates, in this node's layout
    /// coordinates (through the inverse of its transform), or `None` when the
    /// transform is singular (scaled to nothing, so nothing in it can be hit).
    pub fn to_local(&self, point: Point) -> Option<Point> {
        match self.affine() {
            None => Some(point),
            Some(a) => a.inverse().map(|inv| inv.apply(point)),
        }
    }
}

/// `point` (in window coordinates) in the layout coordinates of the first node
/// of `root`'s tree, depth-first, that `is` matches: through the inverse of
/// every transform from the root down to and including that node's own. With
/// no transforms on the way it is `point` itself; `None` if no node matches or
/// a transform on the way is singular.
///
/// Pointer handling uses it to read a pointer against a node found earlier
/// (a drag's draggable, a text field being selected in), where the node's
/// `bounds` are in its layout space.
pub fn local_point(
    root: &LayoutNode,
    is: &dyn Fn(&LayoutNode) -> bool,
    point: Point,
) -> Option<Point> {
    fn walk(
        node: &LayoutNode,
        is: &dyn Fn(&LayoutNode) -> bool,
        point: Point,
    ) -> Option<Option<Point>> {
        let local = node.to_local(point);
        if is(node) {
            return Some(local);
        }
        node.children.iter().find_map(|c| match local {
            Some(p) => walk(c, is, p),
            // Under a singular transform: still find the node, but it has no
            // local point.
            None => walk(c, is, point).map(|_| None),
        })
    }
    walk(root, is, point).flatten()
}

/// The matrix mapping the layout coordinates of the first node `is` matches
/// (depth-first) to window coordinates — the product of the transforms from
/// the root down to and including that node's own — together with the node
/// and the product of the group opacities on the way. `None` if no node
/// matches. The matrix is the identity where nothing is transformed.
///
/// Overlays painted outside the tree (the hover highlight, the focus ring)
/// use it to draw where the node is drawn, and damage tracking to know where
/// that is.
pub fn node_to_window<'a>(
    root: &'a LayoutNode,
    is: &dyn Fn(&LayoutNode) -> bool,
) -> Option<(&'a LayoutNode, Affine, f32)> {
    fn walk<'a>(
        node: &'a LayoutNode,
        is: &dyn Fn(&LayoutNode) -> bool,
        outer: Affine,
        opacity: f32,
    ) -> Option<(&'a LayoutNode, Affine, f32)> {
        let m = match node.affine() {
            Some(a) => a.then(outer),
            None => outer,
        };
        let opacity = opacity * node.opacity;
        if is(node) {
            return Some((node, m, opacity));
        }
        node.children.iter().find_map(|c| walk(c, is, m, opacity))
    }
    walk(root, is, Affine::IDENTITY, 1.0)
}

/// Whether `point` falls outside a clipping node, where nothing under it is
/// drawn — so nothing under it can be hit (a scrolled-away row of a scroll
/// container, say, lying under a header).
pub(crate) fn clipped_out(node: &LayoutNode, point: Point) -> bool {
    node.clip && !node.bounds.contains(point)
}

/// Whether something in `node`'s subtree takes a press at `point` (window
/// coordinates): a tap, pointer, drag, context, text or focus target, or a
/// scroll container, other than a [`hit_through`](LayoutNode::hit_through)
/// node's own. What a hit-through overlay layer is asked before it takes
/// a press.
pub(crate) fn takes_press(node: &LayoutNode, point: Point) -> bool {
    let Some(point) = node.to_local(point) else {
        return false;
    };
    if clipped_out(node, point) || node.ghost {
        return false;
    }
    if node.children.iter().any(|c| takes_press(c, point)) {
        return true;
    }
    !node.hit_through
        && node.bounds.contains(point)
        && (node.action.is_some()
            || node.pointer.is_some()
            || node.drag.is_some()
            || node.drag_source.is_some()
            || node.context.is_some()
            || node.text_pos.is_some()
            || node.focus.is_some()
            || node.scroll.is_some())
}

/// Find the [`ActionId`] of the top-most tappable node containing `point`.
///
/// Children are painted after (on top of) their parent, so they are tested
/// first, last-to-first, mirroring paint order.
///
/// `point` is in window coordinates, and a node under a
/// [transform](LayoutNode::transform) is hit where it is drawn — as in every
/// hit query here. The bounds of a [`LayoutNode`] are layout bounds: read a
/// pointer against them with [`local_point`].
pub fn hit_test(node: &LayoutNode, point: Point) -> Option<ActionId> {
    // A transformed node is hit where it's drawn: read the point in its
    // layout space (and its subtree's).
    let point = node.to_local(point)?;
    if clipped_out(node, point) {
        return None;
    }
    for child in node.children.iter().rev() {
        if let Some(id) = hit_test(child, point) {
            return Some(id);
        }
    }
    if node.action.is_some() && !node.hit_through && node.bounds.contains(point) {
        node.action
    } else {
        None
    }
}

/// The cursor to show with the pointer at `point`: that of the top-most node
/// under it that has one. A node's own [`cursor`](LayoutNode::cursor) wins;
/// otherwise editable text shows the I-beam and tap or drag targets the
/// pointing hand. Elsewhere it is [`CursorIcon::Default`].
pub(crate) fn cursor_at(node: &LayoutNode, point: Point) -> CursorIcon {
    fn find(node: &LayoutNode, point: Point) -> Option<CursorIcon> {
        let point = node.to_local(point)?;
        let inside = node.bounds.contains(point);
        // A clipped node hides its children outside its bounds; an unclipped
        // one may have children that overflow it.
        if node.clip && !inside {
            return None;
        }
        for child in node.children.iter().rev() {
            if let Some(c) = find(child, point) {
                return Some(c);
            }
        }
        if !inside || node.hit_through {
            return None;
        }
        node.cursor.or(if node.text_pos.is_some() {
            Some(CursorIcon::Text)
        } else if node.action.is_some() || node.drag.is_some() {
            Some(CursorIcon::Pointer)
        } else {
            None
        })
    }
    find(node, point).unwrap_or_default()
}

/// Find the [`ContextId`] of the top-most node with a secondary-click handler
/// containing `point` (mirrors [`hit_test`], for right-clicks).
pub(crate) fn context_at(node: &LayoutNode, point: Point) -> Option<ContextId> {
    // A transformed node is hit where it's drawn: read the point in its
    // layout space (and its subtree's).
    let point = node.to_local(point)?;
    if clipped_out(node, point) {
        return None;
    }
    for child in node.children.iter().rev() {
        if let Some(id) = context_at(child, point) {
            return Some(id);
        }
    }
    if node.context.is_some() && !node.hit_through && node.bounds.contains(point) {
        node.context
    } else {
        None
    }
}

/// Find the top-most drop target containing `point`, returning its
/// [`DropId`] and bounds (mirrors [`hit_test`], for drags). Whether it takes
/// the drag is up to its handler ([`Handlers::drop_accepts`]).
pub(crate) fn drop_at(node: &LayoutNode, point: Point) -> Option<(DropId, Rect)> {
    // A transformed node is hit where it's drawn: read the point in its
    // layout space (and its subtree's).
    let point = node.to_local(point)?;
    if clipped_out(node, point) {
        return None;
    }
    for child in node.children.iter().rev() {
        if let Some(hit) = drop_at(child, point) {
            return Some(hit);
        }
    }
    match node.drop {
        Some(id) if node.bounds.contains(point) => Some((id, node.bounds)),
        _ => None,
    }
}

/// Find the [`DragSourceId`] of the top-most drag source containing `point`.
pub(crate) fn drag_source_at(node: &LayoutNode, point: Point) -> Option<DragSourceId> {
    // A transformed node is hit where it's drawn: read the point in its
    // layout space (and its subtree's).
    let point = node.to_local(point)?;
    if clipped_out(node, point) {
        return None;
    }
    for child in node.children.iter().rev() {
        if let Some(id) = drag_source_at(child, point) {
            return Some(id);
        }
    }
    match node.drag_source {
        Some(id) if node.bounds.contains(point) => Some(id),
        _ => None,
    }
}

/// Find the top-most text-pointer node containing `point`, returning its
/// [`TextPosId`] and the node (so the caller can resolve a byte index from the
/// node's text and bounds).
pub(crate) fn text_pos_at(node: &LayoutNode, point: Point) -> Option<(TextPosId, &LayoutNode)> {
    // A transformed node is hit where it's drawn: read the point in its
    // layout space (and its subtree's).
    let point = node.to_local(point)?;
    if clipped_out(node, point) {
        return None;
    }
    for child in node.children.iter().rev() {
        if let Some(hit) = text_pos_at(child, point) {
            return Some(hit);
        }
    }
    match node.text_pos {
        Some(id) if node.bounds.contains(point) => Some((id, node)),
        // A press anywhere in a text field reaches its text, which can be
        // narrower than the field (or empty, and zero-width): the caret goes
        // to the nearest position.
        _ if node.focus.is_some() && node.bounds.contains(point) => first_text_pos(node),
        _ => None,
    }
}

/// The first node with a [`TextPosId`] in `node`'s subtree, depth-first.
fn first_text_pos(node: &LayoutNode) -> Option<(TextPosId, &LayoutNode)> {
    if let Some(id) = node.text_pos {
        return Some((id, node));
    }
    node.children.iter().find_map(first_text_pos)
}

/// Find the [`FocusId`] of the top-most focusable node containing `point`
/// (used for click-to-focus). A button's focus (see
/// [`tab_focus`](crate::core::tab_focus)) is passed over: a click doesn't
/// focus a button.
pub(crate) fn focus_at(node: &LayoutNode, point: Point) -> Option<FocusId> {
    // A transformed node is hit where it's drawn: read the point in its
    // layout space (and its subtree's).
    let point = node.to_local(point)?;
    if clipped_out(node, point) {
        return None;
    }
    for child in node.children.iter().rev() {
        if let Some(id) = focus_at(child, point) {
            return Some(id);
        }
    }
    // A button's focus (see `tab_focus`) comes from the keyboard only.
    if node.focus.is_some_and(|f| !f.is_tap()) && node.bounds.contains(point) {
        node.focus
    } else {
        None
    }
}

/// Find the top-most draggable node containing `point`, returning its
/// [`DragId`] and bounds (so the caller can compute the drag fraction).
#[cfg(test)]
pub(crate) fn drag_at(node: &LayoutNode, point: Point) -> Option<(DragId, Rect)> {
    // A transformed node is hit where it's drawn: read the point in its
    // layout space (and its subtree's).
    let point = node.to_local(point)?;
    if clipped_out(node, point) {
        return None;
    }
    for child in node.children.iter().rev() {
        if let Some(hit) = drag_at(child, point) {
            return Some(hit);
        }
    }
    match node.drag {
        Some(id) if node.bounds.contains(point) => Some((id, node.bounds)),
        _ => None,
    }
}

/// Like [`drag_at`], but also returns the bounds of the draggable's parent
/// (its own bounds when it is `node` itself), for [`DragMotion::parent`],
/// and whether the draggable was laid out right to left ([`LayoutNode::rtl`]).
pub(crate) fn drag_hit_at(node: &LayoutNode, point: Point) -> Option<DragHit> {
    fn walk(node: &LayoutNode, parent: Rect, point: Point) -> Option<DragHit> {
        let point = node.to_local(point)?;
        for child in node.children.iter().rev() {
            if let Some(hit) = walk(child, node.bounds, point) {
                return Some(hit);
            }
        }
        match node.drag {
            Some(id) if node.bounds.contains(point) => Some(DragHit {
                id,
                bounds: node.bounds,
                parent,
                rtl: node.rtl,
                slider: node
                    .semantics
                    .as_ref()
                    .is_some_and(|s| s.role == Some(crate::core::Role::Slider)),
            }),
            _ => None,
        }
    }
    walk(node, node.bounds, point)
}

/// The draggable under a point (see [`drag_hit_at`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct DragHit {
    pub id: DragId,
    /// Its bounds and its parent's, in its layout space.
    pub bounds: Rect,
    pub parent: Rect,
    /// Laid out right to left.
    pub rtl: bool,
    /// It is a (horizontal) slider.
    pub slider: bool,
}

/// The innermost vertical and horizontal scroll containers under a point
/// (see [`scroll_targets_at`]): a drag picks the one along its direction, so a
/// sideways strip inside a vertical list scrolls sideways and the list up and
/// down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ScrollTargets {
    /// The innermost container that scrolls up and down.
    pub vertical: Option<ScrollId>,
    /// The innermost container that scrolls sideways.
    pub horizontal: Option<ScrollId>,
}

impl ScrollTargets {
    /// Whether there is no container under the point.
    pub fn is_empty(&self) -> bool {
        self.vertical.is_none() && self.horizontal.is_none()
    }
}

/// The innermost vertical and horizontal scroll containers containing
/// `point`, through transforms and clipping, in the top-most subtree that has
/// any. A vertical container whose content fits it (scrolled by `offsets`)
/// gives way to one around it whose content doesn't, as a browser's and
/// AppKit's do: a short text area or list in a long form leaves the wheel
/// and a finger to the form. With none that scrolls, the innermost.
pub(crate) fn scroll_targets_at(
    node: &LayoutNode,
    point: Point,
    offsets: &HashMap<ScrollId, f64>,
) -> ScrollTargets {
    targets_at(node, point, offsets).0
}

/// [`scroll_targets_at`], and whether the vertical container found has
/// content to scroll.
fn targets_at(
    node: &LayoutNode,
    point: Point,
    offsets: &HashMap<ScrollId, f64>,
) -> (ScrollTargets, bool) {
    let mut found = (ScrollTargets::default(), false);
    let Some(point) = node.to_local(point) else {
        return found;
    };
    if clipped_out(node, point) {
        return found;
    }
    for child in node.children.iter().rev() {
        let inner = targets_at(child, point, offsets);
        if !inner.0.is_empty() {
            found = inner;
            break;
        }
    }
    if let Some(id) = node.scroll
        && node.bounds.contains(point)
    {
        if node.scroll_horizontal {
            found.0.horizontal.get_or_insert(id);
        } else {
            let off = offsets.get(&id).copied().unwrap_or(0.0);
            let scrolls = crate::core::scroll_range(node, off) > 0.5;
            if found.0.vertical.is_none() || (scrolls && !found.1) {
                found.0.vertical = Some(id);
                found.1 = scrolls;
            }
        }
        if let Some(x) = node.scroll_x {
            found.0.horizontal.get_or_insert(x);
        }
    }
    found
}

/// Find the scroll-container node carrying `id` (as its scroll, or its
/// sideways [`scroll_x`](LayoutNode::scroll_x)), if present.
pub(crate) fn find_scroll(node: &LayoutNode, id: ScrollId) -> Option<&LayoutNode> {
    if node.scroll == Some(id) || node.scroll_x == Some(id) {
        return Some(node);
    }
    node.children.iter().find_map(|c| find_scroll(c, id))
}

/// The vertical scroll container `node` is or holds, the first in order: a
/// text area's lines, a log's, a list's or a table's rows.
pub(crate) fn held_scroll(node: &LayoutNode) -> Option<&LayoutNode> {
    if node.scroll.is_some() && !node.scroll_horizontal {
        return Some(node);
    }
    node.children.iter().find_map(held_scroll)
}

/// The vertical scroll containers a page key (or a key scrolling to the
/// text's start or end) scrolls while `focused` has focus, with how tall
/// each shows, in the order they are tried: the one the focused element is
/// or holds ([`held_scroll`]: a text area's lines, a log's, a list's rows),
/// then those around it, innermost first (a form's, around a field or a
/// button). The first that can move moves. Empty when there is none, or
/// `focused` isn't in `tree`.
pub(crate) fn page_scroll_targets(tree: &LayoutNode, focused: FocusId) -> Vec<(ScrollId, f64)> {
    fn vertical(n: &LayoutNode) -> Option<(ScrollId, f64)> {
        n.scroll
            .filter(|_| !n.scroll_horizontal)
            .map(|id| (id, n.bounds.height()))
    }
    // Whether `focused` is in `n`'s subtree; what it found goes to `out`,
    // inner containers before outer ones.
    fn walk(n: &LayoutNode, focused: FocusId, out: &mut Vec<(ScrollId, f64)>) -> bool {
        if n.focus == Some(focused) {
            out.extend(held_scroll(n).and_then(vertical));
            return true;
        }
        if n.children.iter().any(|c| walk(c, focused, out)) {
            out.extend(vertical(n));
            return true;
        }
        false
    }
    let mut out = Vec::new();
    walk(tree, focused, &mut out);
    out
}

/// Find the node carrying focus `id`, if present.
pub(crate) fn find_focus(node: &LayoutNode, id: FocusId) -> Option<&LayoutNode> {
    if node.focus == Some(id) {
        return Some(node);
    }
    node.children.iter().find_map(|c| find_focus(c, id))
}

/// Find the node carrying tap-action `id`, if present (for hover highlight).
pub(crate) fn find_action(node: &LayoutNode, id: ActionId) -> Option<&LayoutNode> {
    if node.action == Some(id) {
        return Some(node);
    }
    node.children.iter().find_map(|c| find_action(c, id))
}

/// Find the node carrying text-pointer `id`, if present (for continuing a
/// drag-selection after the pointer leaves the element bounds).
pub(crate) fn find_text_pos(node: &LayoutNode, id: TextPosId) -> Option<&LayoutNode> {
    if node.text_pos == Some(id) {
        return Some(node);
    }
    node.children.iter().find_map(|c| find_text_pos(c, id))
}

/// The first text-bearing [`LayoutNode`] at or under `node`, in tree order.
/// Used to position the caret and selection highlight inside a focused text
/// field (read its `content` text/size plus `bounds`/`caret`/`selection`).
pub(crate) fn first_text(node: &LayoutNode) -> Option<&LayoutNode> {
    if matches!(node.content, NodeContent::Text { .. }) {
        return Some(node);
    }
    node.children.iter().find_map(first_text)
}

/// Collect every embedded-content viewport in the tree as `(id, bounds)`, in
/// paint order, so the app can composite each one's registered content into its
/// laid-out rect (and route input landing inside it to that content). Bounds are
/// in absolute logical pixels.
pub(crate) fn collect_viewports(node: &LayoutNode, out: &mut Vec<(ViewportId, Rect)>) {
    if let NodeContent::Viewport(id) = node.content {
        out.push((id, node.bounds));
    }
    for child in &node.children {
        collect_viewports(child, out);
    }
}

/// Find the top-most embedded-content viewport containing `point`, returning its
/// [`ViewportId`] and bounds (so the app can forward the event with
/// viewport-local coordinates). Children are tested first, mirroring paint order.
pub(crate) fn viewport_at(node: &LayoutNode, point: Point) -> Option<(ViewportId, Rect)> {
    // A transformed node is hit where it's drawn: read the point in its
    // layout space (and its subtree's).
    let point = node.to_local(point)?;
    if clipped_out(node, point) {
        return None;
    }
    for child in node.children.iter().rev() {
        if let Some(hit) = viewport_at(child, point) {
            return Some(hit);
        }
    }
    match node.content {
        NodeContent::Viewport(id) if node.bounds.contains(point) => Some((id, node.bounds)),
        _ => None,
    }
}

/// Collect every focusable [`FocusId`] in paint/tree order, for Tab traversal.
pub(crate) fn collect_focusables(node: &LayoutNode, out: &mut Vec<FocusId>) {
    if let Some(id) = node.focus {
        out.push(id);
    }
    for child in &node.children {
        collect_focusables(child, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mirrored_drag_reads_from_the_right() {
        let motion = DragMotion {
            position: Point::new(130.0, 7.0),
            origin: Point::new(120.0, 5.0),
            bounds: Rect::from_xywh(100.0, 0.0, 100.0, 20.0),
            parent: Rect::from_xywh(50.0, 0.0, 200.0, 20.0),
        };
        assert!((motion.fraction_x() - 0.3).abs() < 1e-9);
        let m = motion.mirrored();
        assert!((m.fraction_x() - 0.7).abs() < 1e-9);
        // Moving right is moving towards the start: a negative x delta.
        assert_eq!(m.delta(), (-10.0, 2.0));
        // The parent stays put; the element is reflected inside it.
        assert_eq!(m.parent, motion.parent);
        assert_eq!(m.bounds, Rect::from_xywh(100.0, 0.0, 100.0, 20.0));
        assert_eq!(m.mirrored(), motion);
    }

    fn leaf(bounds: Rect, action: Option<ActionId>, focus: Option<FocusId>) -> LayoutNode {
        LayoutNode {
            bounds,
            decoration: BoxStyle::default(),
            background: None,
            content: NodeContent::None,
            action,
            focus,
            drag: None,
            context: None,
            drop: None,
            drag_source: None,
            pointer: None,
            caret: None,
            selection: None,
            preedit: None,
            keyboard: None,
            text_pos: None,
            wrap: false,
            native: None,
            native_from: None,
            native_live: None,
            native_a11y: None,
            scroll: None,
            scroll_x: None,
            scroll_follow: None,
            scroll_tail: (0.0, 0.0),
            scroll_horizontal: false,
            clip: false,
            cursor: None,
            semantics: None,
            rtl: false,
            transform: None,
            opacity: 1.0,
            key: None,
            identity: None,
            keyed: false,
            ghost: false,
            offstage: false,
            hit_through: false,
            scroll_bar: None,
            scroll_bar_x: None,
            indicator: false,
            children: Vec::new(),
        }
    }

    #[derive(Default)]
    struct St {
        n: i32,
        s: String,
    }

    #[test]
    fn dispatch_tap_and_key() {
        let theme = Theme::light();
        let mut cx = Cx::<St>::new(&theme);
        let tap = cx.register(|st| st.n += 5);
        let focus = cx.register_key(|st, k: &KeyInput| {
            if let KeyInput::Text(t) = k {
                st.s.push_str(t);
            }
        });
        let mut handlers = cx.into_handlers();

        let mut st = St::default();
        assert!(handlers.dispatch(tap, &mut st));
        assert_eq!(st.n, 5);

        assert!(handlers.dispatch_key(focus, &KeyInput::Text("hi".into()), &mut st));
        assert_eq!(st.s, "hi");
        assert!(!handlers.dispatch_key(FocusId(99), &KeyInput::Backspace, &mut st));
    }

    #[test]
    fn hit_test_and_focus_prefer_topmost() {
        let root = LayoutNode {
            bounds: Rect::from_xywh(0.0, 0.0, 100.0, 100.0),
            decoration: BoxStyle::default(),
            background: None,
            content: NodeContent::None,
            action: Some(ActionId(0)),
            focus: None,
            drag: None,
            context: None,
            drop: None,
            drag_source: None,
            pointer: None,
            caret: None,
            selection: None,
            preedit: None,
            keyboard: None,
            text_pos: None,
            wrap: false,
            native: None,
            native_from: None,
            native_live: None,
            native_a11y: None,
            scroll: None,
            scroll_x: None,
            scroll_follow: None,
            scroll_tail: (0.0, 0.0),
            scroll_horizontal: false,
            clip: false,
            cursor: None,
            semantics: None,
            rtl: false,
            transform: None,
            opacity: 1.0,
            key: None,
            identity: None,
            keyed: false,
            ghost: false,
            offstage: false,
            hit_through: false,
            scroll_bar: None,
            scroll_bar_x: None,
            indicator: false,
            children: vec![
                leaf(
                    Rect::from_xywh(10.0, 10.0, 30.0, 30.0),
                    Some(ActionId(1)),
                    Some(FocusId(0)),
                ),
                leaf(
                    Rect::from_xywh(20.0, 20.0, 30.0, 30.0),
                    Some(ActionId(2)),
                    Some(FocusId(1)),
                ),
            ],
        };
        assert_eq!(hit_test(&root, Point::new(25.0, 25.0)), Some(ActionId(2)));
        assert_eq!(focus_at(&root, Point::new(12.0, 12.0)), Some(FocusId(0)));

        let mut focusables = Vec::new();
        collect_focusables(&root, &mut focusables);
        assert_eq!(focusables, vec![FocusId(0), FocusId(1)]);
    }

    #[test]
    fn cursor_follows_handlers_and_explicit_choice() {
        let mut button = leaf(
            Rect::from_xywh(0.0, 0.0, 50.0, 20.0),
            Some(ActionId(0)),
            None,
        );
        // A label inside the button picks no cursor of its own.
        button
            .children
            .push(leaf(Rect::from_xywh(5.0, 5.0, 20.0, 10.0), None, None));
        let mut field = leaf(
            Rect::from_xywh(0.0, 30.0, 50.0, 20.0),
            None,
            Some(FocusId(0)),
        );
        field.text_pos = Some(TextPosId(0));
        let mut splitter = leaf(
            Rect::from_xywh(60.0, 0.0, 4.0, 50.0),
            Some(ActionId(1)),
            None,
        );
        splitter.cursor = Some(CursorIcon::EwResize);
        let root = LayoutNode::container(
            Rect::from_xywh(0.0, 0.0, 100.0, 100.0),
            vec![button, field, splitter],
        );
        assert_eq!(
            cursor_at(&root, Point::new(10.0, 10.0)),
            CursorIcon::Pointer
        );
        assert_eq!(cursor_at(&root, Point::new(10.0, 40.0)), CursorIcon::Text);
        assert_eq!(
            cursor_at(&root, Point::new(61.0, 10.0)),
            CursorIcon::EwResize
        );
        assert_eq!(
            cursor_at(&root, Point::new(90.0, 90.0)),
            CursorIcon::Default
        );
    }

    #[test]
    fn clipped_children_cannot_be_hit_outside_the_clip() {
        // A row scrolled up out of its clipping container, over a header.
        let mut row = leaf(
            Rect::from_xywh(0.0, 0.0, 100.0, 40.0),
            Some(ActionId(1)),
            None,
        );
        row.drag = Some(DragId(0));
        let mut body = leaf(Rect::from_xywh(0.0, 20.0, 100.0, 80.0), None, None);
        body.clip = true;
        body.children = vec![row];
        let header = leaf(
            Rect::from_xywh(0.0, 0.0, 100.0, 20.0),
            Some(ActionId(0)),
            None,
        );
        let root =
            LayoutNode::container(Rect::from_xywh(0.0, 0.0, 100.0, 100.0), vec![header, body]);
        assert_eq!(hit_test(&root, Point::new(10.0, 10.0)), Some(ActionId(0)));
        assert_eq!(hit_test(&root, Point::new(10.0, 30.0)), Some(ActionId(1)));
        assert!(drag_at(&root, Point::new(10.0, 10.0)).is_none());
    }

    #[test]
    fn context_handler_resolves_and_receives_the_click_point() {
        struct St {
            at: Option<Point>,
        }
        let theme = Theme::light();
        let mut cx = Cx::<St>::new(&theme);
        // A right-click handler that records where it was invoked.
        let id = cx.register_context(|s, p: Point| s.at = Some(p));
        let mut handlers = cx.into_handlers();

        // A node carrying that context handle.
        let mut node = leaf(Rect::from_xywh(0.0, 0.0, 100.0, 100.0), None, None);
        node.context = Some(id);

        // context_at finds it; a point outside misses.
        assert_eq!(context_at(&node, Point::new(50.0, 50.0)), Some(id));
        assert_eq!(context_at(&node, Point::new(150.0, 50.0)), None);

        // Dispatch passes the click position through to the handler.
        let mut st = St { at: None };
        assert!(handlers.dispatch_context(id, Point::new(12.0, 34.0), &mut st));
        assert_eq!(st.at, Some(Point::new(12.0, 34.0)));
    }
}
