//! Stipple — a cross-platform, self-drawn UI toolkit in Rust.
//!
//! This umbrella crate ties the layers together and provides the [`App`]
//! entry point and a [`prelude`]. See `ROADMAP.md` for the architecture and
//! phased plan.
//!
//! ```
//! use stipple::prelude::*;
//!
//! struct Counter {
//!     n: i64,
//! }
//!
//! let mut app = App::new(Counter { n: 0 }, |state: &Counter, cx: &mut Cx<Counter>| {
//!     panel(cx).children(vec![
//!         label(cx, format!("Count: {}", state.n)),
//!         button(cx, "+1").on_tap(cx, |s| s.n += 1),
//!     ])
//! })
//! .title("Counter")
//! .logical_size(Size::new(360.0, 200.0));
//!
//! // Render one frame off-screen (no window needed) and inspect it.
//! let frame = app.render_once();
//! assert_eq!(frame.size().width, 360);
//! ```

// On Android (emulated TLS), clippy flags every `thread_local!`, even the
// ones already initialized with `const { .. }`: a false positive.
#![cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
#![deny(unsafe_code)] // `platform` and `gpu` opt in where they talk to the OS

// docs/getting-started.md's Rust blocks run as doctests, so the tutorial
// can't drift from the API. docs/ isn't in the published package: only
// doctest builds read it.
#[cfg(doctest)]
#[doc = include_str!("../docs/getting-started.md")]
mod getting_started {}

#[cfg(test)]
mod a11y_identity_tests;
#[cfg(test)]
mod a11y_range_tests;
#[cfg(test)]
mod a11y_relations_tests;
#[cfg(test)]
mod a11y_runs_tests;
#[cfg(test)]
mod a11y_scroll_tests;
pub mod anim;
mod app_clipboard;
mod app_dnd;
mod app_focus;
mod app_follow;
mod app_frame;
mod app_game_player;
mod app_gamepad;
mod app_gpu;
mod app_instance;
mod app_keys;
mod app_lifecycle;
mod app_limits;
mod app_locale;
mod app_media;
mod app_native_views;
mod app_network;
mod app_occlusion;
mod app_owned;
mod app_placement;
mod app_pointer;
mod app_scroll_bar;
mod app_select;
mod app_text_touch;
mod app_touch;
#[cfg(test)]
mod aspect_tests;
pub mod audio;
pub mod camera;
#[cfg(test)]
mod canvas_tests;
pub mod core;
#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod focus_identity_tests;
#[cfg(test)]
mod focus_ring_clip_tests;
#[cfg(test)]
mod focus_tests;
#[cfg(test)]
mod focus_visible_tests;
pub mod game;
pub mod geometry;
#[cfg(feature = "gpu")]
pub mod gpu;
#[cfg(test)]
mod hover_scroll_tests;
#[cfg(test)]
mod interaction_tests;
pub mod layout;
pub mod locale;
#[cfg(test)]
mod open_url_tests;
pub mod platform;
#[cfg(test)]
mod pointer_tests;
#[cfg(test)]
mod reactivity_tests;
#[cfg(test)]
mod rebuild_tests;
pub mod render;
#[cfg(test)]
mod round_clip_tests;
#[cfg(test)]
mod scroll_bar_more_tests;
#[cfg(test)]
mod scroll_bar_tests;
#[cfg(test)]
mod scroll_identity_tests;
#[cfg(test)]
mod select_tests;
pub mod style;
#[cfg(test)]
mod tab_focus_tests;
#[cfg(test)]
mod text_touch_tests;
#[cfg(test)]
mod touch_tests;
#[cfg(test)]
mod uia_events_tests;
pub mod video;
mod web_app;
#[doc(hidden)]
pub use web_app::WebEntry;
#[cfg(test)]
mod native_text_tests;
#[cfg(test)]
mod native_views_tests;
pub mod widgets;
#[cfg(test)]
mod window_tests;

pub use app_lifecycle::CloseResponse;
pub mod gamepad {
    //! Gamepads: connect and disconnect, buttons and axes on a standard layout,
    //! and rumble where the platform offers it.
    //!
    //! Every pad is mapped to one layout, the one printed on an Xbox or
    //! PlayStation controller: four face buttons named by where they sit
    //! ([`South`](GamepadButton::South) is Xbox A / PlayStation ✕), two shoulders,
    //! two triggers (buttons *and* axes), Select/Back, Start, Guide, two stick
    //! clicks and the D-pad; two sticks and two triggers as [`GamepadAxis`]es.
    //!
    //! **Axes.** Sticks run from −1 to 1 with **+X right and +Y down**, like the
    //! screen (and like Linux, Android and the web; XInput's and
    //! GameController's up-is-positive Y is flipped). Triggers run from 0
    //! (released) to 1. No dead zone is applied, except the one Linux reports for
    //! a stick (`flat`), so a stick at rest may read a little off 0: apply your
    //! own dead zone. A trigger also reports as a button, pressed past about 12 %
    //! of its travel where the pad has no digital trigger of its own.
    //!
    //! Two ways in:
    //!
    //! - **Events.** [`App::on_gamepad`](crate::App::on_gamepad) (or
    //!   [`Event::Gamepad`](crate::platform::Event::Gamepad), which
    //!   [`game::InputState`](crate::game::InputState) reads) hears each
    //!   [`GamepadEvent`]: a pad connecting or disconnecting, a button going down
    //!   or up, an axis moving.
    //! - **Polling.** [`gamepads`] lists the connected pads and [`state`] reads
    //!   one's buttons and axes, from a per-frame update.
    //!
    //! Gamepad support starts the first time either is used (it opens devices
    //! and, on Windows and Linux, starts a thread), so an app that never asks
    //! pays nothing.
    //!
    //! | platform | source | rumble |
    //! |---|---|---|
    //! | Windows | XInput (`xinput1_4.dll`, else `xinput9_1_0.dll`): up to 4 Xbox-compatible pads, polled | ✅ |
    //! | macOS, iOS | `GameController.framework`'s extended gamepads, polled each frame on the main run loop | ❌ |
    //! | Linux | evdev (`/dev/input/event*`), hot-plugged through inotify | ✅ (`FF_RUMBLE`) |
    //! | Android | the activity's key and motion events from gamepad and joystick sources | ❌ |
    //! | Web | `navigator.getGamepads()`, polled each animation frame (standard mapping) | ✅ (`vibrationActuator`, where the browser has it) |
    //!
    //! See `docs/gamepads.md`.

    pub use crate::platform::gamepad::*;
}

use crate::app_follow::Seed;
use crate::core::{
    ActionId, Anchor, AppHandle, BoxStyle, Cx, Damage, DragId, Element, FocusId, Handlers,
    KeyInput, LayoutNode, TextPosId, ViewportEvent, ViewportId, collect_viewports, context_at,
    drag_hit_at, find_action, find_text_pos, focus_at, hit_test, layout_with_direction, measure,
    paint_hover, text_hit_at, text_pos_at, viewport_at,
};
use crate::geometry::{PhysicalSize, Point, Rect, ScaleFactor, Size};
use crate::platform::{
    ButtonState, ControlFlow, CursorIcon, Event, Ime, KeyCode, Modifiers, PointerButton,
    WindowAttributes, WindowId, backend,
};
use crate::render::{Color, Font, Pixmap, Scene, SoftwareRenderer, Surface};
use crate::style::Theme;
use std::collections::HashMap;

/// A Stipple application.
///
/// Owns the global app `state` and shared presentation (the active [`Theme`] and
/// font), plus one pane per OS window. The primary window's `build` closure
/// is passed to [`App::new`]; further windows are added with
/// [`App::open_window`], each with its own view onto the same shared state.
/// Every pane maps state (via a [`Cx`] for registering event handlers) to an
/// [`Element`] tree; pointer/keyboard events route through that window's laid-out
/// tree back to the handlers the view registered.
///
/// [`App::run`] drives the platform backend (native X11 when `$DISPLAY` is set,
/// else a one-shot headless present) through the full build → layout → paint →
/// rasterize → present path for each window, opening every registered window as
/// a real native window where the backend supports it (X11) and ending when the
/// last one closes.
pub struct App<S> {
    // Global application state, shared by every window's view.
    state: S,
    // Shared presentation settings used by all windows. `theme` is the one
    // views see: `base_theme` (set with `App::theme`, and refreshed from the
    // system while it follows it), passed through `theme_fn` if there is one.
    theme: Theme,
    base_theme: Theme,
    theme_fn: Option<ThemeFn<S>>,
    font: AppFont,
    // One pane per open window, primary first. Empty while a running
    // app with exit_on_last_window_closed(false) has only a hidden host.
    panes: Vec<Pane<S>>,
    // Externally-rendered content for embedded viewports, keyed by the
    // caller-chosen [`ViewportId`]. After a frame is rasterized, each viewport's
    // content (sized to the viewport's physical extent) is blitted over its
    // placeholder — the CPU analog of a GPU backend sampling an imported
    // (dma-buf / IOSurface / shared-handle) content texture into the rect.
    viewport_content: HashMap<ViewportId, crate::core::ViewportContent>,
    /// Updates and timers from outside widget handlers, applied between events.
    handle: AppHandle<S>,
    // Sink for input that lands in an embedded viewport (pointer/keys/wheel),
    // forwarded with viewport-local coordinates to the content process. `None`
    // = viewports are display-only and input routes to the Stipple chrome.
    viewport_input: Option<ViewportInputFn>,
    // The menu bar, as a function of the state (see [`App::menu`]).
    menu: Option<MenuFn<S>>,
    // Draw the menu bar in the window even where a native one exists.
    menu_in_window: bool,
    // Whether the backend turned out to have no native menu bar (each
    // window's last one is its pane's `native_menu`).
    native_menu_unsupported: bool,
    // The name macOS's application menu shows (About, Hide, Quit): the
    // primary window's title as the app starts, kept when that window closes.
    menu_app_name: Option<String>,
    // The backend has no native context menus: draw them.
    native_popup_unsupported: bool,
    // Alt went down with no other key since: its release focuses the menu bar.
    alt_armed: bool,
    // The tray icon, as a function of the state (see [`App::tray`]), and what
    // was last handed to the backend.
    tray: Option<TrayFn<S>>,
    native_tray: Option<crate::platform::NativeTray>,
    // Close/quit confirmation and window focus hooks (see `app_lifecycle`).
    lifecycle: app_lifecycle::Hooks<S>,
    // Single instance, reopening, opened files, the Dock menu (see
    // `app_instance`).
    instance: app_instance::Hooks<S>,
    // The languages the app ships and `on_locale_change` (see `app_locale`).
    locale: app_locale::LocaleState<S>,
    // Pending clipboard reads, the primary selection, and `on_clipboard`.
    clipboard: app_clipboard::ClipboardState<S>,
    // Runtime windows: whether closing the last one ends the loop, what to
    // tell the state when a window moves or changes state, and the windows
    // asked to close that haven't yet (each closes on its own next event).
    exit_on_last_closed: bool,
    on_window_change: Option<WindowChangeFn<S>>,
    closing: Vec<WindowId>,
    // An in-app drag that left its window: over another, or outside them all.
    cross_drag: app_dnd::CrossDrag,
    // The game loop, if one runs on the app's frames (see `game`).
    game: Option<Box<game::Runtime<S>>>,
    // `on_gamepad`'s hook.
    gamepad: Option<app_gamepad::GamepadFn<S>>,
    // Menus driven by gamepads (`gamepad_navigation`).
    gamepad_nav: Option<app_gamepad::GamepadNav<S>>,
    // `on_network`'s hook.
    network: Option<app_network::NetworkFn<S>>,
    // `on_game_player`'s hook.
    game_player: Option<app_game_player::GamePlayerFn<S>>,
    // `on_media_command`'s hook.
    media: Option<app_media::MediaFn<S>>,
    /// What draws the frames, for windows opened later ([`App::renderer`]).
    renderer: crate::render::Renderer,
}

/// Called when a window moves, resizes or changes state (see
/// [`App::on_window_change`]).
pub(crate) type WindowChangeFn<S> = Box<dyn FnMut(&mut S, WindowId, &crate::platform::WindowInfo)>;

/// The active theme as a function of the app state and the theme set with
/// [`App::theme`] (see [`App::theme_with`]).
pub(crate) type ThemeFn<S> = std::rc::Rc<dyn Fn(&S, &Theme) -> Theme>;

/// A tray icon declared as a function of the app state (see [`App::tray`]).
pub(crate) type TrayFn<S> = std::rc::Rc<dyn Fn(&S) -> crate::core::Tray<S>>;

/// A menu bar declared as a function of the app state (see [`App::menu`]).
pub(crate) type MenuFn<S> = std::rc::Rc<dyn Fn(&S) -> crate::core::MenuBar<S>>;

/// A sink for input forwarded to an embedded viewport's content: receives the
/// target [`ViewportId`] and a [`ViewportEvent`] (pointer/keys/wheel) in
/// viewport-local coordinates. Set via [`App::on_viewport_input`].
pub(crate) type ViewportInputFn = Box<dyn FnMut(ViewportId, ViewportEvent)>;

/// A pointer transition forwarded to a viewport (internal helper for
/// [`App::try_forward_pointer`]).
#[derive(Clone, Copy)]
enum PointerKind {
    /// Pressed with the given button code (0 = left, 1 = right, 2 = middle).
    Down(u8),
    /// Released with the given button code.
    Up(u8),
    /// Moved over the viewport.
    Move,
}

/// A pluggable rasterizer: turns a built [`Scene`] (with a background color, at a
/// scale factor) into the [`Pixmap`] the [`Surface`] presents. Set via
/// [`App::render_with`] to route frames through a GPU backend.
pub(crate) type FrameRenderer = Box<dyn FnMut(&Scene, Color, ScaleFactor) -> Pixmap>;

/// A view closure mapping the shared state (and a [`Cx`] for registering event
/// handlers) to an [`Element`] tree. Boxed so each window can hold its own view.
pub(crate) type ViewFn<S> = Box<dyn FnMut(&S, &mut Cx<'_, S>) -> Element>;

/// Counts consecutive presses at (nearly) the same spot within the
/// platform's double-click time and distance
/// ([`double_click`](crate::platform::double_click)): 1 for a single click, 2
/// for a double, 3 for a triple; a fourth press starts over at 1.
#[derive(Clone, Copy, Debug, Default)]
struct ClickCounter {
    last: Option<(crate::platform::time::Instant, Point)>,
    count: u32,
}

impl ClickCounter {
    /// Register a press at `pos` at time `now`, returning its click count.
    fn press(&mut self, now: crate::platform::time::Instant, pos: Point) -> u32 {
        let multi = crate::platform::double_click();
        let repeat = self.last.is_some_and(|(t, p)| {
            now.saturating_duration_since(t) <= multi.time
                && (pos.x - p.x).abs() <= multi.distance
                && (pos.y - p.y).abs() <= multi.distance
        });
        self.count = if repeat && self.count < 3 {
            self.count + 1
        } else {
            1
        };
        self.last = Some((now, pos));
        self.count
    }

    /// Forget the previous press (e.g. it landed somewhere else).
    fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Logical-pixel margin added around a focused element's bounds so the damage
/// region covers the focus ring (a 2px stroke straddling the bounds, or
/// standing off a button's by `tab_focus::RING_OFFSET`).
const FOCUS_RING_MARGIN: f64 = 2.0 + crate::core::tab_focus::RING_OFFSET;

/// Grow `r` by `m` logical pixels on every side.
fn inflate(r: Rect, m: f64) -> Rect {
    Rect::from_xywh(
        r.min_x() - m,
        r.min_y() - m,
        r.width() + 2.0 * m,
        r.height() + 2.0 * m,
    )
}

/// Where the first node `is` matches is drawn, in window coordinates: its
/// bounds grown by `margin`, through every transform on the way to it (the box
/// around the result, a pixel wider for anti-aliasing when transformed).
/// `None` if no node matches.
fn drawn_bounds(tree: &LayoutNode, is: &dyn Fn(&LayoutNode) -> bool, margin: f64) -> Option<Rect> {
    let (node, to_window, _) = crate::core::node_to_window(tree, is)?;
    let r = inflate(node.bounds, margin);
    Some(if to_window.is_identity() {
        r
    } else {
        inflate(to_window.map_rect(r), 1.0)
    })
}

/// Whether `node` is embedded-content viewport `id`.
fn viewport_is(node: &LayoutNode, id: ViewportId) -> bool {
    matches!(node.content, crate::core::NodeContent::Viewport(v) if v == id)
}

/// Fold `extra` damage rects into `base`. [`Damage::Full`] absorbs everything;
/// otherwise the rects extend (or become) the region list, coalesced (so an
/// area isn't rasterized twice). An empty `extra` leaves `base` unchanged.
fn merge_regions(base: Damage, extra: Vec<Rect>) -> Damage {
    if matches!(base, Damage::Full) || extra.is_empty() {
        return base;
    }
    let mut regions = match base {
        Damage::Regions(rs) => rs,
        Damage::None => Vec::new(),
        Damage::Full => unreachable!("handled above"),
    };
    regions.extend(extra);
    Damage::Regions(crate::core::coalesce(regions))
}

/// Everything specific to one OS window: its view onto the shared state, its
/// window attributes, and all the retained per-window render/event state (the
/// laid-out tree, handlers, focus/hover/drag/selection, scroll offsets, the
/// on-screen diff baseline, and an optional custom rasterizer).
///
/// Multiple panes read and mutate the same `App::state`, so they stay in sync;
/// each maintains its own input focus and damage tracking independently.
struct Pane<S> {
    view: ViewFn<S>,
    /// The app's id for this window, and the backend's once it's open.
    id: WindowId,
    native: Option<WindowId>,
    /// What the backend last reported of the window, and whether the view
    /// read it (so a change rebuilds it).
    info: crate::platform::WindowInfo,
    info_read: bool,
    /// Whether its last build read the safe area.
    safe_area_read: bool,
    /// The title the view gave the window last build (`Cx::set_window_title`),
    /// and the one last sent to the window from it.
    built_title: Option<String>,
    view_title: Option<String>,
    /// How many frames were built, to see whether an event changed anything.
    builds: u64,
    /// Whether the window's title bar was last made dark.
    dark_sent: Option<bool>,
    /// The app's handle, given to each frame's [`Cx`].
    handle: AppHandle<S>,
    attrs: WindowAttributes,
    /// The window's size limits from its content (`App::layout_limits`).
    limits: app_limits::Limits,
    /// Its placement, kept across runs (`App::remember_window`).
    placement: app_placement::Memory,
    scale: ScaleFactor,
    // Optional GPU (or other) rasterizer used in place of the software renderer
    // to turn each frame's `Scene` into the `Pixmap` that is presented. Lets a
    // GPU backend (stipple::gpu) drive on-screen present through the `Surface` seam
    // without stipple depending on it. `None` = software rasterization.
    frame_renderer: Option<FrameRenderer>,
    /// What draws the frames ([`App::renderer`]) and the GPU layer's state.
    gpu: app_gpu::PaneGpu,
    /// Whether the window can't be seen, and why ([`Event::Occluded`]).
    occlusion: app_occlusion::Occlusion,
    // Retained from the last frame build, for routing pointer events.
    tree: Option<LayoutNode>,
    handlers: Handlers<S>,
    /// What Back does, as the last build declared it (`Cx::on_back`).
    backs: Vec<crate::core::BackHandler<S>>,
    pressed: Option<ActionId>,
    // Where a press that hit no tap target went down, so its release can
    // still move focus (to a plain text field, say, or away). Cleared when
    // the press becomes a drag, a selection or a touch scroll.
    press_focus: Option<Point>,
    focused: Option<FocusId>,
    hovered: Option<ActionId>,
    // The latched drag: its id, its and its parent's bounds, the press point, and
    // whether it was laid out right to left.
    dragging: Option<(DragId, Rect, Rect, Point, bool)>,
    // A finger on a slider in a vertical scroll area: the drag is latched
    // but its handler waits until the finger's direction says it's the
    // slider's (sideways) and not the list's (up or down).
    drag_held: bool,
    // The text element currently being selected by a pointer drag.
    text_selecting: Option<TextPosId>,
    // The selection in read-only text (`Element::selectable`), whether a
    // pointer drag is extending it, and its context menu this frame.
    read_sel: app_select::SharedSelection,
    read_selecting: bool,
    // Editing text with a finger: the deferred tap, the selection handles
    // and the edit menu.
    text_touch: app_text_touch::TextTouch,
    select_menu: Option<crate::core::ContextId>,
    // Consecutive presses on text, for double-click (word) and triple-click
    // (line) selection.
    clicks: ClickCounter,
    // Set when state/focus/hover changed so the next build rebuilds the tree.
    dirty: bool,
    // Canvas invalidations and viewports whose content changed, not yet
    // presented; and whether the next present may skip rebuilding the view
    // because only those changed.
    canvas_pending: Vec<crate::core::CanvasInvalidation>,
    viewports_pending: Vec<ViewportId>,
    // Canvas scrolls not yet presented: the pixels to move in the frame on
    // screen before repainting (the software path), and the same moves for
    // the GPU renderer's canvas textures.
    canvas_blits: Vec<crate::core::FrameBlit>,
    canvas_scrolls: Vec<crate::core::CanvasScroll>,
    repaint_only: bool,
    // The tree + overlay state that is currently on screen, used as the diff
    // baseline so a present can be limited to the region that actually changed.
    presented: Option<LayoutNode>,
    // The full-window pixmap currently on screen (software path only). Retained
    // so a partial repaint can re-rasterize just the damaged rects into it and
    // present those, instead of rebuilding the whole frame's pixels.
    last_pixmap: Option<Pixmap>,
    // The hover/press highlights, fading between states, and the overlay alpha
    // each highlighted element was given in the frame just built and in the one
    // on screen (for damage).
    highlights: crate::core::highlight::Highlights,
    highlight_alphas: Vec<(ActionId, u8)>,
    painted_highlights: Vec<(ActionId, u8)>,
    // Whether the frame just built asked for another (something animates),
    // whether the view itself did (`Cx::request_frame`), and whether the
    // next present is an animation frame with nothing else changed, which
    // may skip the rebuild (see `app_frame`).
    animating: bool,
    view_animating: bool,
    redraw_at: Option<crate::platform::time::Instant>,
    anim_only: bool,
    // The theme the last frame was built with, and the cross-fade from the
    // frame on screen when it changes.
    built_theme: Option<Theme>,
    crossfade: crate::core::crossfade::CrossFade,
    painted_focused: Option<FocusId>,
    // What `Cx::memo` and `Cx::derive` keep from one build to the next.
    memo_cache: crate::core::MemoCache,
    // Per-container scroll offsets (vertical, logical px), adjusted by wheel
    // events and re-applied + clamped each frame by `apply_scroll`.
    scroll_offsets: std::collections::HashMap<crate::core::ScrollId, f64>,
    // Where each scroll container was in the frame built last (pages off
    // stage included), for its offset to follow it into the next.
    scroll_marks: crate::core::runtime::ScrollMarks,
    // Scroll requests from handlers (`Cx::scroll_requests`), applied to
    // `scroll_offsets` before the next build.
    scroll_requests: crate::core::ScrollRequests,
    // The scroll containers whose height the last build guessed
    // (`Cx::fit_scroll_height`): the next build is told how tall the layout
    // made them.
    scroll_fits: Vec<crate::core::ScrollId>,
    // Last pointer position, so a `Scroll` event (which carries only a delta)
    // can find the scroll container under the cursor.
    last_pointer: Point,
    // Touch gestures: scrolling and flings, long presses and pinches.
    touch: crate::core::touch::TouchGestures,
    // The origin of the touch scroller's clock.
    touch_epoch: crate::platform::time::Instant,
    // The timer that wakes the loop when a held finger becomes a long press.
    long_press_timer: Option<crate::core::TimerId>,
    // The scroll bars: hovered, dragged, overlay ones showing.
    scroll_bars: app_scroll_bar::ScrollBars,
    // Whether the frame just built has overlay layers (they hit-test first).
    overlay_active: bool,
    // The embedded viewport that currently holds input focus (set when its
    // content was last pressed), so keyboard input forwards to it until focus
    // moves elsewhere. `None` = the Stipple chrome owns keyboard focus.
    input_viewport: Option<ViewportId>,
    // The cursor last set on the window, so it is only changed on a change.
    cursor: CursorIcon,
    // What the window's input method was last told (`None`: disabled), so
    // `Window::set_ime` is only called on a change.
    ime_sent: Option<crate::platform::ImeState>,
    // The keyboard hints the window was last told, sent on a change.
    hints_sent: Option<crate::platform::InputHints>,
    // The fallback fonts' generation the window was last drawn with (see
    // `render::font::warm`): a newer one draws it again, in full.
    fonts_seen: u64,
    // The focused text field, caret and keyboard inset last scrolled into
    // view: it is scrolled again only when one of them changes, so the user
    // can scroll it away.
    revealed: Option<(FocusId, usize, u64)>,
    // A page key that moved the focused text area's caret: the area, and
    // how far below the top of its own lines the caret was, where the next
    // frame puts it again (see `reveal_caret`).
    page_anchor: Option<(FocusId, f64)>,
    // Whether secure keyboard entry was last turned on for a focused password
    // field.
    secure_sent: Option<crate::platform::PasswordFocus>,
    // The primary window: where drawn message boxes show.
    primary: bool,
    // While a drawn message box is up, the focus to give back when it goes.
    alert_return: Option<Option<FocusId>>,
    // With a modal overlay up, how many of the root's layers it and those
    // above it take, at the end: Tab stays among them (see `tab_focus`).
    modal_layers: Option<usize>,
    // Autofocus, focus asked for by key, and dialogs' default actions.
    focus_state: app_focus::FocusState<S>,
    // The element showing input-method composition text, so it can be told to
    // drop it when focus moves away mid-composition.
    preedit_owner: Option<FocusId>,
    // The focus last seen, and a number that changes when the focus goes to
    // another element (see `focus_serial`).
    focus_seen: (Option<FocusId>, u64),
    // Which Option keys the window was last told act as Meta.
    option_sent: crate::platform::OptionAsMeta,
    // The menus Stipple draws for this window: which is open and highlighted.
    menu_ui: std::rc::Rc<std::cell::RefCell<crate::widgets::menus::MenuUi>>,
    // The menu bar to draw at the top of the window, where the platform
    // shows no native one: every window has the app's menu bar.
    menu_bar: Option<MenuFn<S>>,
    // The menu bar last handed to this window as a native one, so it's only
    // rebuilt on a change.
    native_menu: Option<crate::platform::NativeMenuBar>,
    // The elements with a context menu in the frame just built, and their
    // menus.
    context_menus: Vec<(crate::core::ContextId, crate::core::Menu<S>)>,
    // The dismiss actions of the overlays' press-outside catchers.
    catchers: Vec<ActionId>,
    // Drag and drop: the drag over the window, its target, and in-app drags.
    dnd: app_dnd::DndState,
    // Raw pointer events: the buttons held, the element holding the capture
    // and the one hovered, and click counts.
    pointer: app_pointer::PointerTrack,
    // Interaction states and implicit transitions: the in-flight property
    // values by element identity, the elements whose look (or view) depends
    // on which states, whether the pointer is in the window, where the
    // primary press went down while it is down, whether focus last moved by
    // the keyboard, and the tappable elements and drop targets that draw
    // their own hover and drag-over looks.
    transitions: crate::core::transition::Transitions,
    // Enter, exit and layout animations, and the elements leaving.
    presence: crate::core::presence::Presence,
    // OS-drawn controls fading between their states' pictures.
    native_fades: crate::core::native_fade::NativeFades,
    // The OS controls shown live over the window (see `app_native_views`),
    // and whether its window hosts them.
    native_host: crate::core::native_host::NativeHost,
    hosts_native: bool,
    // A tap the app's view took on a live select (its id, and where):
    // the window opens the select's own menu before the next frame.
    os_select_tap: Option<(u64, Point)>,
    watch: crate::core::interact::Watch,
    pointer_in: bool,
    press_at: Option<Point>,
    /// Whether the focus shows its ring (CSS's `:focus-visible`): it was
    /// moved, or used, with the keyboard (or a gamepad), not a press.
    focus_visible: bool,
    /// Whether the last input was the keyboard's (or a gamepad's) rather
    /// than a press: a spatial group taking focus by itself shows it then.
    keyboard_led: bool,
    styled_actions: Vec<ActionId>,
    styled_drops: Vec<crate::core::DropId>,
    // Whether the window has
    // keyboard focus (see `Cx::window_focused`).
    window_focused: bool,
}

impl<S> std::fmt::Debug for App<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // `state` and the view closures are not required to be Debug.
        f.debug_struct("App")
            .field("theme", &self.theme)
            .field("windows", &self.panes.len())
            .finish_non_exhaustive()
    }
}

impl<S: 'static> Pane<S> {
    /// Create a pane for `view` with default window attributes.
    fn new(id: WindowId, view: ViewFn<S>, handle: AppHandle<S>) -> Self {
        Self {
            view,
            id,
            native: None,
            info: Default::default(),
            info_read: false,
            safe_area_read: false,
            built_title: None,
            view_title: None,
            builds: 0,
            dark_sent: None,
            handle,
            attrs: WindowAttributes::new(),
            limits: Default::default(),
            placement: Default::default(),
            scale: ScaleFactor::IDENTITY,
            frame_renderer: None,
            gpu: Default::default(),
            occlusion: Default::default(),
            tree: None,
            handlers: Handlers::default(),
            backs: Vec::new(),
            pressed: None,
            press_focus: None,
            focused: None,
            hovered: None,
            dragging: None,
            drag_held: false,
            text_selecting: None,
            read_sel: Default::default(),
            read_selecting: false,
            text_touch: Default::default(),
            select_menu: None,
            clicks: ClickCounter::default(),
            dirty: true,
            canvas_pending: Vec::new(),
            viewports_pending: Vec::new(),
            canvas_blits: Vec::new(),
            canvas_scrolls: Vec::new(),
            repaint_only: false,
            presented: None,
            last_pixmap: None,
            highlights: Default::default(),
            highlight_alphas: Vec::new(),
            painted_highlights: Vec::new(),
            animating: false,
            view_animating: false,
            redraw_at: None,
            anim_only: false,
            built_theme: None,
            crossfade: Default::default(),
            painted_focused: None,
            ime_sent: None,
            hints_sent: None,
            fonts_seen: 0,
            revealed: None,
            page_anchor: None,
            secure_sent: None,
            primary: false,
            alert_return: None,
            modal_layers: None,
            focus_state: Default::default(),
            preedit_owner: None,
            focus_seen: (None, 0),
            option_sent: Default::default(),
            memo_cache: Default::default(),
            scroll_offsets: std::collections::HashMap::new(),
            scroll_marks: Default::default(),
            scroll_requests: crate::core::ScrollRequests::default(),
            scroll_fits: Vec::new(),
            last_pointer: Point::new(0.0, 0.0),
            touch: Default::default(),
            touch_epoch: crate::platform::time::now(),
            long_press_timer: None,
            scroll_bars: Default::default(),
            overlay_active: false,
            input_viewport: None,
            cursor: CursorIcon::Default,
            menu_ui: Default::default(),
            menu_bar: None,
            native_menu: None,
            context_menus: Vec::new(),
            catchers: Vec::new(),
            dnd: Default::default(),
            pointer: Default::default(),
            transitions: Default::default(),
            presence: Default::default(),
            native_fades: Default::default(),
            native_host: Default::default(),
            hosts_native: false,
            os_select_tap: None,
            watch: Default::default(),
            pointer_in: false,
            press_at: None,
            focus_visible: false,
            keyboard_led: true,
            styled_actions: Vec::new(),
            styled_drops: Vec::new(),
            window_focused: true,
        }
    }
}

/// The font an [`App`] draws text with.
pub(crate) enum AppFont {
    /// The system's default, loaded on first use.
    System,
    /// One the app chose with [`App::font`].
    Set(Font),
    /// None: text isn't drawn ([`App::no_font`]).
    None,
}

impl AppFont {
    pub(crate) fn get(&self) -> Option<&Font> {
        match self {
            AppFont::System => system_font(),
            AppFont::Set(font) => Some(font),
            AppFont::None => None,
        }
    }
}

/// The system's default font, loaded once for every app in the process. When
/// there is none, says so once (text would otherwise just be missing).
fn system_font() -> Option<&'static Font> {
    static FONT: std::sync::OnceLock<Option<Font>> = std::sync::OnceLock::new();
    FONT.get_or_init(|| {
        let font = Font::system_default();
        if font.is_none() {
            log_warning(
                "stipple: no system font found, so text won't be drawn; \
                 load one with App::font (on the web, the font option of start)",
            );
        }
        font
    })
    .as_ref()
}

/// Report a problem the app can still run with: on the platform's log where
/// stderr goes nowhere (the browser console, Android's logcat), else stderr.
fn log_warning(msg: &str) {
    #[cfg(target_arch = "wasm32")]
    crate::platform::backend::web::log(msg, true);
    #[cfg(target_os = "android")]
    crate::platform::backend::android::log(msg);
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    eprintln!("{msg}");
}

impl<S: 'static> App<S> {
    /// Create an app from initial `state` and a primary-window `build` closure.
    pub fn new(state: S, build: impl FnMut(&S, &mut Cx<'_, S>) -> Element + 'static) -> Self {
        let handle = AppHandle::new();
        Self {
            state,
            theme: Theme::light(),
            base_theme: Theme::light(),
            theme_fn: None,
            font: AppFont::System,
            panes: vec![{
                let mut pane = Pane::new(WindowId::PRIMARY, Box::new(build), handle.clone());
                pane.primary = true;
                pane
            }],
            viewport_content: HashMap::new(),
            viewport_input: None,
            handle,
            menu: None,
            menu_in_window: false,
            native_menu_unsupported: false,
            menu_app_name: None,
            native_popup_unsupported: false,
            alt_armed: false,
            tray: None,
            native_tray: None,
            lifecycle: Default::default(),
            instance: Default::default(),
            locale: Default::default(),
            clipboard: Default::default(),
            exit_on_last_closed: true,
            on_window_change: None,
            closing: Vec::new(),
            cross_drag: Default::default(),
            game: None,
            gamepad: None,
            gamepad_nav: None,
            network: None,
            game_player: None,
            media: None,
            renderer: Default::default(),
        }
    }

    /// A handle for changing the state from timers and other threads, once the
    /// app runs. See [`AppHandle`].
    pub fn handle(&self) -> AppHandle<S> {
        self.handle.clone()
    }

    /// The primary window's pane (index 0), which the builder methods and the
    /// single-window public API operate on. Always present.
    fn primary(&mut self) -> &mut Pane<S> {
        &mut self.panes[0]
    }

    /// Register an additional OS window with its own `view` onto the shared
    /// state, returning its id. Stipple opens every registered window once
    /// [`App::run`] starts. To open one while the app runs, use
    /// [`AppHandle::open_window`].
    ///
    /// Backends with a single window (iOS, Android, the web) show only the
    /// primary one.
    pub fn open_window(
        &mut self,
        attrs: WindowAttributes,
        view: impl FnMut(&S, &mut Cx<'_, S>) -> Element + 'static,
    ) -> WindowId {
        let id = self.handle.next_window_id();
        let mut pane = Pane::new(id, Box::new(view), self.handle.clone());
        pane.attrs = attrs;
        pane.gpu.choice = self.renderer;
        pane.menu_bar = self.menu.clone();
        self.panes.push(pane);
        id
    }

    /// Whether closing the last window ends the app (the default). With
    /// `false` the app keeps running with no window on screen (the last one
    /// is hidden rather than destroyed), say for a tray icon or for the
    /// macOS habit of staying open; [`AppHandle::open_window`] opens new
    /// windows and [`AppHandle::exit`] ends it.
    pub fn exit_on_last_window_closed(mut self, exit: bool) -> Self {
        self.exit_on_last_closed = exit;
        self
    }

    /// Call `f` with the window's id and what is now known of it whenever a
    /// window moves, resizes, or is maximized, minimized, restored or made
    /// fullscreen (see [`WindowInfo`](crate::platform::WindowInfo)). It may
    /// change the state, and every window re-renders. Views can instead read
    /// [`Cx::window_info`], and anything else
    /// [`AppHandle::window_info`].
    pub fn on_window_change(
        mut self,
        f: impl FnMut(&mut S, WindowId, &crate::platform::WindowInfo) + 'static,
    ) -> Self {
        self.on_window_change = Some(Box::new(f));
        self
    }

    /// Set the font used to render text. Without one the app uses the
    /// system's default sans-serif face ([`Font::system_default`]), loaded
    /// when the first frame is laid out; on the web, the font the page passed
    /// to `start` (see [`web_app!`]).
    pub fn font(mut self, font: Font) -> Self {
        self.font = AppFont::Set(font);
        self
    }

    /// Draw no text at all: text elements are laid out as zero-size and not
    /// painted. For pixel tests that must not depend on the fonts a machine
    /// has installed; [`font`](Self::font) undoes it.
    pub fn no_font(mut self) -> Self {
        self.font = AppFont::None;
        self
    }

    /// Route frame rasterization through a custom renderer — e.g. a GPU backend
    /// (`stipple::gpu`) that turns each frame's [`Scene`] into a [`Pixmap`] on the
    /// GPU, which is then presented through the platform [`Surface`]. This wires
    /// GPU rendering into the live present path without stipple depending on any
    /// GPU crate. Without it, frames are rasterized on the CPU.
    pub fn render_with(
        mut self,
        renderer: impl FnMut(&Scene, Color, ScaleFactor) -> Pixmap + 'static,
    ) -> Self {
        self.primary().frame_renderer = Some(Box::new(renderer));
        self
    }

    /// Choose what draws the frames: the CPU, or the platform's GPU API
    /// (see [`Renderer`](crate::render::Renderer) and `docs/gpu.md`). The
    /// environment variable `STIPPLE_RENDERER` overrides it. A renderer set
    /// with [`render_with`](Self::render_with) takes precedence over both.
    pub fn renderer(mut self, renderer: crate::render::Renderer) -> Self {
        self.renderer = renderer;
        for pane in &mut self.panes {
            pane.gpu.choice = renderer;
        }
        self
    }

    /// Set the window title.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.primary().attrs.title = title.into();
        self
    }

    /// Say what the app is: its identifier, name, version and build number,
    /// for where the OS can't tell (Windows and Linux, and macOS outside an
    /// app bundle; a bundle's or Android package's own values win). Desktop
    /// app directories are named after the id, and Wayland windows carry it
    /// as their app id. Same as
    /// [`platform::set_app_info`], which takes
    /// effect at once. See `docs/os-integration.md`.
    ///
    /// ```
    /// use stipple::prelude::*;
    /// use stipple::platform::AppInfo;
    /// let app = App::new((), |_: &(), cx: &mut Cx<()>| {
    ///     label(cx, "Hello")
    /// })
    /// .app_info(AppInfo::new("org.example.Hello").name("Hello").version(env!("CARGO_PKG_VERSION")));
    /// ```
    pub fn app_info(self, info: crate::platform::AppInfo) -> Self {
        crate::platform::set_app_info(info);
        self
    }

    /// Set the initial logical window size.
    pub fn logical_size(mut self, size: Size) -> Self {
        self.primary().attrs.logical_size = size;
        self
    }

    /// Set the smallest logical size the user can resize the window to. The
    /// window is also no smaller than its content needs (see
    /// [`layout_limits`](Self::layout_limits)): this is a floor under that,
    /// per side.
    pub fn min_size(mut self, size: Size) -> Self {
        self.primary().attrs.min_size = Some(size);
        self
    }

    /// Set the largest logical size the user can resize the window to: a
    /// ceiling over the size the content has a use for (see
    /// [`layout_limits`](Self::layout_limits)), but never under the
    /// smallest size.
    pub fn max_size(mut self, size: Size) -> Self {
        self.primary().attrs.max_size = Some(size);
        self
    }

    /// Whether the window's size follows its content's layout (`true`, the
    /// default): the window is no smaller than the content fits in without
    /// overflowing (fixed widths, text that doesn't wrap, padding and gaps;
    /// a scroll container or a child that shrinks counts at its own
    /// minimum), and no larger than the content has a use for where that is
    /// finite (every child of a column fixed in height and none growing,
    /// say). The limits follow the view as it changes, the window grows or
    /// shrinks into them, and [`min_size`](Self::min_size) and
    /// [`max_size`](Self::max_size) narrow them further. `false` leaves the
    /// window's size to those two alone. Windows opened with
    /// [`WindowAttributes`] have the same switch. See `docs/layout.md`.
    ///
    /// ```
    /// use stipple::prelude::*;
    /// let app = App::new((), |_: &(), cx: &mut Cx<()>| label(cx, "Hello"))
    ///     .layout_limits(false)
    ///     .min_size(Size::new(200.0, 100.0));
    /// ```
    pub fn layout_limits(mut self, on: bool) -> Self {
        self.primary().attrs.layout_limits = on;
        self
    }

    /// Open the window at its content's natural size (`true`) instead of
    /// [`logical_size`](Self::logical_size): as wide as its text is
    /// unwrapped and as tall as the content is at that width, a scroll
    /// container at its content's full length, kept within the window's
    /// limits. `false` by default.
    ///
    /// ```
    /// use stipple::prelude::*;
    /// let app = App::new((), |_: &(), cx: &mut Cx<()>| label(cx, "Hello"))
    ///     .natural_size(true);
    /// ```
    pub fn natural_size(mut self, on: bool) -> Self {
        self.primary().attrs.natural_size = on;
        self
    }

    /// Bring the window back where the user left it last time: its
    /// position (not on Wayland, which keeps positions from apps), its size
    /// and whether it was maximized, saved under `key` in the app's config
    /// directory as the window changes. A position on a monitor that isn't
    /// there any more comes back onto one that is, a size larger than the
    /// monitor shrinks to it, and the size is never under the window's
    /// minimum (its own, or its content's: see
    /// [`layout_limits`](Self::layout_limits)). The first run opens as the
    /// other options say. Call [`app_info`](Self::app_info) first: the
    /// config directory is named after the app's id. Other windows take
    /// [`WindowAttributes::remember`]. See `docs/window-lifecycle.md`.
    ///
    /// ```no_run
    /// use stipple::prelude::*;
    /// let app = App::new((), |_: &(), cx: &mut Cx<()>| label(cx, "Hello"))
    ///     .logical_size(Size::new(800.0, 600.0))
    ///     .remember_window("main");
    /// ```
    pub fn remember_window(mut self, key: impl Into<String>) -> Self {
        self.primary().attrs.remember = Some(key.into());
        self
    }

    /// Open the window maximized.
    pub fn maximized(mut self, maximized: bool) -> Self {
        self.primary().attrs.maximized = maximized;
        self
    }

    /// Open the window fullscreen.
    pub fn fullscreen(mut self, fullscreen: bool) -> Self {
        self.primary().attrs.fullscreen = fullscreen;
        self
    }

    /// Draw edge to edge on a phone (`true`): under the status bar, the
    /// notch or Dynamic Island, the home indicator and Android's navigation
    /// bar, which go transparent, with their icons light or dark to suit
    /// what the app draws under them. The view then keeps its controls clear
    /// of them with [`Cx::safe_area`](crate::core::Cx::safe_area) (or
    /// [`safe_area`](crate::widgets::safe_area) around them), while a
    /// photo, a map or a camera's preview runs under the bars;
    /// [`navigation_bar`](crate::widgets::navigation_bar) and
    /// [`toasts`](crate::widgets::toasts) keep clear by themselves.
    ///
    /// `false`, the default: the app gets the safe area only, and the
    /// theme's background fills around it (the safe area then reads zero).
    /// Honored on iOS and Android; desktops and the web always give the app
    /// the whole window. See `docs/layout.md`.
    pub fn edge_to_edge(mut self, on: bool) -> Self {
        self.primary().attrs.edge_to_edge = on;
        self
    }

    /// Let a phone or tablet turn the app only these ways (all of them by
    /// default, as far as the bundle's `Info.plist` or manifest allow):
    /// `Orientations::PORTRAIT` for an app that only stands upright.
    /// [`AppHandle::set_orientations`](crate::core::AppHandle::set_orientations)
    /// changes it while the app runs. iOS's `supportedInterfaceOrientations`
    /// (an iPad app that allows multitasking turns every way regardless) and
    /// Android's `setRequestedOrientation`; desktops and the web ignore it.
    pub fn orientations(mut self, set: crate::platform::Orientations) -> Self {
        self.primary().attrs.orientations = Some(set);
        self
    }

    /// Set the window icon from a straight-alpha RGBA image (on macOS, the
    /// application's Dock icon). See [`WindowAttributes::icon`].
    pub fn icon(mut self, icon: Pixmap) -> Self {
        self.primary().attrs.icon = Some(icon);
        self
    }

    /// Let what is behind the primary window show through wherever the app
    /// paints translucently: give the theme a translucent
    /// `palette.background` (say 85% alpha) and the desktop shows through it.
    /// See [`WindowAttributes::transparent`] and `docs/windows-and-cursors.md`.
    pub fn transparent(mut self, on: bool) -> Self {
        self.primary().attrs.transparent = on;
        self
    }

    /// Blur what shows through the primary window, where the system can;
    /// turns on [`transparent`](Self::transparent). See
    /// [`WindowAttributes::blur`].
    pub fn blur(mut self, on: bool) -> Self {
        let attrs = &mut self.primary().attrs;
        attrs.blur = on;
        attrs.transparent |= on;
        self
    }

    /// Show HDR video as HDR in the primary window where the display can:
    /// on a display that shows light past SDR white (EDR on macOS and iOS,
    /// HDR on Windows), with the GPU renderer, PQ and HLG pictures are tone
    /// mapped to what the display shows rather than to SDR white, and
    /// everything else is drawn as it is on an SDR display. See
    /// [`WindowAttributes::hdr`] and `docs/video.md`, *HDR output*.
    ///
    /// ```
    /// use stipple::prelude::*;
    /// use stipple::render::Renderer;
    /// let app = App::new((), |_: &(), cx: &mut Cx<()>| label(cx, "Hello"))
    ///     .renderer(Renderer::Gpu)
    ///     .hdr(true);
    /// ```
    pub fn hdr(mut self, on: bool) -> Self {
        self.primary().attrs.hdr = on;
        self
    }

    /// Declare the application's menu bar, as a function of the state: it is
    /// rebuilt as the state changes, so labels and enabled and checked states
    /// follow it. Picking an item (or pressing its shortcut, from any window)
    /// runs its action against the state.
    ///
    /// macOS shows it as the native menu bar, with the standard application
    /// menu (About, Hide, Quit) in front; Windows as each window's native
    /// menu bar; elsewhere Stipple draws it across the top of every window.
    /// An item made with [`MenuItem::for_window`](crate::core::MenuItem::for_window)
    /// learns which window it was picked from. See `docs/menus.md`.
    ///
    /// ```
    /// use stipple::prelude::*;
    /// struct Doc { dirty: bool }
    /// let app = App::new(Doc { dirty: true }, |_: &Doc, cx: &mut Cx<Doc>| {
    ///     label(cx, "Hello")
    /// })
    /// .menu(|doc: &Doc| {
    ///     MenuBar::new().menu(
    ///         Menu::new("&File").item(
    ///             MenuItem::new("&Save", |d: &mut Doc| d.dirty = false)
    ///                 .shortcut(Shortcut::cmd('s'))
    ///                 .enabled(doc.dirty),
    ///         ),
    ///     )
    /// });
    /// ```
    pub fn menu(mut self, menu: impl Fn(&S) -> crate::core::MenuBar<S> + 'static) -> Self {
        let menu: MenuFn<S> = std::rc::Rc::new(menu);
        for pane in &mut self.panes {
            pane.menu_bar = Some(menu.clone());
        }
        self.menu = Some(menu);
        self
    }

    /// Give the app a tray icon: a status item on macOS, a notification-area
    /// icon on Windows, a `StatusNotifierItem` on Linux (which needs a desktop
    /// that hosts one). Like [`menu`](App::menu), `tray` is a function of the
    /// state, called again as it changes; its menu's picks and its click
    /// action run against the state. Not shown on iOS, Android or the web.
    /// See `docs/os-integration.md`.
    ///
    /// ```
    /// use stipple::prelude::*;
    /// struct State { muted: bool }
    /// let app = App::new(State { muted: false }, |_: &State, cx: &mut Cx<State>| {
    ///     label(cx, "Hello")
    /// })
    /// .tray(|s: &State| {
    ///     Tray::new("My App").menu(
    ///         Menu::new("").item(MenuItem::new("&Mute", |s: &mut State| s.muted = !s.muted).checked(s.muted)),
    ///     )
    /// });
    /// ```
    pub fn tray(mut self, tray: impl Fn(&S) -> crate::core::Tray<S> + 'static) -> Self {
        self.tray = Some(std::rc::Rc::new(tray));
        self
    }

    /// Draw the menus in the window, as on Linux, even on macOS and Windows
    /// where the platform would show native ones: the menu bar, and the
    /// context menus (which are otherwise the system's popup menus there).
    /// For menus in a custom theme's colors.
    pub fn menu_bar_in_window(mut self, in_window: bool) -> Self {
        self.menu_in_window = in_window;
        self
    }

    /// Set the active theme. Changing themes while the app runs (the system's
    /// look with [`Theme::native`], or [`theme_with`](Self::theme_with))
    /// cross-fades the window over [`THEME_FADE`](crate::core::THEME_FADE).
    pub fn theme(mut self, theme: Theme) -> Self {
        self.base_theme = theme;
        self.refresh_theme();
        self
    }

    /// Derive the active theme from the state, for an app that switches
    /// themes itself (a dark-mode toggle, say). `theme` gets the state and the
    /// theme set with [`theme`](Self::theme) (kept up to date with the system
    /// when that's [`Theme::native`]), and runs before every build; when the
    /// theme it returns changes, the window cross-fades to it.
    ///
    /// ```no_run
    /// use stipple::prelude::*;
    ///
    /// struct State {
    ///     dark: Option<bool>, // None: follow the system
    /// }
    ///
    /// fn view(state: &State, cx: &mut Cx<State>) -> Element {
    ///     button(cx, "Toggle dark mode")
    ///         .on_tap(cx, |s| s.dark = Some(!s.dark.unwrap_or(false)))
    /// }
    ///
    /// App::new(State { dark: None }, view)
    ///     .theme(Theme::native())
    ///     .theme_with(|state: &State, system: &Theme| match state.dark {
    ///         Some(true) => Theme::dark(),
    ///         Some(false) => Theme::light(),
    ///         None => *system,
    ///     })
    ///     .run();
    /// ```
    pub fn theme_with(mut self, theme: impl Fn(&S, &Theme) -> Theme + 'static) -> Self {
        self.theme_fn = Some(std::rc::Rc::new(theme));
        self.refresh_theme();
        self
    }

    /// Recompute the theme views see from the base theme and the state.
    fn refresh_theme(&mut self) {
        self.theme = match &self.theme_fn {
            Some(f) => f(&self.state, &self.base_theme),
            None => self.base_theme,
        };
        // Unless the app fixed it, the UI reads in its language's direction.
        if self.theme.follows_locale {
            self.theme.layout_direction = self.ui_direction();
        }
    }

    /// Override the DPI scale used for off-screen rendering (default 1×).
    pub fn scale(mut self, scale: ScaleFactor) -> Self {
        self.primary().scale = scale;
        self
    }

    /// Access the current state.
    pub fn state(&self) -> &S {
        &self.state
    }

    /// Change the current state, as a handler would (for tests and scripted
    /// input): every window rebuilds from it.
    pub fn state_mut(&mut self) -> &mut S {
        for pane in &mut self.panes {
            pane.dirty = true;
        }
        &mut self.state
    }

    /// Seed the content for an embedded [`viewport`](Element::viewport) at build
    /// time (builder form of [`set_viewport_content`](App::set_viewport_content)).
    pub fn viewport_content(mut self, id: ViewportId, content: Pixmap) -> Self {
        self.viewport_content
            .insert(id, crate::core::ViewportContent::Pixels(content));
        self
    }

    /// Register (or replace) the externally-rendered `content` for the viewport
    /// `id`. After each frame is rasterized, this content — which should be sized
    /// to the viewport's physical extent — is composited over the viewport's
    /// placeholder. This is the CPU content path; a GPU backend imports a shared
    /// texture (dma-buf / `IOSurface` / shared handle) into the same rect
    /// instead. Marks every window dirty so the change is presented next frame.
    ///
    /// While the app runs, use
    /// [`AppHandle::set_viewport_content`](crate::core::AppHandle::set_viewport_content)
    /// (from any thread): only the viewport's area is presented.
    pub fn set_viewport_content(&mut self, id: ViewportId, content: Pixmap) {
        self.set_viewport(id, crate::core::ViewportContent::Pixels(content));
    }

    /// Show the external `image` in the viewport `id`: a buffer in another
    /// API's memory (a content process's `dma-buf` or `IOSurface`, a DXGI
    /// shared handle, an `AHardwareBuffer`; see
    /// [`ExternalImage`](crate::render::ExternalImage)), sized to the
    /// viewport's physical extent. A GPU renderer imports it as a texture
    /// without a copy; the software renderer reads it on the CPU and blits
    /// it as it does [`set_viewport_content`](Self::set_viewport_content)'s
    /// pixels. A new frame is a new image (even of the same buffer): a
    /// renderer keeps what it imported for an image as long as the image
    /// lives.
    ///
    /// While the app runs, use
    /// [`AppHandle::set_viewport_external`](crate::core::AppHandle::set_viewport_external).
    pub fn set_viewport_external(
        &mut self,
        id: ViewportId,
        image: std::sync::Arc<crate::render::ExternalImage>,
    ) {
        self.set_viewport(id, crate::core::ViewportContent::External(image));
    }

    fn set_viewport(&mut self, id: ViewportId, content: crate::core::ViewportContent) {
        self.viewport_content.insert(id, content);
        for pane in &mut self.panes {
            pane.dirty = true;
            pane.viewports_pending.push(id);
        }
    }

    /// Remove any registered content for the viewport `id` (reverting it to the
    /// placeholder). Marks every window dirty.
    pub fn clear_viewport_content(&mut self, id: ViewportId) {
        if self.viewport_content.remove(&id).is_some() {
            for pane in &mut self.panes {
                pane.dirty = true;
                pane.viewports_pending.push(id);
            }
        }
    }

    /// Take the canvas invalidations and viewport content queued on the
    /// [`AppHandle`] and hand them to every window. Returns whether there
    /// were any.
    fn pump_content(&mut self) -> bool {
        let canvases = self.handle.take_canvas_invalidations();
        let viewports = self.handle.take_viewport_content();
        if canvases.is_empty() && viewports.is_empty() {
            return false;
        }
        for (id, content) in viewports {
            match content {
                Some(content) => {
                    self.viewport_content.insert(id, content);
                }
                None => {
                    self.viewport_content.remove(&id);
                }
            }
            for pane in &mut self.panes {
                pane.viewports_pending.push(id);
            }
        }
        for pane in &mut self.panes {
            pane.canvas_pending.extend(canvases.iter().copied());
        }
        true
    }

    /// Forward input that lands in an embedded [`viewport`](Element::viewport) to
    /// `sink` instead of routing it to the Stipple chrome. The sink receives the
    /// target [`ViewportId`] and a [`ViewportEvent`] (pointer press/release/move,
    /// wheel, or — while the viewport holds input focus — keys) in viewport-local
    /// coordinates, so a sandboxed content process can handle it. Pressing a
    /// viewport's content gives it keyboard focus (dropping any Stipple focus)
    /// until a press lands elsewhere. Typically the sink feeds the content
    /// process, which renders a new frame and calls
    /// [`set_viewport_content`](App::set_viewport_content).
    pub fn on_viewport_input(
        mut self,
        sink: impl FnMut(ViewportId, ViewportEvent) + 'static,
    ) -> Self {
        self.viewport_input = Some(Box::new(sink));
        self
    }

    /// If `pos` lands in a viewport and an input sink is registered, forward the
    /// pointer transition `kind` to it (in viewport-local coordinates) and return
    /// `true` — the event is consumed by the embedded content. A `Down` also
    /// gives the viewport keyboard focus (dropping any Stipple focus).
    fn try_forward_pointer(&mut self, idx: usize, pos: Point, kind: PointerKind) -> bool {
        if self.viewport_input.is_none() {
            return false;
        }
        let Some(tree) = self.panes[idx].tree.as_ref() else {
            return false;
        };
        let Some((id, bounds)) = viewport_at(tree, pos) else {
            return false;
        };
        // Through any transform on the way to it.
        let at = crate::core::local_point(tree, &|n| viewport_is(n, id), pos).unwrap_or(pos);
        let local = Point::new(at.x - bounds.min_x(), at.y - bounds.min_y());
        let event = match kind {
            PointerKind::Down(button) => {
                self.panes[idx].input_viewport = Some(id);
                self.panes[idx].move_focus(&mut self.state, None);
                ViewportEvent::PointerDown { local, button }
            }
            PointerKind::Up(button) => ViewportEvent::PointerUp { local, button },
            PointerKind::Move => ViewportEvent::PointerMove { local },
        };
        if let Some(sink) = self.viewport_input.as_mut() {
            sink(id, event);
        }
        true
    }

    /// If `pos` lands in a viewport with an input sink, forward a wheel scroll of
    /// `dy` logical pixels (viewport-local) and return `true` (consumed).
    fn try_forward_wheel(&mut self, idx: usize, pos: Point, dy: f64) -> bool {
        if self.viewport_input.is_none() {
            return false;
        }
        let Some(tree) = self.panes[idx].tree.as_ref() else {
            return false;
        };
        let Some((id, bounds)) = viewport_at(tree, pos) else {
            return false;
        };
        // Through any transform on the way to it.
        let at = crate::core::local_point(tree, &|n| viewport_is(n, id), pos).unwrap_or(pos);
        let local = Point::new(at.x - bounds.min_x(), at.y - bounds.min_y());
        if let Some(sink) = self.viewport_input.as_mut() {
            sink(id, ViewportEvent::Wheel { local, delta_y: dy });
        }
        true
    }

    /// If a viewport currently holds input focus (its content was last pressed),
    /// forward keyboard `input` to it and return `true` (consumed). The Stipple
    /// chrome doesn't see the key.
    fn try_forward_key(&mut self, idx: usize, input: KeyInput) -> bool {
        let Some(id) = self.panes[idx].input_viewport else {
            return false;
        };
        if let Some(sink) = self.viewport_input.as_mut() {
            sink(id, ViewportEvent::Key(input));
            true
        } else {
            false
        }
    }
}

/// A build of the view, laid out with its overlays, not yet taken for the
/// frame: what [`Pane::build_frame`] may throw away and build again.
struct Laid {
    tree: LayoutNode,
    /// The control a drawn message box gives the focus to.
    alert_focus: Option<FocusId>,
    /// The heights the view built scroll containers' content for, and the
    /// widths of the ones it built only part of sideways.
    fits: Vec<(crate::core::ScrollId, f64)>,
    width_fits: Vec<(crate::core::ScrollId, f64)>,
    /// The elements with enter, exit or layout animations.
    presence: HashMap<crate::core::ElementKey, crate::core::presence::PresenceSpec>,
    focus_requests: Vec<crate::core::runtime::FocusRequest>,
    /// The view asked for another frame.
    frame_requested: bool,
    /// The scroll containers whose offsets the view read.
    read: Vec<crate::core::ScrollId>,
    /// Built again: the scrolls the first build asked for.
    asked: Vec<(crate::core::ScrollId, f64)>,
}

impl Laid {
    /// Whether the layout gave a container whose height (or width) the
    /// build guessed another: the view is built again for the one it has.
    fn refit(&self) -> bool {
        // (A NaN guess only asked for the size.)
        let off = |id, guessed: f64, side: fn(Rect) -> f64| {
            !guessed.is_nan()
                && crate::core::find_scroll(&self.tree, id)
                    .is_some_and(|n| (side(n.bounds) - guessed).abs() > 0.5)
        };
        self.fits.iter().any(|&(id, h)| off(id, h, Rect::height))
            || self
                .width_fits
                .iter()
                .any(|&(id, w)| off(id, w, Rect::width))
    }
}

impl<S: 'static> Pane<S> {
    /// Rasterize a built `scene` into a `Pixmap` — through the custom
    /// [`render_with`](App::render_with) renderer if set, else the software path.
    fn rasterize(&mut self, scene: Scene, theme: &Theme, scale: ScaleFactor) -> Pixmap {
        let bg = theme.palette.background;
        if let Some(pixmap) = self.gpu_rasterize(&scene, bg, scale) {
            return pixmap;
        }
        match self.frame_renderer.as_mut() {
            Some(render) => render(&scene, bg, scale),
            None => {
                let renderer = SoftwareRenderer::new().background(bg);
                if let Some(mut target) = self.last_pixmap.take().filter(|p| {
                    p.size().pixel_count() != 0
                        && p.size() == scale.to_physical(scene.logical_size())
                }) {
                    renderer.render_into(&scene, &mut target);
                    target
                } else {
                    renderer.render(scene, scale)
                }
            }
        }
    }

    /// Composite registered embedded content over each viewport's placeholder in
    /// `pixmap`. For every viewport in the laid-out tree with content registered
    /// for its id, blit that content — assumed sized to the viewport's physical
    /// extent — at the viewport's physical top-left. A straight replace over the
    /// placeholder the scene painted; the CPU analog of a GPU backend sampling an
    /// imported content texture into the rect.
    fn composite_viewports(
        &self,
        pixmap: &mut Pixmap,
        content: &HashMap<ViewportId, crate::core::ViewportContent>,
        scale: ScaleFactor,
    ) {
        if content.is_empty() {
            return;
        }
        let Some(tree) = self.tree.as_ref() else {
            return;
        };
        let mut views = Vec::new();
        collect_viewports(tree, &mut views);
        let s = scale.get();
        for (id, bounds) in views {
            if let Some(src) = content.get(&id) {
                // A viewport moved by a transform has its content moved with
                // it; scaled, rotated or faded content isn't (yet) — it's
                // blitted unscaled at the moved top-left.
                let at = crate::core::node_to_window(tree, &|n| viewport_is(n, id))
                    .map_or(bounds.origin, |(_, m, _)| m.apply(bounds.origin));
                let x = (at.x * s).round().max(0.0) as u32;
                let y = (at.y * s).round().max(0.0) as u32;
                if let Some(src) = src.pixels() {
                    pixmap.blit(&src, x, y);
                }
            }
        }
    }

    /// Build the element tree for the current state, lay it out to fill the
    /// window, retain the layout tree + handlers for event routing, and return
    /// the painted [`Scene`].
    ///
    /// The view reads some of what the window keeps by the handles it hands
    /// out as it builds (scroll offsets, drop targets' states), which the
    /// frame before may have given other elements. When the build laid out
    /// shows it read one that moved, or fitted a container to a height the
    /// layout didn't give it, it is thrown away and the frame built again at
    /// once, with what it reads by this build's handles: once, so a view
    /// that keeps moving them builds twice at most, the rest showing in the
    /// next frame. Nothing of the first build is drawn, and what it changed
    /// that is kept from frame to frame (transitions, the open menu) is put
    /// back first; what it asked for (focus, scrolls) is kept.
    fn build_frame(&mut self, state: &mut S, theme: &Theme, font: Option<&Font>) -> Scene {
        let serial = self.focus_serial();
        let blur = self.blur_handler();
        let theme = *theme; // Theme is Copy; avoids borrowing through `theme` in `cx`.
        // Scroll containers that overflow keep a gutter for a classic bar.
        crate::core::scroll_bar::set_gutter(theme.scroll_bar.gutter());
        // The frame's time, which every build of it is built at, and the
        // animation timeline (`None` where there's no clock).
        let time = crate::platform::frame::elapsed().unwrap_or_default();
        let now = crate::platform::frame::now().map(|_| time);
        for (id, offset) in self.scroll_requests.take() {
            self.scroll_offsets.insert(id, offset.max(0.0));
        }
        // Drop targets' drag-over states, eased to this frame's time.
        self.dnd.fades.update(self.dnd.over, now);
        let drops = self.dnd.fades.states(now);
        // Keyed elements' interaction states, from where they were on screen.
        let states = self.interactions();
        // What a first build changes that a second one must start from as
        // it was.
        let (menu, select_menu) = (self.menu_ui.borrow().root, self.select_menu);
        let seed = Seed {
            drops: drops.iter().copied().collect(),
            ..Seed::default()
        };
        let mut laid = self.lay_out_view(state, &theme, font, &states, &seed, time);
        let mut reads = self.follow_reads(&laid.tree, &laid.read, &seed, &drops);
        let mut refit = laid.refit();
        if reads.moved || refit {
            let asked = self.scroll_requests.take();
            let again = self.reseed(&laid.tree, &laid.fits, &reads, asked);
            self.transitions.rollback();
            self.menu_ui.borrow_mut().root = menu;
            self.select_menu = select_menu;
            // Focus asked for is kept (by key: the same element's in either
            // build); the second build asking again does no harm.
            let mut focus = std::mem::take(&mut laid.focus_requests);
            laid = self.lay_out_view(state, &theme, font, &states, &again, time);
            focus.append(&mut laid.focus_requests);
            laid.focus_requests = focus;
            reads = self.follow_reads(&laid.tree, &laid.read, &again, &drops);
            refit = laid.refit();
            laid.asked = again.asked;
        }
        // Still moved (or still not the height): the next frame.
        let later = reads.moved || refit;
        let scene = self.finish_frame(laid, reads.scrolls, later, &theme, font, now);
        // Focus follows keyed controls through reordering. Only a real
        // change in the final layout dispatches callbacks.
        if self.window_focused && self.focus_serial() != serial {
            self.notify_focus(state, blur);
        }
        scene
    }

    /// Build the view and lay it out (with the overlays), with what it reads
    /// by handle from `seed` (see [`build_frame`](Self::build_frame)): the
    /// part of a frame that is built again when the view read by handles
    /// that moved. What it keeps on `self` the next build overwrites, but
    /// for the transitions (rolled back) and the menu the context menu is
    /// followed in (put back).
    fn lay_out_view(
        &mut self,
        state: &S,
        theme: &Theme,
        font: Option<&Font>,
        states: &HashMap<crate::core::ElementKey, crate::core::Interaction>,
        seed: &Seed,
        time: std::time::Duration,
    ) -> Laid {
        let theme = *theme;
        let mut cx = Cx::with_handle(&theme, self.handle.clone());
        cx.set_frame_time(time);
        cx.set_window_size(self.layout_size());
        cx.set_memo_cache(std::mem::take(&mut self.memo_cache));
        // Memoized subtrees that are reused carry their handlers over.
        cx.set_previous_handlers(std::mem::take(&mut self.handlers));
        let offsets = seed.offsets.as_ref().unwrap_or(&self.scroll_offsets);
        cx.set_scroll_state(offsets.clone(), self.scroll_requests.clone());
        if let Some(sizes) = &seed.viewports {
            cx.set_scroll_viewports(sizes.clone());
        } else if !self.scroll_fits.is_empty()
            && let Some(tree) = self.tree.as_ref()
        {
            let sizes = self
                .scroll_fits
                .iter()
                .filter_map(|&id| Some((id, crate::core::find_scroll(tree, id)?.bounds.size)))
                .collect();
            cx.set_scroll_viewports(sizes);
        }
        cx.set_drop_states(seed.drops.clone());
        cx.set_interactions(states.clone());
        // The view's safe area ends where the keyboard starts.
        let mut info = self.info;
        info.safe_area.bottom = (info.safe_area.bottom - info.keyboard_inset).max(0.0);
        cx.set_window(self.id, info, self.window_focused);
        cx.set_pointer_locked(self.pointer.locked);
        let mut element = (self.view)(state, &mut cx);
        // Remote images this build didn't show stop waiting to load.
        crate::widgets::remote_images_built(self.id, cx.build_id());
        let fits = cx.take_scroll_fits();
        let width_fits = cx.take_scroll_width_fits();
        let follows_window = cx.window_size_read();
        self.info_read = cx.window_info_read();
        self.safe_area_read = cx.safe_area_read();
        self.built_title = cx.take_window_title();
        self.builds += 1;
        // The menus Stipple draws: the menu bar above the view, and the open
        // bar menu or context menu as overlays above everything else.
        match self.menu_bar.clone() {
            Some(menu) => {
                let bar = menu(state);
                element = crate::widgets::menus::with_bar(
                    &mut cx,
                    &theme,
                    &bar,
                    &self.menu_ui,
                    element,
                    self.info.fullscreen,
                );
            }
            None => {
                let mut ui = self.menu_ui.borrow_mut();
                if matches!(ui.root, Some(crate::widgets::menus::MenuRoot::Bar(_)))
                    || ui.bar_focus.is_some()
                {
                    ui.close();
                }
            }
        }
        // The context menu of selectable text (Copy, Select All).
        let selected = self.selected_text();
        let was_select = self.select_menu;
        self.select_menu = Some(app_select::register_menu(&mut cx, &self.read_sel, selected));
        // The edit menu a touch screen shows over a field's selection.
        self.text_touch.declare_menu(&mut cx, &theme);
        self.context_menus = cx.take_context_menus();
        // The open context menu is its element's, wherever that is now.
        self.follow_context_menu(&element, cx.overlays(), was_select);
        crate::widgets::menus::context(&mut cx, &theme, &self.context_menus, &self.menu_ui);
        // A message box drawn in the window, over everything else.
        let alert_focus =
            crate::widgets::alert::overlay(&mut cx, &theme, &self.handle, self.primary);
        // The animation timeline, or `None` where there's no clock.
        let now = crate::platform::frame::now().map(|_| cx.frame_time());
        let frame_requested = cx.frame_requested();
        self.redraw_at = cx.frame_deadline();
        let read = cx.take_scroll_read();
        self.memo_cache = cx.take_memo_cache();
        let mut overlays = cx.take_overlays();
        self.dnd.queried = cx.take_drop_queried();
        let queried = cx.take_interaction_queried();
        self.backs = cx.take_back_handlers();
        let focus_requests = cx.take_focus_requests();
        self.focus_state.defaults = cx.take_default_actions();
        self.focus_state.submitting = cx.submitting_fields();
        self.handlers = cx.into_handlers();
        // Lower the tree: give elements their identities, apply the overrides
        // of the states they're in, and animate what changed.
        self.transitions.begin(now);
        let mut resolver = crate::core::interact::Resolver {
            states,
            transitions: &mut self.transitions,
            watch: Default::default(),
            styled_actions: Vec::new(),
            styled_drops: Vec::new(),
            presence: Default::default(),
            anchors: self.presence.anchors(),
        };
        // Overlays leaving are drawn under the node holding the layers.
        let layered = resolver.anchors.contains(&crate::core::ElementKey::LAYERS);
        resolver.resolve(&mut element, crate::core::ElementKey::root(0));
        let layer_keys = crate::core::ElementKey::layers(&overlays);
        for (spec, key) in overlays.iter_mut().zip(&layer_keys) {
            resolver.resolve(&mut spec.content, *key);
        }
        let mut watch = std::mem::take(&mut resolver.watch);
        self.styled_actions = std::mem::take(&mut resolver.styled_actions);
        self.styled_drops = std::mem::take(&mut resolver.styled_drops);
        let mut presence = std::mem::take(&mut resolver.presence);
        for (key, states) in queried {
            watch.add(key, crate::core::Interaction::DYNAMIC, states);
        }
        self.watch = watch;

        let size = self.layout_size();
        let win = Rect::from_xywh(0.0, 0.0, size.width, size.height);
        // A right-to-left theme mirrors the view and its overlays.
        let dir = theme.layout_direction;
        let rtl = dir.is_rtl();
        let main = layout_with_direction(&element, win, font, dir);
        // The window's size limits follow the view's.
        self.limits
            .measure(element, &self.attrs, size.width, follows_window, font);

        // Compose the main tree with any floating overlay layers under one
        // routable/paintable root: each overlay (with a scrim behind a modal
        // one) is a later child, so it paints on top and hit-tests first.
        let mut modal_layers = None;
        let mut tree = if overlays.is_empty() && !layered {
            main
        } else {
            let mut roots = Vec::with_capacity(overlays.len() * 2 + 1);
            roots.push(main);
            let mut modal_from = None;
            for spec in &overlays {
                // A full-window catcher behind the overlay: a dark scrim for a
                // modal, or an invisible click-catcher for a non-modal that wants
                // outside-press dismissal. Either way it carries the dismiss
                // action and blocks clicks from reaching the tree below.
                if spec.modal || spec.dismiss.is_some() {
                    let mut catcher = Element::boxed(BoxStyle {
                        fill: spec.modal.then(|| Color::rgba(0, 0, 0, 0x80)),
                        radius: 0.0,
                        border: None,
                    })
                    .width(size.width)
                    .height(size.height);
                    catcher.action = spec.dismiss;
                    // The plain arrow over the scrim, not the tap target's hand
                    // or whatever lies beneath.
                    catcher.cursor = Some(CursorIcon::Default);
                    let mut node = layout_with_direction(&catcher, win, font, dir);
                    // A scrim fades out with its overlay.
                    if spec.modal {
                        crate::core::presence::scrim(&spec.content, &mut node, &mut presence);
                    }
                    roots.push(node);
                }
                let mut m = measure(&spec.content, size, font);
                // Right to left, popups are placed in a mirrored frame (x from
                // the window's right edge): a menu opens leftwards from the
                // pointer, a submenu left of its item, a dropdown lines up with
                // its button's right edge. `At` and `Center` stay as they are.
                let flip_x = |x: f64| if rtl { size.width - x } else { x };
                let flip = |r: Rect| {
                    if rtl {
                        Rect::from_xywh(size.width - r.max_x(), r.min_y(), r.width(), r.height())
                    } else {
                        r
                    }
                };
                let origin = match spec.anchor {
                    Anchor::At(p) => p,
                    Anchor::Center => Point::new(
                        ((size.width - m.width) / 2.0).max(0.0),
                        ((size.height - m.height) / 2.0).max(0.0),
                    ),
                    Anchor::Popup(p) => {
                        let p = Point::new(flip_x(p.x), p.y);
                        // Flip left or up when the menu would cross the edge.
                        let x = if p.x + m.width > size.width && p.x - m.width >= 0.0 {
                            p.x - m.width
                        } else {
                            p.x.min(size.width - m.width)
                        };
                        let y = if p.y + m.height > size.height && p.y - m.height >= 0.0 {
                            p.y - m.height
                        } else {
                            p.y.min(size.height - m.height)
                        };
                        Point::new(x.max(0.0), y.max(0.0))
                    }
                    Anchor::RightOf(id) => match roots.iter().find_map(|r| find_action(r, id)) {
                        Some(node) => {
                            let b = flip(node.bounds);
                            // Line the first row up with the item: back off the
                            // panel's padding.
                            let inset = 4.0;
                            let x =
                                if b.max_x() + m.width > size.width && b.min_x() - m.width >= 0.0 {
                                    b.min_x() - m.width
                                } else {
                                    b.max_x().min(size.width - m.width)
                                };
                            let y = (b.min_y() - inset).min(size.height - m.height);
                            Point::new(x.max(0.0), y.max(0.0))
                        }
                        None => Point::new(0.0, 0.0),
                    },
                    Anchor::Below(_) | Anchor::BelowFocus(_) => match match spec.anchor {
                        Anchor::BelowFocus(id) => {
                            roots.iter().find_map(|r| crate::core::find_focus(r, id))
                        }
                        Anchor::Below(id) => roots.iter().find_map(|r| find_action(r, id)),
                        _ => None,
                    } {
                        Some(node) => {
                            let b = flip(node.bounds);
                            m.width = m.width.max(b.width());
                            let below = b.max_y() + 2.0;
                            let y = if below + m.height > size.height
                                && b.min_y() - 2.0 - m.height >= 0.0
                            {
                                b.min_y() - 2.0 - m.height
                            } else {
                                below
                            };
                            let x = b.min_x().min(size.width - m.width).max(0.0);
                            Point::new(x, y)
                        }
                        None => Point::new(0.0, 0.0),
                    },
                    Anchor::Aligned {
                        horizontal,
                        vertical,
                        margin,
                    } => {
                        let place = |align, free: f64| match align {
                            crate::core::Align::Center => (free / 2.0).max(0.0),
                            crate::core::Align::End => (free - margin).max(0.0),
                            crate::core::Align::Start | crate::core::Align::Stretch => margin,
                        };
                        Point::new(
                            place(horizontal, size.width - m.width),
                            place(vertical, size.height - m.height),
                        )
                    }
                    Anchor::Inset {
                        horizontal,
                        vertical,
                        insets,
                    } => {
                        let place = |align, free: f64, start: f64, end: f64| match align {
                            crate::core::Align::Center => {
                                (start + (free - start - end) / 2.0).max(0.0)
                            }
                            crate::core::Align::End => (free - end).max(0.0),
                            crate::core::Align::Start | crate::core::Align::Stretch => start,
                        };
                        Point::new(
                            place(horizontal, size.width - m.width, insets.left, insets.right),
                            place(vertical, size.height - m.height, insets.top, insets.bottom),
                        )
                    }
                };
                let origin = match spec.anchor {
                    Anchor::At(_) | Anchor::Center => origin,
                    _ if rtl => Point::new(size.width - origin.x - m.width, origin.y),
                    _ => origin,
                };
                let bounds = Rect::from_xywh(origin.x, origin.y, m.width, m.height);
                if spec.modal {
                    modal_from = Some(roots.len());
                }
                roots.push(layout_with_direction(&spec.content, bounds, font, dir));
            }
            modal_layers = modal_from.map(|i| roots.len() - i);
            let mut layers = LayoutNode::container(win, roots);
            layers.key = Some(crate::core::ElementKey::LAYERS);
            layers
        };
        // (Its root holds layers, some of them maybe only leaving.)
        self.overlay_active = !overlays.is_empty() || layered;
        self.catchers = overlays
            .iter()
            .filter(|o| o.modal || o.dismiss.is_some())
            .filter_map(|o| o.dismiss)
            .collect();
        // Buttons and the other controls a tap activates take keyboard focus.
        crate::core::promote_tap_focus(&mut tree, &self.catchers);
        self.modal_layers = modal_layers;
        Laid {
            tree,
            alert_focus,
            fits,
            width_fits,
            presence,
            focus_requests,
            frame_requested,
            read,
            asked: Vec::new(),
        }
    }

    /// Take the build laid out (`laid`) for the frame: follow what the
    /// window keeps by handle into it (the scroll containers went as
    /// `scrolls` says), apply the scrolls and the focus it asked for,
    /// animate what enters, leaves and moves, and paint it, at `now`. With
    /// `later`, the view is built again next frame.
    fn finish_frame(
        &mut self,
        laid: Laid,
        scrolls: crate::core::runtime::ScrollMoves,
        later: bool,
        theme: &Theme,
        font: Option<&Font>,
        now: Option<std::time::Duration>,
    ) -> Scene {
        let theme = *theme;
        let Laid {
            mut tree,
            alert_focus,
            fits,
            presence,
            focus_requests,
            frame_requested,
            asked,
            ..
        } = laid;
        let modal_layers = self.modal_layers;
        let drop_now = now;
        let size = self.layout_size();
        self.transitions.end();
        // A new theme cross-fades from the frame on screen (which the next
        // present replaces whole).
        if self.built_theme.is_some_and(|built| built != theme)
            && let Some(shown) = self.last_pixmap.take()
        {
            let length = crate::anim::motion_duration(crate::core::THEME_FADE);
            self.crossfade.start(shown, now, length);
        }
        self.built_theme = Some(theme);
        self.crossfade.advance(now);
        app_select::stamp(&mut tree, &self.read_sel, self.select_menu, &theme);
        // What the window keeps by handle (the focus, the press, the drag,
        // the scroll offsets…) goes to the same elements' handles in this
        // frame, found by their identities: not to whatever got the same
        // numbers.
        self.note_focus_inside();
        let followed = self.follow_handles(&tree, scrolls);
        // A replacement can take the old numeric id during autofocus.
        if followed.lost_focus {
            self.focus_serial();
        }
        // Focus goes into a drawn message box while it's up, and back after.
        match alert_focus {
            Some(target) => {
                let order = crate::core::tab_focus::tab_order(&tree, modal_layers, self.focused);
                if !self.focused.is_some_and(|f| order.contains(&f)) {
                    self.alert_return.get_or_insert(self.focused);
                    self.focused = Some(target);
                }
            }
            None => {
                if let Some(back) = self.alert_return.take() {
                    self.focused = back;
                }
            }
        }
        // Scrolls the build itself asked for (a list revealing a row, or
        // following rows appended at its end) show in this frame, which was
        // built for them: a first build's that was built again too.
        for (id, offset) in asked.into_iter().chain(self.scroll_requests.take()) {
            self.scroll_offsets.insert(id, offset.max(0.0));
        }
        // Apply (and clamp) scroll-container offsets to the laid-out tree before
        // painting, so the retained tree matches what's drawn for event routing.
        crate::core::apply_scroll(&mut tree, &mut self.scroll_offsets);
        self.scroll_fits = fits.into_iter().map(|(id, _)| id).collect();
        self.reveal_caret(&mut tree, font);
        self.stamp_text_touch(&mut tree, font);
        // Elements entering, leaving (drawn from the last frame's tree while
        // they do) and moving to where the layout put them.
        let old = self.tree.as_ref();
        let offsets = &self.scroll_offsets;
        self.presence
            .update(&mut tree, &presence, old, offsets, now, size);
        // Where the scroll containers are, pages off stage included, before
        // those lose their handles: the next frame's offsets follow them.
        self.scroll_marks = crate::core::runtime::ScrollMarks::of(&tree);
        // Off-stage subtrees (pages behind the shown one) were laid out and
        // scrolled; nothing draws, hits or reads them from here on.
        if crate::core::presence::retire_offstage(&mut tree, self.focused) {
            self.focused = None;
        }
        // Focus the view asked for, and autofocus elements that appeared.
        let refocused = self.apply_focus(&tree, focus_requests) | followed.lost_focus;
        if refocused {
            // Moved by the app: its ring shows if the keyboard was in use.
            self.focus_visible = self.keyboard_led;
        }
        // What this frame put under a pointer at rest (a scroll, content
        // that grew or shrank) is hovered, as after a move there.
        let rehover = self.rest_hover(&tree, &theme);
        // The scroll bars of the containers whose content overflows.
        self.stamp_scroll_bars(&mut tree, &theme, now);
        // A spatial group (a game's menu) takes focus when nothing in the
        // active layers has it, so the arrows and a gamepad start there.
        let entered = crate::core::tab_focus::spatial_entry(&tree, modal_layers, self.focused);
        if let Some(first) = entered {
            self.focused = Some(first);
            // Its ring shows unless a press (a tap) was the last input.
            self.focus_visible = self.keyboard_led;
        }
        // A press-outside catcher covers the window: it takes clicks but
        // shows no hover or press highlight.
        let lit = |id: Option<ActionId>| id.filter(|id| !self.catchers.contains(id));
        let (hovered, pressed) = (lit(self.hovered), lit(self.pressed));
        crate::core::mark_native_states(&mut tree, hovered, pressed, self.focused);
        self.native_fades.update(&mut tree, &theme.motion, now);
        self.update_highlights(&theme, now);
        // The drop targets an acceptable drag is over or just left, fading
        // with their drag-over level, unless their view draws its own look.
        self.dnd.highlight = crate::app_dnd::highlighted(&self.dnd.fades.states(drop_now), |id| {
            !self.dnd.queried.contains(&id) && !self.styled_drops.contains(&id)
        });
        // The last build of the frame decides when this view needs
        // rebuilding. Leave an earlier timer or another window's wake alone.
        if let Some(at) = self.redraw_at
            && crate::platform::wake::deadline().is_none_or(|d| at < d)
        {
            crate::platform::wake::set_deadline(Some(at));
        }
        self.view_animating = frame_requested;
        self.animating = frame_requested
            || self.highlights.animating(now)
            || self.dnd.fades.animating(drop_now)
            || self.crossfade.active()
            || self.transitions.animating()
            || self.presence.animating()
            || self.native_fades.animating()
            || self.touch.flinging()
            || self.scroll_bars.animating(&theme, now);
        if self.animating {
            crate::platform::frame::request();
        }
        self.plan_native_views(&mut tree);
        self.tree = Some(tree);
        self.dirty = false;
        // The states the view was built from came from the frame before:
        // under a pointer at rest, this one may change them.
        let rehover = rehover | self.rest_states();
        if entered.is_some() || refocused || later || rehover {
            // Built before it had focus: again, with its focused look (or,
            // where the frame was built twice already, for the height a
            // container turned out to have, or with what the view read by
            // handles that moved again, or with the states of what came
            // under the pointer).
            self.dirty = true;
            crate::platform::frame::request();
        }
        self.paint_scene(&theme, font)
    }

    /// Paint the laid-out tree (`self.tree`) with what is drawn over it: the
    /// hover and press highlights, the drop target, the focus ring and caret.
    fn paint_scene(&self, theme: &Theme, font: Option<&Font>) -> Scene {
        let mut scene = Scene::new(self.attrs.logical_size);
        scene.set_scale(self.scale.get());
        let Some(tree) = self.tree.as_ref() else {
            return scene;
        };
        let size = self.attrs.logical_size;
        let window = Rect::from_xywh(0.0, 0.0, size.width, size.height);
        // The focus ring and caret, over the focused element.
        let focus = |scene: &mut Scene| {
            if let Some(fid) = self.focused {
                crate::core::paint_focus_look(
                    tree,
                    fid,
                    scene,
                    font,
                    (theme.palette.focus_ring, &theme.focus, self.focus_visible),
                    theme.palette.text,
                    theme.palette.selection,
                );
                crate::core::paint_preedit(tree, fid, scene, font, theme.palette.text);
            }
        };
        // With overlays up, the ring is drawn with the layer the focus is
        // in, under the layers over it (a sheet, a popup, a scrim).
        let layered = self.overlay_active && tree.affine().is_none() && tree.opacity >= 1.0;
        let focus_layer = self.focused.filter(|_| layered).and_then(|f| {
            tree.children
                .iter()
                .position(|l| crate::core::find_focus(l, f).is_some())
        });
        match focus_layer {
            Some(at) => {
                for (i, layer) in tree.children.iter().enumerate() {
                    crate::core::paint_visible(layer, &mut scene, font, window);
                    if i == at {
                        focus(&mut scene);
                    }
                }
            }
            None => crate::core::paint_visible(tree, &mut scene, font, window),
        }
        let overlay = theme.palette.hover_overlay;
        for &(id, a) in &self.highlight_alphas {
            paint_hover(tree, id, &mut scene, Color { a, ..overlay });
        }
        for &(id, level) in &self.dnd.highlight {
            app_dnd::paint_drop_target(tree, id, &mut scene, theme, level);
        }
        if focus_layer.is_none() {
            focus(&mut scene);
        }
        self.text_touch.paint(&mut scene, theme);
        scene
    }

    /// Where the canvas invalidations and viewport content changes not yet
    /// presented are drawn in the window (logical pixels), and forget them.
    /// Canvas scrolls are kept for the present to move the pixels of
    /// ([`FrameBlit`](crate::core::FrameBlit)); `changed` is what else changed
    /// since the frame on screen, which mustn't move with them.
    fn take_content_damage(&mut self, changed: &[Rect]) -> Vec<Rect> {
        let canvases = std::mem::take(&mut self.canvas_pending);
        let viewports = std::mem::take(&mut self.viewports_pending);
        let Some(tree) = self.tree.as_ref() else {
            return Vec::new();
        };
        let mut over = self.overlays_drawn(tree);
        over.extend_from_slice(changed);
        let size = self.attrs.logical_size;
        let window = Rect::from_xywh(0.0, 0.0, size.width, size.height);
        let content = crate::core::content_damage(tree, &canvases, self.scale.get(), window, &over);
        let mut rects = content.repaint;
        self.canvas_blits.extend(content.blits);
        self.canvas_scrolls.extend(content.scrolls);
        for id in viewports {
            rects.extend(drawn_bounds(tree, &|n| viewport_is(n, id), 0.0));
        }
        rects
    }

    /// Where what is drawn over the tree is (logical pixels): the hover and
    /// drop-target highlights, the focus ring (just the band it's drawn in)
    /// and the selection handles.
    fn overlays_drawn(&self, tree: &LayoutNode) -> Vec<Rect> {
        let grow = |r: Rect, by: f64| {
            Rect::from_xywh(
                r.min_x() - by,
                r.min_y() - by,
                r.width() + 2.0 * by,
                r.height() + 2.0 * by,
            )
        };
        let mut out = Vec::new();
        for &(id, _) in &self.highlight_alphas {
            out.extend(drawn_bounds(tree, &|n| n.action == Some(id), 1.0));
        }
        for &(id, _) in &self.dnd.highlight {
            out.extend(drawn_bounds(tree, &|n| n.drop == Some(id), 2.0));
        }
        if let Some(id) = self.focused
            && let Some(b) = drawn_bounds(tree, &|n| n.focus == Some(id), 0.0)
        {
            let reach = self.built_theme.map_or(FOCUS_RING_MARGIN, |t| {
                t.focus.reach().max(FOCUS_RING_MARGIN)
            });
            // The ring reaches into the box by at most half its width.
            let inner = grow(b, -(reach + 2.0));
            if inner.width() > 0.0 && inner.height() > 0.0 {
                out.extend(crate::core::canvas_subtract(grow(b, reach + 1.0), inner));
            } else {
                out.push(grow(b, reach + 1.0));
            }
        }
        out.extend(self.text_touch.handles.iter().map(|h| h.drawn()));
        out
    }

    /// When only canvases or viewport content changed since the frame on
    /// screen (nothing asked for a rebuild), the frame painted again from the
    /// tree on screen, and the damage: just those areas. `None` when the view
    /// has to be rebuilt (or `force`d presents want a whole new frame).
    fn repaint(
        &mut self,
        theme: &Theme,
        font: Option<&Font>,
        force: bool,
    ) -> Option<(Scene, Damage)> {
        // An animation frame: only what moves, when that's all that changed.
        if std::mem::take(&mut self.anim_only)
            && !force
            && let Some(frame) = self.animation_frame(theme, font)
        {
            self.repaint_only = false;
            return Some(frame);
        }
        let repaint_only = std::mem::take(&mut self.repaint_only);
        if !repaint_only
            || force
            || self.dirty
            || self.animating
            || self.tree.is_none()
            || self.presented.is_none()
            || self.built_theme != Some(*theme)
        {
            return None;
        }
        let rects = self.take_content_damage(&[]);
        let damage = if rects.is_empty() && self.canvas_blits.is_empty() {
            Damage::None
        } else {
            Damage::Regions(crate::core::coalesce(rects))
        };
        Some((self.paint_scene(theme, font), damage))
    }

    /// Rasterize `scene` and present it on `surface` (`phys_size` physical
    /// pixels): only the `damage`d area when the frame on screen can be
    /// patched (the software path, an unchanged size, localized damage), the
    /// whole frame otherwise. `force` presents the whole frame regardless —
    /// for expose and resize, where the window's pixels were lost.
    #[allow(clippy::too_many_arguments)]
    fn present_scene(
        &mut self,
        scene: Scene,
        damage: Damage,
        theme: &Theme,
        viewport_content: &HashMap<ViewportId, crate::core::ViewportContent>,
        surface: &mut dyn Surface,
        phys_size: PhysicalSize,
        force: bool,
    ) {
        let scale = self.scale;
        // A theme cross-fade presents the whole window each frame, but
        // only re-rasterizes what changed underneath.
        let fading = self.crossfade.needs_full();
        // Canvas scrolls: pixels to move in the frame on screen.
        let blits = std::mem::take(&mut self.canvas_blits);
        let scrolls = std::mem::take(&mut self.canvas_scrolls);

        // Nothing changed since the last present: render nothing, upload
        // nothing. (Skips the whole rasterize, not just the upload.)
        if !force && damage.is_empty() && !fading && blits.is_empty() {
            app_dbg(format_args!("present: no damage"));
            return;
        }
        app_dbg(format_args!("present: {damage:?}"));

        surface.resize(phys_size);
        let bounds = Rect::from_xywh(0.0, 0.0, phys_size.width as f64, phys_size.height as f64);

        // Area repaint: re-rasterize only the damaged rects into the
        // retained pixmap and upload those. Requires the software path, a
        // localizable (non-forced, region) damage, and a retained pixmap
        // matching the current surface size.
        // Mid-fade, an unchanged view needs no rasterizing at all.
        let can_partial = !force
            && self.frame_renderer.is_none()
            && self.gpu_wanted().is_none()
            && (matches!(damage, Damage::Regions(_)) || (fading && damage.is_empty()))
            && self.last_pixmap.as_ref().map(Pixmap::size) == Some(phys_size);

        // The moved pixels, presented but not rasterized.
        let moved: Vec<Rect> = blits
            .iter()
            .filter_map(|b| {
                let [x0, y0, x1, y1] = b.dst;
                let r = Rect::from_xywh(x0 as f64, y0 as f64, (x1 - x0) as f64, (y1 - y0) as f64);
                r.intersection(bounds)
            })
            .collect();
        if can_partial {
            let regions = if damage.is_empty() {
                Vec::new()
            } else {
                damage.to_physical(scale, bounds)
            };
            if regions.is_empty() && moved.is_empty() && !fading {
                return; // damage fell entirely outside the surface
            }
            let s = scale.get();
            let renderer = SoftwareRenderer::new().background(theme.palette.background);
            let mut pixmap = self.last_pixmap.take().expect("checked by can_partial");
            for b in &blits {
                b.apply(&mut pixmap);
            }
            for r in &regions {
                let (pw, ph) = (r.width() as u32, r.height() as u32);
                if pw == 0 || ph == 0 {
                    continue;
                }
                // `regions` are integer device-pixel rects; the matching
                // logical view is exactly that rect divided by the scale, so
                // the sub-render lands 1:1 on the destination pixels.
                let view =
                    Rect::from_xywh(r.min_x() / s, r.min_y() / s, r.width() / s, r.height() / s);
                let sub = renderer.render_area(&scene, view, PhysicalSize::new(pw, ph));
                pixmap.blit(&sub, r.min_x() as u32, r.min_y() as u32);
            }
            // The area renders drew placeholders where viewports are: put
            // their content back over them (unchanged pixels elsewhere).
            if !regions.is_empty() {
                self.composite_viewports(&mut pixmap, viewport_content, scale);
            }
            let mut shown = regions;
            shown.extend(moved);
            match self.crossfade.compose(&pixmap) {
                // The blend changes everywhere: present all of it.
                Some(blend) => surface.present(&blend, &[]),
                None if fading => surface.present(&pixmap, &[]),
                None => surface.present(&pixmap, &shown),
            }
            self.last_pixmap = Some(pixmap);
        } else {
            // Full render: forced (expose/resize), GPU path, first frame, a
            // size change, or unlocalizable (`Damage::Full`) damage.
            self.gpu.damage = Some(app_gpu::canvas_damage(&damage, force));
            self.gpu.scrolls = scrolls;
            let mut pixmap = self.rasterize(scene, theme, scale);
            self.composite_viewports(&mut pixmap, viewport_content, scale);
            let regions = if force || fading {
                Vec::new()
            } else {
                let mut r = damage.to_physical(scale, bounds);
                r.extend(moved);
                r
            };
            // Mid-fade, show the blend; keep the frame itself, which the
            // fade and later partial repaints build on.
            let shown = self.crossfade.compose(&pixmap);
            surface.present(shown.as_ref().unwrap_or(&pixmap), &regions);
            self.last_pixmap = Some(pixmap);
        }
    }

    /// Compute the [`Damage`] of the frame just built (in `self.tree`) relative
    /// to what is currently on screen (`self.presented`), then adopt the new
    /// frame as the on-screen baseline.
    ///
    /// The tree diff localizes content changes. The hover highlight and focus
    /// ring paint *outside* the tree, so a change to either is localized
    /// separately: the union of the affected element's old and new bounds is
    /// merged into the damage (the focus rect is inflated to cover the ring
    /// stroke). The first frame, a root-size (resize) change, a floating-overlay
    /// frame, and any case where a referenced node can't be found all fall back
    /// to [`Damage::Full`].
    fn take_damage(&mut self) -> Damage {
        // Floating overlays are later children of the tree's root (the
        // layers), so the diff localizes them like the rest: one appearing or
        // going changes the root's children, which repaints the window.
        let hover_changed = self.highlight_alphas != self.painted_highlights;
        let focus_changed = self.focused != self.painted_focused;
        // The drop-target highlight is rare and short-lived: repaint it whole.
        let drop_changed = self.dnd.highlight != self.dnd.painted;

        let damage = match (&self.presented, &self.tree) {
            (Some(old), Some(new)) if !drop_changed && old.bounds == new.bounds => {
                let base = crate::core::diff_trees(old, new);
                match self.overlay_damage_rects(old, new, hover_changed, focus_changed) {
                    Some(rects) => merge_regions(base, rects),
                    None => Damage::Full, // a referenced node vanished; repaint all
                }
            }
            _ => Damage::Full,
        };
        // The selection handles, drawn over the tree.
        let damage = merge_regions(damage, self.text_touch.take_damage());
        // Canvases invalidated and viewport content changed since the last
        // present: the tree diff can't see those.
        let changed = match &damage {
            Damage::Regions(rects) => rects.clone(),
            _ => Vec::new(),
        };
        let content = self.take_content_damage(&changed);
        let damage = merge_regions(damage, content);
        self.presented = self.tree.clone();
        self.painted_highlights = self.highlight_alphas.clone();
        self.painted_focused = self.focused;
        self.dnd.painted = self.dnd.highlight.clone();
        damage
    }

    /// Logical rects whose hover-highlight or focus-ring overlay changed between
    /// the on-screen frame (`old`, carrying the `painted_*` ids) and the new
    /// frame (`new`, carrying the current ids). Returns the (possibly empty) set
    /// of rects, or `None` if a referenced node is missing — which the caller
    /// treats as [`Damage::Full`].
    fn overlay_damage_rects(
        &self,
        old: &LayoutNode,
        new: &LayoutNode,
        hover_changed: bool,
        focus_changed: bool,
    ) -> Option<Vec<Rect>> {
        let mut rects = Vec::new();
        if hover_changed {
            // Every element whose highlight changed, where it was and where it is.
            let (was, is) = (&self.painted_highlights, &self.highlight_alphas);
            for &(id, a) in was {
                if !is.contains(&(id, a)) {
                    rects.push(drawn_bounds(old, &|n| n.action == Some(id), 0.0)?);
                }
            }
            for &(id, a) in is {
                if !was.contains(&(id, a)) {
                    rects.push(drawn_bounds(new, &|n| n.action == Some(id), 0.0)?);
                }
            }
        }
        if focus_changed {
            // The focus ring is a 2px stroke centered on the bounds, so inflate
            // to cover the half that sits outside (plus a safety margin), or
            // as far as the theme's ring and glow reach.
            let margin = self.built_theme.map_or(FOCUS_RING_MARGIN, |t| {
                t.focus.reach().max(FOCUS_RING_MARGIN)
            });
            if let Some(id) = self.painted_focused {
                rects.push(drawn_bounds(old, &|n| n.focus == Some(id), margin)?);
            }
            if let Some(id) = self.focused {
                rects.push(drawn_bounds(new, &|n| n.focus == Some(id), margin)?);
            }
        }
        Some(rects)
    }

    /// Build, paint, and rasterize the next frame, returning the [`Pixmap`] and
    /// the [`Damage`] (changed region, in logical pixels) relative to the
    /// previously returned frame. The first call always reports [`Damage::Full`].
    fn render_frame(
        &mut self,
        state: &mut S,
        theme: &Theme,
        font: Option<&Font>,
        content: &HashMap<ViewportId, crate::core::ViewportContent>,
    ) -> (Pixmap, Damage) {
        let scene = self.build_frame(state, theme, font);
        let scale = self.scale;
        let mut pixmap = self.rasterize(scene, theme, scale);
        self.composite_viewports(&mut pixmap, content, scale);
        let mut damage = self.take_damage();
        // Drawn whole: canvas scrolls are only more damage.
        let moved: Vec<Rect> = std::mem::take(&mut self.canvas_blits)
            .iter()
            .map(|b| b.logical(scale.get()))
            .collect();
        self.canvas_scrolls.clear();
        damage = merge_regions(damage, moved);
        // Mid-fade, the frame is the blend, and all of it changes.
        if self.crossfade.needs_full() {
            damage = Damage::Full;
        }
        let shown = self
            .crossfade
            .compose(&pixmap)
            .unwrap_or_else(|| pixmap.clone());
        self.last_pixmap = Some(pixmap);
        (shown, damage)
    }

    /// Build the [accessibility tree](crate::core::accessibility_tree) for the
    /// current frame, or `None` until one has been built.
    fn accessibility_tree(&self) -> Option<crate::core::AccessNode> {
        self.tree.as_ref().map(|t| {
            crate::core::a11y::accessibility_tree_at(t, self.focused, &self.scroll_offsets)
        })
    }

    fn ensure_tree(&mut self, state: &mut S, theme: &Theme, font: Option<&Font>) {
        if self.tree.is_none() || self.dirty {
            let _ = self.build_frame(state, theme, font);
        }
    }

    /// Each identified element's interaction states in the frame on screen.
    fn interactions(&self) -> HashMap<crate::core::ElementKey, crate::core::Interaction> {
        let Some(tree) = self.tree.as_ref() else {
            return HashMap::new();
        };
        let inputs = crate::core::interact::Inputs {
            pointer: self.pointer_in.then_some(self.last_pointer),
            press: self.press_at.map(|_| self.pointer.press_path.as_slice()),
            focused: self.focused,
            focus_visible: self.focus_visible,
            drag_source: self.dnd.source,
            drag: self.dragging.map(|d| d.0),
            drop_over: self.dnd.over.map(|(id, accepted, _)| (id, accepted)),
        };
        crate::core::interact::collect(tree, &inputs)
    }

    /// After input: if an interaction state that an element's look or the
    /// view depends on changed, mark the window for a rebuild. Returns
    /// whether it did.
    fn refresh_interactions(&mut self) -> bool {
        if self.watch.is_empty() || !self.watch.changed(&self.interactions()) {
            return false;
        }
        self.dirty = true;
        true
    }

    /// Route a completed click at `pos` (logical pixels): update keyboard focus
    /// to the focusable under the cursor (if any), then dispatch the hit
    /// element's tap handler. Returns `true` if a tap handler ran or focus
    /// moved (either needs a repaint).
    fn click_at(&mut self, state: &mut S, theme: &Theme, font: Option<&Font>, pos: Point) -> bool {
        self.ensure_tree(state, theme, font);
        // With a bar menu open, a click on another title switches menus (and on
        // its own title closes it) instead of landing on the dismiss catcher.
        if let Some(index) = self.menu_title_at(pos) {
            self.menu_ui.borrow_mut().toggle_bar(index);
            self.dirty = true;
            return true;
        }
        let overlays = self.overlay_active;
        let focused = self.focused;
        let (hit, foc) = self
            .tree
            .as_ref()
            .map(|t| {
                // A press inside an overlay (or on its dismiss catcher) leaves
                // focus where it was unless it lands on a focusable there.
                let (layer, main) = press_layer(t, overlays, pos);
                let foc = focus_at(layer, pos);
                (
                    hit_test(layer, pos),
                    if main { foc } else { foc.or(focused) },
                )
            })
            .unwrap_or((None, None));

        // Clicking moves focus (to the focusable under the cursor, or away),
        // unless what was pressed keeps it (a toolbar button for an editor).
        let keeps = hit.is_some_and(|id| {
            self.tree
                .as_ref()
                .and_then(|t| crate::core::find_action(t, id))
                .and_then(|n| n.semantics.as_ref())
                .is_some_and(|s| s.keep_focus)
        });
        let refocused = !keeps && foc != self.focused;
        if refocused {
            self.move_focus(state, foc);
            self.dirty = true;
        }
        self.pressed_focus();
        let ran = match hit {
            Some(id) => {
                crate::core::set_pointer_position(pos, None);
                let ran = self.handlers.dispatch(id, state);
                if ran {
                    self.dirty = true;
                }
                ran
            }
            None => false,
        };
        // A focus change repaints too (the focus ring, the keyboard).
        ran || refocused
    }

    /// Route a secondary (right) click at `pos` to the context handler under the
    /// cursor, passing the click position (so it can open a context menu there).
    /// Returns `true` if a handler ran.
    fn context_at(
        &mut self,
        state: &mut S,
        theme: &Theme,
        font: Option<&Font>,
        pos: Point,
    ) -> bool {
        self.ensure_tree(state, theme, font);
        let Some(tree) = self.tree.as_ref() else {
            return false;
        };
        // A right-click inside a menu or dialog looks there; one on a
        // non-modal overlay's catcher (outside an open menu) closes the menu
        // and looks in the main tree; a modal scrim blocks it.
        let (id, catcher) = crate::app_touch::context_target(tree, self.overlay_active, pos);
        self.select_for_menu(font, pos);
        let closed = catcher && self.menu_ui.borrow().root.is_some();
        if closed {
            self.menu_ui.borrow_mut().close();
            self.dirty = true;
        }
        let Some(id) = id else {
            return closed;
        };
        if self.context_menus.iter().any(|(m, _)| *m == id) {
            self.menu_ui.borrow_mut().open_context(id, pos, false);
        }
        self.handlers.dispatch_context(id, pos, state);
        self.dirty = true;
        true
    }

    /// Open the context menu of the element under the pointer (or of the
    /// focused element or the nearest element around it that has one, below
    /// the focused element) from the keyboard: the Menu key or Shift+F10.
    /// Returns whether one opened.
    fn context_by_key(&mut self, state: &mut S, theme: &Theme, font: Option<&Font>) -> bool {
        self.ensure_tree(state, theme, font);
        let Some(tree) = self.tree.as_ref() else {
            return false;
        };
        let main = if self.overlay_active {
            match tree.children.first() {
                Some(main) => main,
                None => return false,
            }
        } else {
            tree
        };
        let pos = self.last_pointer;
        let hit = context_at(main, pos)
            .map(|id| (id, pos))
            .or_else(|| focus_context(main, self.focused?));
        let Some((id, at)) = hit else {
            return false;
        };
        if self.context_menus.iter().any(|(m, _)| *m == id) {
            self.menu_ui.borrow_mut().open_context(id, at, true);
        }
        self.handlers.dispatch_context(id, at, state);
        self.dirty = true;
        true
    }

    /// The tap target at `pos`: in the topmost layer there, so a press inside
    /// an overlay never falls through to its catcher or the tree below.
    fn tap_at(&self, pos: Point) -> Option<ActionId> {
        let tree = self.tree.as_ref()?;
        hit_test(press_layer(tree, self.overlay_active, pos).0, pos)
    }

    /// With a bar menu open, the menu bar title under `pos`, if any.
    fn menu_title_at(&self, pos: Point) -> Option<usize> {
        let ui = self.menu_ui.borrow();
        if !matches!(ui.root, Some(crate::widgets::menus::MenuRoot::Bar(_))) {
            return None;
        }
        let tree = self.tree.as_ref()?;
        ui.title_actions().position(|id| {
            let at = crate::core::local_point(tree, &|n| n.action == Some(id), pos);
            find_action(tree, id).is_some_and(|n| at.is_some_and(|p| n.bounds.contains(p)))
        })
    }

    /// Whether the focused element edits text, so editing shortcuts (Ctrl+C,
    /// Ctrl+Z…) go to it before the menu bar's.
    fn focused_is_editable(&self) -> bool {
        self.focus_edits() || self.has_read_selection()
    }

    /// Deliver committed `text` to the focused element. Returns `true` if a
    /// focused key handler consumed it.
    fn type_text(&mut self, state: &mut S, theme: &Theme, font: Option<&Font>, text: &str) -> bool {
        self.send_key(state, theme, font, KeyInput::Text(text.to_string()))
    }

    /// Deliver an editing key (backspace, arrows, …) to the focused element.
    fn press_key(
        &mut self,
        state: &mut S,
        theme: &Theme,
        font: Option<&Font>,
        input: KeyInput,
    ) -> bool {
        self.send_key(state, theme, font, input)
    }

    /// How many lines a page is in the focused element ([`KeyInput::PageDown`],
    /// [`KeyInput::PageUp`]):
    /// as many as it shows of its text, its height less the inset above its
    /// text (taken again below) over a line's height, at least one (a text
    /// area shows its lines in a scroll container of its own: its height);
    /// a single-line field shows one. An element with no caret of Stipple's
    /// (an editor of its own) is taken to show its height in lines of the
    /// theme's text.
    fn page_lines(&self, theme: &Theme, font: Option<&Font>) -> usize {
        let (Some(tree), Some(id)) = (self.tree.as_ref(), self.focused) else {
            return 1;
        };
        let caret = crate::core::focused_caret(tree, Some(id), font);
        let (line, shown) = match (caret, crate::core::entry_leaf(tree, id)) {
            (Some((caret, field, _)), Some(leaf)) => {
                let own = crate::core::find_focus(tree, id).and_then(crate::core::held_scroll);
                match own {
                    Some(lines) => (caret.height(), lines.bounds.height()),
                    None => {
                        let inset = (leaf.text_rect().min_y() - field.min_y()).max(0.0);
                        (caret.height(), field.height() - 2.0 * inset)
                    }
                }
            }
            _ => match crate::core::find_focus(tree, id) {
                Some(node) => (
                    font.map_or(theme.font_size, |f| f.line_height(theme.font_size)),
                    node.bounds.height(),
                ),
                None => return 1,
            },
        };
        if line > 0.0 && shown > 0.0 {
            ((shown / line + 1e-6).floor() as usize).max(1)
        } else {
            1
        }
    }

    fn send_key(
        &mut self,
        state: &mut S,
        theme: &Theme,
        font: Option<&Font>,
        input: KeyInput,
    ) -> bool {
        self.ensure_tree(state, theme, font);
        // Selected read-only text takes copying and selecting keys.
        if self.select_key(&input) {
            return true;
        }
        let Some(id) = self.focused else {
            return self.enter_spatial(state, &document_as_line(input));
        };
        // Ctrl+Home and its kin go to the ends of text whose caret they
        // move; any other element (a log, which only selects) takes them as
        // Home and End.
        let input = if self.focus_moves_caret() {
            input
        } else {
            document_as_line(input)
        };
        // Moving about or pressing with the keys shows where the focus is.
        if matches!(
            input,
            KeyInput::Up
                | KeyInput::Down
                | KeyInput::Left
                | KeyInput::Right
                | KeyInput::Home
                | KeyInput::End
                | KeyInput::DocumentStart
                | KeyInput::DocumentEnd
                | KeyInput::ParagraphStart
                | KeyInput::ParagraphEnd
                | KeyInput::PageDown
                | KeyInput::PageUp
                | KeyInput::Enter
        ) || crate::core::tab_focus::activates(&input)
        {
            self.keyed_focus();
        }
        // A page key that moves no caret scrolls a page, around whatever
        // has focus; the element gets the key too.
        let paged = self.page_scroll(state, theme, font, id, &input);
        // In a spatial group (a game's menu), the arrows move focus by where
        // the controls are.
        if self
            .tree
            .as_ref()
            .is_some_and(|t| crate::core::tab_focus::spatial_takes(t, id, &input))
        {
            return self.arrow_focus(state, id, &input) || paged;
        }
        // A focused button: Enter or Space presses it, in its middle, as a
        // tap there would; it takes no other keys.
        if let Some((action, at)) = self
            .tree
            .as_ref()
            .and_then(|t| crate::core::tab_focus::tap_activation(t, id))
        {
            if !crate::core::tab_focus::activates(&input) {
                return self.arrow_focus(state, id, &input) || paged;
            }
            crate::core::set_pointer_position(at, None);
            let ran = self.handlers.dispatch(action, state);
            if ran {
                self.dirty = true;
            }
            return ran;
        }
        // A page is as many lines as the focused text shows, which only
        // the layout knows: measured here for the field's key handler.
        let lines = match input {
            KeyInput::PageDown
            | KeyInput::SelectPageDown
            | KeyInput::PageUp
            | KeyInput::SelectPageUp => self.page_lines(theme, font),
            _ => 0,
        };
        // A text area's lines scroll along with a page key's caret, which
        // keeps its place on screen.
        if lines > 0 {
            self.page_anchor = self.caret_anchor(font).map(|at| (id, at));
        }
        let ran = crate::core::keys::with_page_lines(lines, || {
            self.handlers.dispatch_key(id, &input, state)
        });
        if ran {
            self.dirty = true;
        }
        ran || paged
    }

    /// Where the focused text area's caret is on screen, as how far below
    /// the top of the area's own lines (kept within them, so a caret
    /// scrolled out of sight comes back at their edge): what a page key
    /// moving it keeps. `None` when the focused element has no caret of
    /// Stipple's or no lines of its own that scroll.
    fn caret_anchor(&self, font: Option<&Font>) -> Option<f64> {
        let tree = self.tree.as_ref()?;
        let (caret, _, _) = crate::core::focused_caret(tree, self.focused, font)?;
        let lines =
            crate::core::find_focus(tree, self.focused?).and_then(crate::core::held_scroll)?;
        let view = lines.bounds;
        let room = (view.height() - caret.height()).max(0.0);
        Some((caret.min_y() - view.min_y()).clamp(0.0, room))
    }

    /// Scroll a page for page key `input` while `focused` has focus, if the
    /// key moves no caret: in an element that moves a caret through text
    /// ([`focus_moves_caret`](Self::focus_moves_caret)) only
    /// [`ScrollPageUp`](KeyInput::ScrollPageUp) and
    /// [`ScrollPageDown`](KeyInput::ScrollPageDown) do (an Apple host's
    /// PageUp and PageDown), and in any other (a list, a log that only
    /// selects) every page key, which there moves nothing else;
    /// [`ScrollToStart`](KeyInput::ScrollToStart) and
    /// [`ScrollToEnd`](KeyInput::ScrollToEnd) (an Apple host's Home and End
    /// in text) scroll to the top and the end instead. What scrolls is the
    /// vertical scroll container the element is or holds (a text area's
    /// lines, a list's rows), else, when that can't move that way (or there
    /// is none), the innermost one around it that can
    /// ([`page_scroll_targets`](crate::core::page_scroll_targets)), by its
    /// height less a little ([`page`](crate::core::scroll_bar::page)).
    /// Returns whether it moved.
    fn page_scroll(
        &mut self,
        state: &mut S,
        theme: &Theme,
        font: Option<&Font>,
        focused: FocusId,
        input: &KeyInput,
    ) -> bool {
        // An element paging through its own (an open select's list) takes
        // the keys alone.
        if self
            .tree
            .as_ref()
            .and_then(|t| crate::core::keys::focused_config(t, Some(focused)))
            .is_some_and(|k| k.keeps_page_keys)
        {
            return false;
        }
        let edits = self.focus_moves_caret();
        // Which way, and whether all the way (to the top or the end).
        let (forward, edge) = match input {
            KeyInput::ScrollPageUp => (false, false),
            KeyInput::ScrollPageDown => (true, false),
            KeyInput::PageUp | KeyInput::SelectPageUp if !edits => (false, false),
            KeyInput::PageDown | KeyInput::SelectPageDown if !edits => (true, false),
            KeyInput::ScrollToStart => (false, true),
            KeyInput::ScrollToEnd => (true, true),
            _ => return false,
        };
        let targets = self
            .tree
            .as_ref()
            .map(|t| crate::core::page_scroll_targets(t, focused))
            .unwrap_or_default();
        targets.into_iter().any(|(id, viewport)| {
            let by = if edge {
                f64::INFINITY
            } else {
                crate::core::scroll_bar::page(viewport)
            };
            let by = if forward { by } else { -by };
            self.scroll_container_by(state, theme, font, id, by).0
        })
    }

    /// A press (a click, a tap) came: the focus, wherever it is now, shows
    /// no ring until the keyboard is used.
    fn pressed_focus(&mut self) {
        self.keyboard_led = false;
        if self.focus_visible {
            self.focus_visible = false;
            self.dirty = true;
        }
    }

    /// The keyboard (or a gamepad) moved or used the focus: it shows its
    /// ring.
    fn keyed_focus(&mut self) {
        self.keyboard_led = true;
        if !self.focus_visible {
            self.focus_visible = true;
            self.dirty = true;
        }
    }

    /// An arrow key on a button inside a
    /// [`focus_group`](crate::core::Element::focus_group): move focus to the
    /// group's next control (pressing it, in a radio-like group). Returns
    /// whether the key moved focus.
    fn arrow_focus(&mut self, state: &mut S, focused: FocusId, input: &KeyInput) -> bool {
        let Some((next, press)) = self
            .tree
            .as_ref()
            .and_then(|t| crate::core::tab_focus::arrow_step(t, focused, input))
        else {
            return false;
        };
        self.move_focus(state, Some(next));
        self.keyed_focus();
        self.dirty = true;
        if let Some((action, at)) = press {
            crate::core::set_pointer_position(at, None);
            self.handlers.dispatch(action, state);
        }
        true
    }

    /// With nothing focused, an arrow key (or Enter) focuses the first
    /// control of a spatial group, if the window has one. Returns whether
    /// it did.
    fn enter_spatial(&mut self, state: &mut S, input: &KeyInput) -> bool {
        let wants = crate::core::tab_focus::Direction::of(input).is_some()
            || crate::core::tab_focus::activates(input);
        let Some(first) = self.tree.as_ref().filter(|_| wants).and_then(|t| {
            crate::core::tab_focus::spatial_entry(t, self.modal_layers, self.focused)
        }) else {
            return false;
        };
        self.move_focus(state, Some(first));
        self.keyed_focus();
        self.dirty = true;
        true
    }

    /// If focus left the element showing composition text, tell it to drop
    /// the preedit (the input method is disabled with the focus change, and
    /// may never end the composition itself).
    fn drop_stale_preedit(&mut self, state: &mut S) {
        if let Some(owner) = self.preedit_owner
            && Some(owner) != self.focused
        {
            let clear = KeyInput::Preedit {
                text: String::new(),
                cursor: None,
            };
            self.handlers.dispatch_key(owner, &clear, state);
            self.preedit_owner = None;
            self.dirty = true;
        }
    }

    /// Tell the window's input method about the focused text field (or that
    /// there is none), when that changed since the last frame.
    /// Retitle the window when the title the view gives it changed.
    /// Returns whether it did (a title bar Stipple draws then needs the whole
    /// window presented).
    fn sync_title(&mut self, window: &dyn crate::platform::Window) -> bool {
        if let Some(title) = self.built_title.take()
            && self.view_title.as_ref() != Some(&title)
        {
            window.set_title(&title);
            self.attrs.title = title.clone();
            self.view_title = Some(title);
            return true;
        }
        false
    }

    /// Before the window opens: build the view once to learn its content's
    /// size limits (and its natural size, when the window opens at it), and
    /// bring the size it opens at within them.
    fn fit_to_content(&mut self, state: &mut S, theme: &Theme, font: Option<&Font>) {
        // Where the user left it last time, if it's remembered: the content's
        // limits below still apply.
        self.placement.restore(&mut self.attrs);
        if !app_limits::RESIZABLE_WINDOWS || !(self.attrs.layout_limits || self.attrs.natural_size)
        {
            return;
        }
        let asked = self.attrs.logical_size;
        self.info = provisional_info(&self.attrs, ScaleFactor::IDENTITY);
        self.limits.want_natural(self.attrs.natural_size);
        let _ = self.build_frame(state, theme, font);
        self.limits.want_natural(false);
        self.dirty = true;
        if let Some(natural) = self.limits.take_natural() {
            self.attrs.logical_size = natural;
        }
        let limits = self.limits.effective(&self.attrs);
        self.attrs.logical_size = app_limits::fit(self.attrs.logical_size, limits);
        if self.attrs.layout_limits && self.attrs.resizable {
            self.limits.opened_with(limits);
        }
        app_dbg(format_args!(
            "window opens at {:?} (asked {asked:?}), limits {limits:?}",
            self.attrs.logical_size
        ));
    }

    /// The attributes the window opens with: its own, with the limits its
    /// content gave it.
    fn open_attrs(&self) -> WindowAttributes {
        let mut attrs = self.attrs.clone();
        if attrs.layout_limits && attrs.resizable {
            (attrs.min_size, attrs.max_size) = self.limits.effective(&attrs);
        }
        attrs
    }

    /// Give the window the size limits the last build found, if they
    /// changed, and resize it into them.
    fn sync_limits(&mut self, window: &dyn crate::platform::Window) {
        let pinned = self.info.maximized || self.info.fullscreen;
        if let Some(size) = self
            .limits
            .sync(&self.attrs, window, self.attrs.logical_size, pinned)
        {
            app_dbg(format_args!("window resized to {size:?} for its content"));
        }
    }

    /// The caller changed the window's own limits: tell the window again.
    fn resend_limits(&mut self, window: &dyn crate::platform::Window) {
        if self.attrs.layout_limits && self.attrs.resizable && self.limits.measured() {
            self.limits.resend();
            self.sync_limits(window);
        } else {
            window.set_min_size(self.attrs.min_size);
            window.set_max_size(self.attrs.max_size);
        }
    }

    /// The size the view is laid out in: the window above the on-screen
    /// keyboard.
    fn layout_size(&self) -> Size {
        let size = self.attrs.logical_size;
        let keyboard = self.info.keyboard_inset.clamp(0.0, size.height);
        Size::new(size.width, (size.height - keyboard).max(1.0))
    }

    /// Keep the focused text field's caret in view: scroll each scroll
    /// container around it, innermost first, just far enough. Only when the
    /// field, its caret or the keyboard changed since it last did, so a
    /// field the user scrolled away stays there until they type. After a
    /// page key moved a text area's caret, its lines scroll to keep the
    /// caret where it was on screen instead ([`Self::caret_anchor`]).
    fn reveal_caret(&mut self, tree: &mut LayoutNode, font: Option<&Font>) {
        // A page key's anchor holds for the frame after it only.
        let anchor = self.page_anchor.take();
        let Some((caret, field, at)) = crate::core::focused_caret(tree, self.focused, font) else {
            self.revealed = None;
            return;
        };
        let key = (
            self.focused.expect("a focused caret"),
            at,
            self.info.keyboard_inset.to_bits(),
        );
        if self.revealed == Some(key) {
            return;
        }
        self.revealed = Some(key);
        let anchor = anchor.filter(|(id, _)| *id == key.0).map(|(_, at)| at);
        let offsets = &mut self.scroll_offsets;
        crate::core::reveal(tree, key.0, caret, field, anchor, offsets);
    }

    fn sync_ime(&mut self, window: &dyn crate::platform::Window, font: Option<&Font>) {
        let ime = match (&self.tree, self.input_viewport) {
            (Some(tree), None) => crate::core::ime_state(tree, self.focused, font),
            _ => None,
        }
        // An element that isn't a text field but opted into the IME.
        .or_else(|| self.custom_ime());
        // The keyboard's hints for the focused field, before the IME hears
        // of it (a touch keyboard is set up from them).
        let hints = match (&self.tree, self.input_viewport) {
            (Some(tree), None) => crate::core::input_hints(tree, self.focused),
            _ => None,
        };
        if let Some(h) = hints
            && hints != self.hints_sent
        {
            window.set_input_hints(&h);
            self.hints_sent = hints;
        }
        if ime != self.ime_sent {
            // From the first text input on, system fallback fonts load off
            // this thread: finding them can take seconds, which an input
            // method's first preedit mustn't wait for.
            if ime.is_some() {
                crate::render::font::warm::text_input_focused();
            }
            window.set_ime(ime.as_ref());
            self.ime_sent = ime;
        }
        // Secure keyboard entry (macOS) while a password field has focus,
        // next to what the app asks for itself (`set_secure_input`) and to
        // the other windows' password fields: this window holds its own
        // request, given back when focus leaves the field or the window
        // goes.
        let secure = self.input_viewport.is_none()
            && self
                .tree
                .as_ref()
                .is_some_and(|t| crate::core::secure_focused(t, self.focused));
        if secure != self.secure_sent.is_some() {
            self.secure_sent = secure.then(crate::platform::PasswordFocus::new);
        }
    }

    /// Move focus to the next focusable element in tree order (wrapping),
    /// like pressing Tab, or the previous one (`back`, Shift+Tab). Returns
    /// `true` if focus changed.
    fn focus_step(
        &mut self,
        state: &mut S,
        theme: &Theme,
        font: Option<&Font>,
        back: bool,
    ) -> bool {
        self.ensure_tree(state, theme, font);
        let order = self
            .tree
            .as_ref()
            .map(|t| crate::core::tab_focus::tab_order(t, self.modal_layers, self.focused))
            .unwrap_or_default();
        let Some(next) = crate::core::tab_focus::step(&order, self.focused, back) else {
            return false;
        };
        let changed = self.focused != Some(next) || !self.focus_visible;
        self.move_focus(state, Some(next));
        self.keyed_focus();
        self.dirty = true;
        changed
    }

    /// Begin or continue a pointer drag at `pos` (logical pixels). On the first
    /// call it latches onto the draggable element under the cursor; subsequent
    /// calls feed it the pointer's fractional x position until [`App::end_drag`].
    /// Returns `true` if a drag handler ran.
    fn drag_at_point(
        &mut self,
        state: &mut S,
        theme: &Theme,
        font: Option<&Font>,
        pos: Point,
    ) -> bool {
        self.ensure_tree(state, theme, font);
        if self.dragging.is_none() {
            let overlays = self.overlay_active;
            self.dragging = self
                .tree
                .as_ref()
                .and_then(|t| drag_hit_at(press_layer(t, overlays, pos).0, pos))
                .map(|h| (h.id, h.bounds, h.parent, pos, h.rtl));
        }
        let Some((id, bounds, parent, origin, rtl)) = self.dragging else {
            return false;
        };
        self.drag_held = false;
        // The draggable's bounds are in its layout space: read the pointer
        // there too, through any transform on the way to it.
        let local = |p: Point| {
            self.tree
                .as_ref()
                .and_then(|t| crate::core::local_point(t, &|n| n.drag == Some(id), p))
                .unwrap_or(p)
        };
        let mut motion = crate::core::DragMotion {
            position: local(pos),
            origin: local(origin),
            bounds,
            parent,
        };
        // A mirrored element's handler sees the drag as it would left to
        // right: a slider fills from the right, a divider follows the pointer.
        if rtl {
            motion = motion.mirrored();
        }
        crate::core::set_pointer_position(pos, Some(origin));
        let ran = self.handlers.dispatch_drag_motion(id, &motion, state);
        if ran {
            self.dirty = true;
        }
        ran
    }

    /// End the current drag (pointer released).
    fn end_drag(&mut self) {
        self.dragging = None;
        self.drag_held = false;
    }

    /// A finger went down at `pos` on a slider inside a vertical scroll
    /// area: latch the slider without moving it, and leave the direction
    /// the finger moves to decide. Up or down scrolls the area (as the OS's
    /// own lists do), sideways drags the slider, and a tap sets it where it
    /// lands. Returns whether it did.
    fn hold_slider_at(&mut self, pos: Point) -> bool {
        if self.dragging.is_some() {
            return false;
        }
        let overlays = self.overlay_active;
        let Some(hit) = self
            .tree
            .as_ref()
            .and_then(|t| drag_hit_at(press_layer(t, overlays, pos).0, pos))
        else {
            return false;
        };
        if !hit.slider || !self.touch.leave_sideways_to_widget() {
            return false;
        }
        self.dragging = Some((hit.id, hit.bounds, hit.parent, pos, hit.rtl));
        self.drag_held = true;
        true
    }

    /// Begin a pointer text interaction at `pos` (logical pixels) pressed at
    /// time `now`: if an editable text element is under the cursor, focus it,
    /// resolve the caret byte index from the pointer x, place the caret there
    /// (clearing any selection), and latch a drag-selection. A double-click
    /// then selects the word there and a triple-click the line (sent to the
    /// focused element as [`KeyInput::SelectWord`] / [`KeyInput::SelectLine`]).
    /// Returns `true` if a text element was hit.
    fn text_press_at(
        &mut self,
        state: &mut S,
        theme: &Theme,
        font: Option<&Font>,
        pos: Point,
        now: crate::platform::time::Instant,
    ) -> bool {
        self.ensure_tree(state, theme, font);
        let overlays = self.overlay_active;
        let Some((id, hit, foc)) = self.tree.as_ref().and_then(|t| {
            let t = press_layer(t, overlays, pos).0;
            let (id, node) = text_pos_at(t, pos)?;
            let at = crate::core::local_point(t, &|n| n.text_pos == Some(id), pos).unwrap_or(pos);
            let hit = text_hit_at(node, at, font)?;
            Some((id, hit, focus_at(t, pos)))
        }) else {
            self.clicks.reset();
            return false;
        };
        if foc != self.focused {
            self.move_focus(state, foc);
        }
        self.pressed_focus();
        self.text_selecting = Some(id);
        self.handlers.dispatch_text_hit(id, &hit, false, state);
        match self.clicks.press(now, pos) {
            2 => {
                self.send_key(state, theme, font, KeyInput::SelectWord);
            }
            3 => {
                self.send_key(state, theme, font, KeyInput::SelectLine);
            }
            _ => {}
        }
        self.dirty = true;
        true
    }

    /// Continue a latched text drag-selection at `pos`: resolve the caret index
    /// from the pointer x and extend the selection to it. Returns `true` if a
    /// selection is active and was updated.
    fn text_drag_at(
        &mut self,
        state: &mut S,
        theme: &Theme,
        font: Option<&Font>,
        pos: Point,
    ) -> bool {
        let Some(id) = self.text_selecting else {
            return false;
        };
        self.ensure_tree(state, theme, font);
        let Some(hit) = self.tree.as_ref().and_then(|t| {
            let at = crate::core::local_point(t, &|n| n.text_pos == Some(id), pos);
            text_hit_at(find_text_pos(t, id)?, at.unwrap_or(pos), font)
        }) else {
            return false;
        };
        let ran = self.handlers.dispatch_text_hit(id, &hit, true, state);
        if ran {
            self.dirty = true;
        }
        ran
    }

    /// End the current pointer text selection (pointer released).
    fn end_text_select(&mut self) {
        self.text_selecting = None;
    }

    /// The cursor the window should show with the pointer at `pos`, if it
    /// differs from the one last set. Kept as is during a drag or text
    /// selection, which latch the cursor they started with.
    fn cursor_change(&mut self, pos: Point) -> Option<CursorIcon> {
        if self.dragging.is_some() || self.text_selecting.is_some() || self.read_selecting {
            return None;
        }
        let now = self
            .tree
            .as_ref()
            .map_or(CursorIcon::Default, |t| crate::core::cursor_at(t, pos));
        (now != self.cursor).then(|| {
            self.cursor = now;
            now
        })
    }

    /// Update the hovered element to whatever tappable sits under `pos`.
    /// Returns `true` if the hovered element changed (the UI should repaint).
    fn hover_at(&mut self, state: &mut S, theme: &Theme, font: Option<&Font>, pos: Point) -> bool {
        // Built first, with the pointer where it was: the hover it takes
        // again there (see `Pane::rest_hover`) is what this move changes.
        self.ensure_tree(state, theme, font);
        // The wheel targets the container under the pointer.
        self.last_pointer = pos;
        self.pointer_in = true;
        // A mouse's hover, which follows what comes under it while it rests;
        // a finger's isn't one.
        self.pointer.hovering = self.touch.primary().is_none();
        let now = self.tap_at(pos);
        let changed = now != self.hovered;
        self.hovered = now;
        // An open menu follows the pointer: rows highlight (opening their
        // submenus), and bar titles switch menus.
        let mut menu_changed = false;
        if changed && let Some(id) = now {
            menu_changed |= self.menu_ui.borrow_mut().hover(id);
        }
        let title = self.menu_title_at(pos);
        if let Some(index) = title {
            let mut ui = self.menu_ui.borrow_mut();
            if ui.root != Some(crate::widgets::menus::MenuRoot::Bar(index)) {
                ui.open_bar(index, false);
                menu_changed = true;
            }
        }
        if menu_changed {
            self.dirty = true;
        }
        changed || menu_changed
    }

    /// Scroll the container under the last pointer position by a wheel's
    /// `dx` / `dy` logical pixels (positive = reveal content further right /
    /// down): a vertical wheel scrolls the innermost vertical container under
    /// the pointer whose content doesn't fit it (else the innermost; see
    /// [`scroll_targets_at`](crate::core::scroll_targets_at)), or a sideways
    /// one when there is none, a mostly
    /// horizontal one (or a vertical one with Shift held) the innermost
    /// sideways container. Returns whether anything scrolled (the offset is
    /// re-clamped to the content during the next build).
    fn scroll_by(
        &mut self,
        state: &mut S,
        theme: &Theme,
        font: Option<&Font>,
        dx: f64,
        dy: f64,
    ) -> bool {
        self.ensure_tree(state, theme, font);
        let Some(targets) = self
            .tree
            .as_ref()
            .map(|t| crate::core::scroll_targets_at(t, self.last_pointer, &self.scroll_offsets))
        else {
            return false;
        };
        // Shift turns a vertical wheel sideways, as on Windows and Linux
        // (macOS's own events come sideways already).
        let shifted = crate::platform::pointer_modifiers().shift && dx == 0.0;
        let (id, mut delta) = if shifted && let Some(h) = targets.horizontal {
            (h, dy)
        } else if dx.abs() > dy.abs() {
            match (targets.horizontal, targets.vertical) {
                (Some(h), _) => (h, dx),
                (None, Some(v)) => (v, dy),
                (None, None) => return false,
            }
        } else {
            match (targets.vertical, targets.horizontal) {
                (Some(v), _) => (v, dy),
                (None, Some(h)) => (h, dy),
                (None, None) => return false,
            }
        };
        // A right-to-left strip starts at the right: scrolling right goes
        // back towards its start.
        if self
            .tree
            .as_ref()
            .and_then(|t| crate::core::find_scroll(t, id))
            .is_some_and(|n| crate::core::scrolls_from_right(n, id))
        {
            delta = -delta;
        }
        let off = self.scroll_offsets.entry(id).or_insert(0.0);
        let before = *off;
        *off = (*off + delta).max(0.0);
        // A scroll always rebuilds (apply_scroll re-clamps to the content); only
        // report movement when the unclamped offset actually changed.
        let moved = (*off - before).abs() > f64::EPSILON;
        if moved {
            self.dirty = true;
        }
        moved
    }

    /// Scroll container `id` by `delta` logical pixels along its axis, clamped
    /// to its content (positive moves the content up or left, as a finger
    /// dragging that way does: towards the end, except in a right-to-left
    /// strip, which starts at the right). Returns whether it moved and whether
    /// the clamp stopped it short (it reached an end).
    fn scroll_container_by(
        &mut self,
        state: &mut S,
        theme: &Theme,
        font: Option<&Font>,
        id: crate::core::ScrollId,
        delta: f64,
    ) -> (bool, bool) {
        self.ensure_tree(state, theme, font);
        let Some(node) = self
            .tree
            .as_ref()
            .and_then(|t| crate::core::find_scroll(t, id))
        else {
            return (false, true);
        };
        // The tree was laid out at the current offset, which shifted the
        // content by it (see `apply_scroll`).
        let off = self.scroll_offsets.get(&id).copied().unwrap_or(0.0);
        let max = crate::core::scroll_range_for(node, id, off);
        let delta = if crate::core::scrolls_from_right(node, id) {
            -delta
        } else {
            delta
        };
        let wanted = off + delta;
        let new = wanted.clamp(0.0, max);
        let moved = (new - off).abs() > f64::EPSILON;
        if moved {
            self.scroll_offsets.insert(id, new);
            self.dirty = true;
        }
        (moved, (new - wanted).abs() > f64::EPSILON)
    }

    /// Seconds on the touch scroller's clock.
    fn touch_now(&self) -> f64 {
        crate::platform::time::now()
            .saturating_duration_since(self.touch_epoch)
            .as_secs_f64()
    }
}

/// The context menu the keyboard opens for the focused element `focused`: its
/// own, or that of the nearest element around it with one (a list row
/// holding the focused button), and where it opens (under the focused
/// element's bottom-left corner).
fn focus_context(tree: &LayoutNode, focused: FocusId) -> Option<(core::ContextId, Point)> {
    type Hit = Option<(core::ContextId, Point)>;
    fn walk(node: &LayoutNode, focused: FocusId, around: Option<core::ContextId>) -> Hit {
        let around = node.context.or(around);
        if node.focus == Some(focused) {
            let b = node.bounds;
            return around.map(|id| (id, Point::new(b.min_x(), b.max_y())));
        }
        node.children.iter().find_map(|c| walk(c, focused, around))
    }
    walk(tree, focused, None)
}

/// The part of `tree` a press at `pos` reaches, and whether it is the main tree.
/// With overlays up, the root holds the main tree then each overlay's layers
/// (a dismiss catcher or modal scrim, then its content); only the topmost layer
/// under the pointer is reachable, so a catcher blocks the tree below it. An
/// overlay leaving (a ghost) is passed over.
fn press_layer(tree: &LayoutNode, overlays: bool, pos: Point) -> (&LayoutNode, bool) {
    if !overlays {
        return (tree, true);
    }
    // A hit-through overlay (a HUD) takes only what its controls take.
    let takes = |layer: &LayoutNode| {
        !layer.ghost
            && layer.bounds.contains(pos)
            && (!layer.hit_through || crate::core::takes_press(layer, pos))
    };
    match tree
        .children
        .iter()
        .enumerate()
        .rev()
        .find(|(_, l)| takes(l))
    {
        Some((i, layer)) => (layer, i == 0),
        None => (tree, true),
    }
}

impl<S: 'static> App<S> {
    /// Build, paint, and rasterize the primary window's next frame, returning
    /// the [`Pixmap`] and the [`Damage`] (changed region, logical pixels)
    /// relative to the previously returned frame. The first call reports
    /// [`Damage::Full`].
    pub fn render_frame(&mut self) -> (Pixmap, Damage) {
        self.run_clipboard_requests(None);
        self.refresh_theme();
        self.pump_content();
        let App {
            state,
            theme,
            font,
            panes,
            viewport_content,
            clipboard,
            ..
        } = self;
        let frame = panes[0].render_frame(state, theme, font.get(), viewport_content);
        clipboard.sync_primary(panes[0].tree.as_ref(), panes[0].focused, None);
        // What the frame put under a pointer at rest (a scroll) is what its
        // pointer handlers are over, as in the run loop.
        panes[0].pointer_rest(state);
        frame
    }

    /// Render a single frame off-screen and return it as a [`Pixmap`]. Needs no
    /// window — used for tests, thumbnails, and golden-image comparisons.
    ///
    /// It draws the window as it is at that moment: right after a change
    /// that animates (a switch's knob, a theme's cross-fade, a dialog
    /// growing in), that's the animation's first step. For frames that show
    /// where things end up, turn motion off first with
    /// [`anim::set_reduced_motion(Some(true))`](crate::anim::set_reduced_motion),
    /// or render until [`animating`](Self::animating) is `false`.
    pub fn render_once(&mut self) -> Pixmap {
        self.render_frame().0
    }

    /// Present the primary window's next frame on `surface`, as the run loop
    /// does when a window asks for one, and return its [`Damage`]. Unlike
    /// [`render_frame`](Self::render_frame), which rasterizes the whole frame
    /// every time, this takes the window's own path: a frame where only time
    /// moved a transition is painted without building the view, and on the
    /// software renderer a frame whose damage is localized re-rasterizes and
    /// presents only those rectangles (the `damage` argument of
    /// [`Surface::present`]). Nothing is
    /// presented when nothing changed. For benchmarks and tests of what a
    /// frame costs in a window
    /// ([`RasterStats`](crate::render::RasterStats) counts the pixels):
    ///
    /// ```
    /// use stipple::core::Damage;
    /// use stipple::prelude::*;
    /// use stipple::render::{RasterStats, Surface};
    ///
    /// struct Discard(PhysicalSize);
    /// impl Surface for Discard {
    ///     fn resize(&mut self, size: PhysicalSize) { self.0 = size; }
    ///     fn size(&self) -> PhysicalSize { self.0 }
    ///     fn present(&mut self, _: &Pixmap, _: &[Rect]) {}
    /// }
    ///
    /// let mut app = App::new(0, |n: &i32, cx: &mut Cx<i32>| {
    ///     column(vec![
    ///         button(cx, "Add").on_tap(cx, |n| *n += 1),
    ///         label(cx, format!("Count: {n}")),
    ///         spacer().height(400.0),
    ///     ])
    /// })
    /// .logical_size(Size::new(400.0, 500.0));
    /// let mut window = Discard(PhysicalSize::new(0, 0));
    /// assert_eq!(app.present_frame(&mut window), Damage::Full);
    /// assert_eq!(app.present_frame(&mut window), Damage::None);
    ///
    /// app.click(Role::Button, "Add");
    /// RasterStats::take();
    /// assert!(matches!(app.present_frame(&mut window), Damage::Regions(_)));
    /// // Only around the label (and the button's press) was drawn again.
    /// assert!(RasterStats::take().pixels < 400 * 500 / 4);
    /// ```
    pub fn present_frame(&mut self, surface: &mut dyn crate::render::Surface) -> Damage {
        self.run_clipboard_requests(None);
        self.refresh_theme();
        self.pump_content();
        let App {
            state,
            theme,
            font,
            panes,
            viewport_content,
            ..
        } = self;
        let pane = &mut panes[0];
        pane.wake_view(crate::platform::time::now());
        pane.anim_only = pane.animating && !pane.dirty;
        pane.dirty |= pane.animating && !pane.anim_only;
        let (scene, damage) = match pane.repaint(theme, font.get(), false) {
            Some(frame) => frame,
            None => {
                let scene = pane.build_frame(state, theme, font.get());
                pane.pointer_rest(state);
                (scene, pane.take_damage())
            }
        };
        let phys = pane.scale.to_physical(pane.attrs.logical_size);
        let shown = damage.clone();
        pane.present_scene(scene, damage, theme, viewport_content, surface, phys, false);
        shown
    }

    /// Pretend the primary window reported `insets` as its safe area (as a
    /// phone drawing edge to edge would), for tests.
    #[cfg(test)]
    pub(crate) fn set_safe_area(&mut self, insets: crate::geometry::Insets) {
        self.panes[0].info.safe_area = insets;
        self.panes[0].dirty = true;
    }

    /// Pretend the on-screen keyboard covers the bottom `inset` logical
    /// pixels of the primary window, for tests.
    #[cfg(test)]
    pub(crate) fn set_keyboard_inset(&mut self, inset: f64) {
        self.panes[0].info.keyboard_inset = inset;
        self.panes[0].dirty = true;
    }

    /// Whether the primary window asked for the next display refresh
    /// (a spinner, a fading highlight). A delayed frame on its own leaves
    /// this false. See [`Self::next_frame_delay`].
    pub fn animating(&self) -> bool {
        self.panes[0].animating
    }

    /// How long until the primary window wants another frame, for a
    /// host driving [`Self::present_frame`]. Zero for an animation at the
    /// display rate or a delayed frame already due. `None` if the view
    /// requested neither. Independent of app timers and input events.
    pub fn next_frame_delay(&self) -> Option<std::time::Duration> {
        if self.animating() {
            return Some(std::time::Duration::ZERO);
        }
        self.panes[0]
            .redraw_at
            .map(|at| at.saturating_duration_since(crate::platform::time::now()))
    }

    /// The primary window's currently focused element, if any.
    pub fn focused(&self) -> Option<FocusId> {
        self.panes[0].focused
    }

    /// Build the [accessibility tree](crate::core::accessibility_tree) for the
    /// primary window's current frame — the semantic view a platform AT backend
    /// would expose. Returns `None` until a frame has been built (call
    /// [`render_once`](App::render_once) or any event-routing method first).
    pub fn accessibility_tree(&self) -> Option<crate::core::AccessNode> {
        self.panes[0].accessibility_tree()
    }

    /// Route a completed click at `pos` (logical pixels) to the primary window.
    pub fn click_at(&mut self, pos: Point) -> bool {
        self.pane_click_at(0, pos)
    }

    /// The first element of the primary window, in reading order, with
    /// `role` and `name`, as [assistive technologies](Self::accessibility_tree)
    /// see it: where it is (its `bounds`), whether it's checked, focused,
    /// selected. A text field is also found by its
    /// [`placeholder`](crate::core::Element::placeholder). For tests:
    ///
    /// ```
    /// use stipple::prelude::*;
    /// let mut app = App::new(0, |n: &i32, cx: &mut Cx<i32>| {
    ///     column(vec![
    ///         button(cx, "Add").on_tap(cx, |n| *n += 1),
    ///         label(cx, format!("Count: {n}")),
    ///     ])
    /// });
    /// assert!(app.click(Role::Button, "Add"));
    /// assert!(app.find_text("Count: 1").is_some());
    /// ```
    ///
    /// It looks in the window as the state now is: a change since the last
    /// frame is laid out first (without drawing a frame).
    pub fn find(&mut self, role: crate::core::Role, name: &str) -> Option<crate::core::AccessNode> {
        self.find_all(role, name).into_iter().next()
    }

    /// Every element of the primary window with `role` and `name`, in
    /// reading order (see [`find`](Self::find)): the second Delete button
    /// is `app.find_all(Role::Button, "Delete")[1]`.
    pub fn find_all(
        &mut self,
        role: crate::core::Role,
        name: &str,
    ) -> Vec<crate::core::AccessNode> {
        self.find_where(|n| {
            n.role == role && (n.name == name || n.placeholder.as_deref() == Some(name))
        })
    }

    /// The first element of the primary window named `text`, whatever its
    /// role: a label showing it, or a button, checkbox or tab it names (see
    /// [`find`](Self::find)).
    pub fn find_text(&mut self, text: &str) -> Option<crate::core::AccessNode> {
        self.find_where(|n| n.name == text).into_iter().next()
    }

    /// Click the middle of the first element with `role` and `name` (see
    /// [`find`](Self::find)), as [`click_at`](Self::click_at) does. Returns
    /// whether there was one, and the click did something with it (ran a
    /// handler, moved focus).
    pub fn click(&mut self, role: crate::core::Role, name: &str) -> bool {
        match self.find(role, name) {
            Some(node) => self.click_at(node.bounds.center()),
            None => false,
        }
    }

    /// The primary window's accessibility nodes that `matches`, its layout
    /// brought up to date first.
    fn find_where(
        &mut self,
        matches: impl Fn(&crate::core::AccessNode) -> bool,
    ) -> Vec<crate::core::AccessNode> {
        let App {
            state,
            theme,
            font,
            panes,
            ..
        } = self;
        panes[0].ensure_tree(state, theme, font.get());
        let Some(tree) = panes[0].accessibility_tree() else {
            return Vec::new();
        };
        tree.descendants()
            .into_iter()
            .filter(|n| matches(n))
            .cloned()
            .collect()
    }

    /// Deliver committed `text` to the primary window's focused element.
    pub fn type_text(&mut self, text: &str) -> bool {
        self.pane_type_text(0, text)
    }

    /// Deliver an editing key to the primary window's focused element. An
    /// Escape nothing focused takes goes back, as from the keyboard (it
    /// closes a sheet or a dialog, see
    /// [`Cx::on_back`](crate::core::Cx::on_back)).
    pub fn press_key(&mut self, input: KeyInput) -> bool {
        let escape = input == KeyInput::Escape;
        self.pane_press_key(0, input) || (escape && self.escape_back(0))
    }

    /// Move focus to the next focusable element in the primary window (Tab).
    /// Buttons, checkboxes, switches, tabs and the other controls a tap
    /// activates are focusable too, and Enter or Space presses the focused
    /// one.
    pub fn focus_next(&mut self) -> bool {
        self.pane_focus_next(0)
    }

    /// Move focus to the previous focusable element in the primary window
    /// (Shift+Tab).
    pub fn focus_prev(&mut self) -> bool {
        self.pane_focus_step(0, true)
    }

    /// Begin or continue a pointer drag at `pos` in the primary window.
    pub fn drag_at_point(&mut self, pos: Point) -> bool {
        self.pane_drag_at_point(0, pos)
    }

    /// End the current drag (pointer released).
    pub fn end_drag(&mut self) {
        self.panes[0].end_drag();
    }

    /// Begin a pointer text interaction at `pos` in the primary window.
    pub fn text_press_at(&mut self, pos: Point) -> bool {
        self.pane_text_press_at(0, pos)
    }

    /// Continue a latched text drag-selection at `pos` in the primary window.
    pub fn text_drag_at(&mut self, pos: Point) -> bool {
        self.pane_text_drag_at(0, pos)
    }

    /// End the current pointer text selection (pointer released).
    pub fn end_text_select(&mut self) {
        self.panes[0].end_text_select();
    }

    /// Update the primary window's hovered element to whatever sits under `pos`.
    pub fn hover_at(&mut self, pos: Point) -> bool {
        self.pane_hover_at(0, pos)
    }

    /// Scroll the container under the last pointer position in the primary
    /// window by `dy` logical pixels.
    pub fn scroll_by(&mut self, dy: f64) -> bool {
        self.pane_scroll_by(0, 0.0, dy)
    }

    /// Run what's queued on the app's [`AppHandle`] (updates, due timers,
    /// message boxes asked for), the [store](crate::platform::store)'s
    /// transactions waiting for [`on_transaction`](Self::on_transaction), the
    /// game service's player for [`on_game_player`](Self::on_game_player) and
    /// the URLs waiting for [`on_open_url`](Self::on_open_url), as
    /// the event loop does when woken. Returns whether anything ran. For
    /// tests, which have no loop.
    pub fn run_pending(&mut self) -> bool {
        let (mut ran, _) = self
            .handle
            .pump(&mut self.state, crate::platform::time::now());
        // The store's transactions and opened URLs; other posted events stay
        // for the loop.
        let posted = crate::platform::shell::take_posted();
        if !posted.is_empty() {
            for event in posted {
                match event {
                    Event::Transaction(t) => ran |= self.transaction(&t),
                    Event::GamePlayer(p) => ran |= self.game_player_changed(&p),
                    Event::OpenUrl(url) => ran |= self.open_url(&url),
                    Event::Launch(launch) => ran |= self.launched(&launch),
                    Event::OpenFiles(files) => ran |= self.open_files(&files),
                    other => crate::platform::shell::post(other),
                }
            }
        }
        if ran {
            for pane in &mut self.panes {
                pane.dirty = true;
            }
        }
        ran
    }

    // --- Per-pane event routing (by window index) --------------------------
    // The live multi-window loop routes each event to the pane that owns the
    // window it arrived on; the public methods above are these against pane 0.

    fn pane_click_at(&mut self, idx: usize, pos: Point) -> bool {
        let App {
            state,
            theme,
            font,
            panes,
            ..
        } = self;
        panes[idx].click_at(state, theme, font.get(), pos) | panes[idx].refresh_interactions()
    }

    fn pane_context_at(&mut self, idx: usize, pos: Point) -> bool {
        let App {
            state,
            theme,
            font,
            panes,
            ..
        } = self;
        panes[idx].context_at(state, theme, font.get(), pos)
    }

    fn pane_type_text(&mut self, idx: usize, text: &str) -> bool {
        let App {
            state,
            theme,
            font,
            panes,
            ..
        } = self;
        panes[idx].type_text(state, theme, font.get(), text)
    }

    fn pane_press_key(&mut self, idx: usize, input: KeyInput) -> bool {
        // Enter runs an open dialog's default action; Escape in a field
        // closes the dialog.
        if self.default_enter(idx, &input) || self.escape_first(idx, &input) {
            return true;
        }
        // A field whose action key is Next: Enter submits it (a single-line
        // one), then focus moves on.
        if matches!(input, KeyInput::Enter) {
            let pane = &self.panes[idx];
            let next = pane
                .tree
                .as_ref()
                .filter(|_| pane.input_viewport.is_none())
                .and_then(|t| crate::core::input_hints(t, pane.focused))
                .filter(|h| h.enter() == Some(crate::platform::EnterAction::Next));
            if let Some(hints) = next {
                let submitted = !hints.multiline && self.pane_send_key(idx, input);
                return self.pane_focus_step(idx, false) | submitted;
            }
        }
        self.pane_send_key(idx, input)
    }

    fn pane_send_key(&mut self, idx: usize, input: KeyInput) -> bool {
        let App {
            state,
            theme,
            font,
            panes,
            ..
        } = self;
        panes[idx].press_key(state, theme, font.get(), input)
    }

    fn pane_focus_next(&mut self, idx: usize) -> bool {
        self.pane_focus_step(idx, false)
    }

    pub(crate) fn pane_focus_step(&mut self, idx: usize, back: bool) -> bool {
        let App {
            state,
            theme,
            font,
            panes,
            ..
        } = self;
        panes[idx].focus_step(state, theme, font.get(), back) | panes[idx].refresh_interactions()
    }

    fn pane_drag_at_point(&mut self, idx: usize, pos: Point) -> bool {
        let App {
            state,
            theme,
            font,
            panes,
            ..
        } = self;
        panes[idx].drag_at_point(state, theme, font.get(), pos)
    }

    fn pane_text_press_at(&mut self, idx: usize, pos: Point) -> bool {
        let App {
            state,
            theme,
            font,
            panes,
            ..
        } = self;
        panes[idx].text_press_at(state, theme, font.get(), pos, crate::platform::time::now())
    }

    /// A press at `pos` on selectable text in window `idx` (see
    /// [`Pane::select_press_at`]).
    fn pane_select_press_at(&mut self, idx: usize, pos: Point) -> bool {
        let App {
            state,
            theme,
            font,
            panes,
            ..
        } = self;
        let pane = &mut panes[idx];
        pane.ensure_tree(state, theme, font.get());
        let tapping = pane.pressed.is_some();
        pane.select_press_at(
            state,
            font.get(),
            pos,
            crate::platform::time::now(),
            tapping,
        )
    }

    fn pane_text_drag_at(&mut self, idx: usize, pos: Point) -> bool {
        let App {
            state,
            theme,
            font,
            panes,
            ..
        } = self;
        panes[idx].text_drag_at(state, theme, font.get(), pos)
    }

    fn pane_hover_at(&mut self, idx: usize, pos: Point) -> bool {
        let App {
            state,
            theme,
            font,
            panes,
            ..
        } = self;
        panes[idx].hover_at(state, theme, font.get(), pos) | panes[idx].refresh_interactions()
    }

    fn pane_scroll_by(&mut self, idx: usize, dx: f64, dy: f64) -> bool {
        let App {
            state,
            theme,
            font,
            panes,
            ..
        } = self;
        panes[idx].scroll_by(state, theme, font.get(), dx, dy)
    }

    /// The left button, or the first finger, went down at `position` (outside
    /// any embedded viewport). Returns whether to repaint.
    fn pane_pointer_down(&mut self, idx: usize, position: Point) -> bool {
        let redraw = self.pointer_down_inner(idx, position);
        redraw | self.panes[idx].refresh_interactions()
    }

    fn pointer_down_inner(&mut self, idx: usize, position: Point) -> bool {
        self.panes[idx].input_viewport = None;
        self.panes[idx].pointer_in = true;
        self.panes[idx].last_pointer = position;
        self.panes[idx].press_at = Some(position);
        // What it went down on is pressed, whatever comes under it later.
        self.panes[idx].pointer.press_path = self.panes[idx]
            .tree
            .as_ref()
            .map(|t| crate::core::interact::press_path(t, position))
            .unwrap_or_default();
        self.panes[idx].pressed = self.panes[idx].tap_at(position);
        app_dbg(format_args!(
            "press at {position:?}: target {:?}",
            self.panes[idx].pressed
        ));
        let mut redraw = false;
        if self.panes[idx].pressed.is_some() {
            // Repaint for the pressed look: the press highlight, or the OS's
            // own for an OS-drawn control.
            self.panes[idx].dirty = true;
            redraw = true;
        }
        // Editable text under the cursor starts a click/drag selection;
        // otherwise latch a drag if a draggable sits there, or else a drag
        // source.
        self.panes[idx].press_focus = None;
        if self.panes[idx].text_touch_down(position)
            || self.pane_select_press_at(idx, position)
            || self.pane_text_press_at(idx, position)
            || self.panes[idx].hold_slider_at(position)
            || self.pane_drag_at_point(idx, position)
        {
            redraw = true;
        } else {
            self.panes[idx].source_press(position);
            if self.panes[idx].pressed.is_none() {
                self.panes[idx].press_focus = Some(position);
            }
        }
        // A finger on a slider drags the slider, not the list around it
        // (in a vertical list, once it moves sideways).
        if self.panes[idx].dragging.is_some() && !self.panes[idx].drag_held {
            self.panes[idx].touch.yield_to_widget();
        }
        redraw
    }

    /// The pointer moved to `position` (outside any embedded viewport):
    /// continue a selection or drag, or update the hover. Returns whether to
    /// repaint.
    fn pane_pointer_move(&mut self, idx: usize, position: Point) -> bool {
        self.panes[idx].pointer_in = true;
        let redraw = self.pointer_move_inner(idx, position);
        redraw | self.panes[idx].refresh_interactions()
    }

    fn pointer_move_inner(&mut self, idx: usize, position: Point) -> bool {
        self.panes[idx].last_pointer = position;
        // A finger dragging a selection handle.
        if let Some(redraw) = self.text_touch_move(idx, position) {
            return redraw;
        }
        if self.panes[idx].text_selecting.is_some() {
            self.pane_text_drag_at(idx, position)
        } else if self.panes[idx].read_selecting {
            let font = self.font.get();
            self.panes[idx].select_drag_at(font, position)
        } else if self.panes[idx].dragging.is_some() {
            self.pane_drag_at_point(idx, position)
        } else if self.pane_source_move(idx, position) {
            self.cross_drag_move(idx, position);
            true
        } else {
            self.pane_hover_at(idx, position)
        }
    }

    /// The left button, or the first finger, lifted at `position`: end a
    /// selection or drag, or click what was pressed if it's still under the
    /// pointer. Returns whether to repaint.
    fn pane_pointer_up(&mut self, idx: usize, position: Point) -> bool {
        self.panes[idx].press_at = None;
        let redraw = self.pointer_up_inner(idx, position);
        redraw | self.panes[idx].refresh_interactions()
    }

    fn pointer_up_inner(&mut self, idx: usize, position: Point) -> bool {
        // A finger tapping a text field, or letting go of a handle.
        if let Some(redraw) = self.text_touch_up(idx, position) {
            return redraw;
        }
        // Drop an in-app drag first: in another window, outside them all, or
        // here.
        if let Some(redraw) = self.cross_drag_release(idx, position) {
            return redraw;
        }
        if self.pane_source_release(idx, position) {
            return true;
        }
        if self.panes[idx].text_selecting.is_some() {
            self.panes[idx].end_text_select();
            false
        } else if self.panes[idx].read_selecting {
            self.panes[idx].end_select();
            false
        } else if self.panes[idx].dragging.is_some() {
            // A tap on a slider held for its list's sake: it goes where the
            // finger lifted (not when the touch was cancelled, which lifts
            // far away).
            let tap = self.panes[idx].drag_held
                && self.panes[idx]
                    .tree
                    .as_ref()
                    .is_some_and(|t| t.bounds.contains(position));
            let moved = tap && self.pane_drag_at_point(idx, position);
            self.panes[idx].end_drag();
            moved
        } else {
            let down = self.panes[idx].pressed.take();
            let up = self.panes[idx].tap_at(position);
            let press_focus = self.panes[idx].press_focus.take();
            app_dbg(format_args!(
                "release at {position:?}: pressed {down:?}, here {up:?}"
            ));
            if let Some(id) = down
                .filter(|_| down == up)
                .and_then(|a| self.panes[idx].native_host.select_tapped(a))
            {
                // A live select's menu is the OS's: the window opens it
                // (or, where it can't, the click opens Stipple's list).
                self.panes[idx].os_select_tap = Some((id, position));
                self.panes[idx].dirty = true;
                return true;
            } else if down.is_some() && down == up {
                self.pane_click_at(idx, position);
            } else if down.is_none() && up.is_none() && press_focus.is_some() {
                // A press and release off any tap target still moves focus,
                // as a click does.
                return self.pane_click_at(idx, position);
            }
            if down.is_some() {
                // Clear the pressed look, whether or not it clicked.
                self.panes[idx].dirty = true;
            }
            down.is_some()
        }
    }

    /// Run the app against the platform backend: native X11
    /// when `$DISPLAY` is set, else a one-shot headless present. Frames are
    /// rendered into each window's [`Surface`]; pointer/keyboard events route
    /// through the same dispatch path used by the headless tests.
    ///
    /// Every window registered with [`open_window`](App::open_window) is opened
    /// as a real OS window on backends that support it (X11 today); each renders
    /// its own pane onto the shared state, and events are routed to the window
    /// they arrived on. Backends without multi-window show only the primary
    /// window. The loop ends when the last window closes.
    ///
    /// On the web this returns once the first frame is up, and the page drives
    /// the app from then on (see [`web_app!`]).
    pub fn run(self)
    where
        S: 'static,
    {
        // Another process of the app took this launch (`single_instance`).
        if self.forwarded_to_instance() {
            return;
        }
        self.start_store();
        self.start_network();
        #[cfg(target_arch = "wasm32")]
        let app = backend::web::adopt(self);
        #[cfg(not(target_arch = "wasm32"))]
        let app = self;
        let (attrs, handler) = app.into_handler();
        // Native message boxes can show from now on (not in tests, which
        // build handlers of their own but run no loop).
        crate::platform::dialog::set_event_loop_running(true);
        Self::allow_frames();
        backend::run(attrs, handler);
        #[cfg(not(target_arch = "wasm32"))]
        crate::platform::dialog::set_event_loop_running(false);
    }

    /// What [`run`](Self::run) starts with: frames allowed. The frame clock
    /// is the process's, and so is whether it's suspended: on Android a
    /// recreated activity (a font size change, a first launch turning to
    /// landscape) runs the app again in the process the last one left in
    /// the background, its windows gone.
    pub(crate) fn allow_frames() {
        crate::platform::frame::set_suspended(false);
    }

    /// The primary window's attributes and the event handler [`run`](Self::run)
    /// gives the backend: everything the app does with the events of its
    /// windows. Tests drive it with windows of their own.
    fn into_handler(
        mut self,
    ) -> (
        WindowAttributes,
        impl FnMut(Event, &dyn crate::platform::Window) -> ControlFlow + 'static,
    ) {
        // A native theme follows the system's look while the app runs, and
        // every app follows the system's animation setting (reduced motion).
        crate::anim::set_system_motion_scale(crate::platform::native::motion_scale());
        crate::platform::native::watch();
        self.refresh_theme();
        // Title bars match the content under every theme.
        let dark = self.theme.is_dark();
        let background = self.theme.palette.background;
        for pane in &mut self.panes {
            pane.attrs.dark.get_or_insert(dark);
            pane.attrs.background.get_or_insert(background);
        }
        // Windows open at the size their content's layout allows.
        for idx in 0..self.panes.len() {
            let App {
                state,
                theme,
                font,
                panes,
                ..
            } = &mut self;
            panes[idx].fit_to_content(state, theme, font.get());
        }
        let primary_attrs = self.panes[0].open_attrs();
        // Per-pane surfaces, created lazily on first present, parallel to panes.
        let mut surfaces: Vec<Option<Box<dyn Surface>>> =
            (0..self.panes.len()).map(|_| None).collect();
        // The windows the app's views show, opened on the first event; and
        // the last window, hidden instead of closed when the app keeps
        // running with none (see `exit_on_last_window_closed`).
        let mut started = false;
        let mut host: Option<WindowId> = None;

        // `force` presents the whole frame regardless of computed damage — used
        // for expose/resize, where the window's pixels were lost and a partial
        // update would leave stale or blank regions.
        let present = |app: &mut Self,
                       surfaces: &mut [Option<Box<dyn Surface>>],
                       idx: usize,
                       window: &dyn crate::platform::Window,
                       force: bool| {
            app_dbg(format_args!("present: start"));
            let began = crate::platform::time::Instant::now();
            // The state may have paused or resumed the game loop.
            app.game_schedule();
            // Clipboard writes and reads handlers queued.
            app.run_clipboard_requests(Some(window));
            // The theme may follow the state (`App::theme_with`); the title
            // bar follows a switch between light and dark.
            let was_dark = app.theme.is_dark();
            app.refresh_theme();
            let dark = app.theme.is_dark();
            if dark != was_dark {
                for pane in &mut app.panes {
                    pane.attrs.dark = Some(dark);
                    pane.attrs.background = Some(app.theme.palette.background);
                }
            }
            // Each window's title bar follows, as the window comes up.
            if app.panes[idx].dark_sent != Some(dark) {
                app.panes[idx].dark_sent = Some(dark);
                window.set_dark(dark);
            }
            app.sync_menu_bar(idx, window);
            if idx == 0 {
                app.sync_tray(window);
                app.sync_dock(window);
            }
            // Whether Back would reach the app (predictive back).
            app.sync_back();
            app.native_context_menu(idx, window);
            app.native_select_menu(idx, window);
            app.run_edit_pick(idx, Some(window));
            let App {
                state,
                theme,
                font,
                panes,
                viewport_content,
                clipboard,
                ..
            } = app;
            let pane = &mut panes[idx];
            let scale = window.scale_factor();
            pane.scale = scale;
            pane.hosts_native = window.hosts_native_views();
            // Only canvases or viewport content changed: paint the tree on
            // screen again, without rebuilding the view.
            // A new title shows in the title bar Stipple may draw around the
            // content (Wayland without server-side decorations).
            let mut retitled = false;
            let (scene, damage) = match pane.repaint(theme, font.get(), force) {
                Some(frame) => {
                    app_dbg(format_args!("present: repainted"));
                    frame
                }
                None => {
                    pane.drop_stale_preedit(state);
                    let scene = pane.build_frame(state, theme, font.get());
                    app_dbg(format_args!("present: built"));
                    pane.sync_limits(window);
                    pane.sync_ime(window, font.get());
                    pane.sync_edit_menu(window);
                    retitled = pane.sync_title(window);
                    // What the frame put under a pointer at rest (a scroll)
                    // is what its pointer handlers are over.
                    pane.pointer_rest(state);
                    // The view may have changed the cursor under a pointer at
                    // rest (a terminal hiding it while the user types), or
                    // put another element under it (a scroll).
                    if pane.pointer_in
                        && let Some(cursor) = pane.cursor_change(pane.last_pointer)
                    {
                        window.set_cursor(cursor);
                    }
                    // A text field's selection is the primary selection.
                    clipboard.sync_primary(pane.tree.as_ref(), pane.focused, Some(window));
                    pane.sync_option_as_meta(window);

                    // Push the freshly-built accessibility tree to the OS bridge
                    // so a screen reader sees the current element hierarchy and
                    // focus.
                    if let Some(tree) = pane.accessibility_tree() {
                        let mut mirror = to_platform_a11y(&tree);
                        // Text in the app's own font says which it is.
                        if let Some(family) = font.get().and_then(Font::family_name) {
                            mirror.fill_font_family(family);
                        }
                        window.set_accessibility_tree(&mirror);
                        // A focused text input asks for the on-screen keyboard.
                        fn typing(node: &crate::core::AccessNode) -> bool {
                            use crate::core::Role;
                            (node.focused
                                && node.native_view.is_none()
                                && matches!(
                                    node.role,
                                    Role::TextField | Role::SpinButton | Role::PasswordField
                                ))
                                || node.children.iter().any(typing)
                        }
                        window.set_text_input_active(typing(&tree));
                    }
                    (scene, pane.take_damage())
                }
            };
            // The live OS controls of the tree on screen, built here or not.
            pane.sync_native_views(window);
            let force = force || retitled || std::mem::take(&mut pane.gpu.force);
            // Straight to the window's GPU layer, when the window draws on
            // the GPU and has one.
            let Some(scene) =
                pane.present_gpu(scene, &damage, theme, viewport_content, window, force)
            else {
                crate::platform::frame::note_present(began.elapsed());
                return;
            };
            let force = force || std::mem::take(&mut pane.gpu.force);
            let phys_size = window.inner_size();
            let surface = surfaces[idx].get_or_insert_with(|| window.create_surface());
            pane.present_scene(
                scene,
                damage,
                theme,
                viewport_content,
                surface.as_mut(),
                phys_size,
                force,
            );
            crate::platform::frame::note_present(began.elapsed());
        };

        let handler = move |event: Event, window: &dyn crate::platform::Window| {
            crate::platform::dialog::on_event(window, &event);
            let wid = window.id();
            // On the first event we learn the primary window's id; register it
            // and ask the backend to open the remaining panes as OS windows.
            if !started {
                started = true;
                // A start from saved state (process death) restores it first.
                self.restore_from_platform();
                self.start_windows(window, &mut surfaces);
            }
            // The game loop's input sees every key and button first.
            self.game_event(&event, wid);
            // Woken: run the state's updates and due timers. Multi-window
            // backends wake every window in turn; the first one runs them, and
            // each brings its own window up to date.
            let mut ran = false;
            if matches!(event, Event::Wake) {
                let now = crate::platform::time::now();
                let (did, next) = self.handle.pump(&mut self.state, now);
                // A gamepad direction held in a menu repeats.
                let did = self.gamepad_nav_wake(0, now) | did;
                let next = match (next, self.gamepad_nav_deadline()) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
                // A window whose presents were blocking tries a frame again.
                let next = match (next, self.stall_deadline(now)) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
                let next = next.into_iter().chain(self.wake_views(now)).min();
                crate::platform::wake::set_deadline(next);
                if self.handle.exit_requested() {
                    return ControlFlow::Exit;
                }
                // A frame for the game loop runs its update.
                let did = self.game_wake() | did;
                // Canvases to repaint and viewport content to show.
                self.pump_content();
                if did {
                    ran = true;
                    for pane in &mut self.panes {
                        pane.dirty = true;
                    }
                }
            }
            // Windows opened and closed through the handle: opened from
            // whichever window hears of it first, closed by their own next
            // event (the request wakes them all).
            self.open_requested(window, &mut surfaces);
            self.closing.extend(self.handle.take_closes());
            let Some(idx) = self.pane_of(wid) else {
                // The hidden last window (see `exit_on_last_window_closed`),
                // or one on its way out.
                return ControlFlow::Wait;
            };
            let id = self.panes[idx].id;
            // Window changes queued through `AppHandle::window` and
            // `window_to` go to their window, on its next event.
            let mut retitled = false;
            let mut relocked = false;
            for request in self
                .handle
                .take_window_requests(id, self.panes[idx].primary)
            {
                retitled |= matches!(request, crate::platform::WindowRequest::Title(_));
                match request {
                    // The app keeps the lock's state, and tells the view.
                    crate::platform::WindowRequest::PointerLock(on) => {
                        relocked |= self.window_pointer_lock(idx, window, on);
                    }
                    // The caller's own limits combine with the content's.
                    crate::platform::WindowRequest::MinSize(size) => {
                        self.panes[idx].attrs.min_size = size;
                        self.panes[idx].resend_limits(window);
                    }
                    crate::platform::WindowRequest::MaxSize(size) => {
                        self.panes[idx].attrs.max_size = size;
                        self.panes[idx].resend_limits(window);
                    }
                    request => request.apply(window),
                }
            }
            if relocked {
                present(&mut self, &mut surfaces, idx, window, false);
            }
            if retitled {
                // A title bar Stipple draws shows the new title.
                present(&mut self, &mut surfaces, idx, window, true);
            }
            if self.closing.contains(&id) {
                return self.close_pane(idx, window, &mut surfaces, &mut host);
            }
            // An input event that rebuilt this window may have changed the
            // state the other windows show, too.
            let builds = self.panes[idx].builds;
            let is_input = !matches!(
                event,
                Event::Wake
                    | Event::RedrawRequested
                    | Event::Resized(_)
                    | Event::ScaleFactorChanged(_)
                    | Event::WindowChanged
                    | Event::ThemeChanged
                    | Event::LocaleChanged
                    | Event::Network(_)
                    | Event::GamePlayer(_)
                    | Event::MediaCommand(_)
                    | Event::Lifecycle(_)
                    | Event::Occluded(_)
                    | Event::SaveState
            );
            // A window the GPU last found hidden is seen again by anything
            // but a wake.
            if !matches!(event, Event::Wake | Event::Occluded(_)) {
                self.window_seen(idx);
            }
            // A modal window over this one holds its input back.
            if is_input && self.input_blocked(idx, &event) {
                return ControlFlow::Wait;
            }
            // Pointer buttons, moves and wheels reach `on_pointer` and
            // `on_wheel` handlers first.
            let pointer = self.pane_pointer_input(idx, &event, crate::platform::time::now());
            if pointer.redraw {
                present(&mut self, &mut surfaces, idx, window, false);
            }
            let flow = match event {
                _ if pointer.done => ControlFlow::Wait,
                Event::RedrawRequested => {
                    present(&mut self, &mut surfaces, idx, window, true);
                    ControlFlow::Wait
                }
                Event::Resized(size) => {
                    self.panes[idx].attrs.logical_size = window.scale_factor().to_logical(size);
                    self.panes[idx].dirty = true;
                    present(&mut self, &mut surfaces, idx, window, true);
                    ControlFlow::Wait
                }
                // Secondary (right) click: route to a context handler, which
                // typically opens a context menu at the click position.
                Event::PointerButton {
                    button: PointerButton::Right,
                    state: ButtonState::Pressed,
                    position,
                } => {
                    // A right-press inside a viewport forwards to its content
                    // (button 1) instead of opening a Stipple context menu.
                    if self.try_forward_pointer(idx, position, PointerKind::Down(1))
                        || self.pane_context_at(idx, position)
                    {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::PointerButton {
                    button: PointerButton::Left,
                    state: ButtonState::Pressed,
                    position,
                } => {
                    self.alt_armed = false;
                    // A finger that lands on a fling only stops it.
                    if self.panes[idx].touch.swallows_press() {
                        return ControlFlow::Wait;
                    }
                    // A press inside a viewport forwards to its content (button 0)
                    // and grabs key focus; a press elsewhere drops that focus.
                    if self.try_forward_pointer(idx, position, PointerKind::Down(0)) {
                        present(&mut self, &mut surfaces, idx, window, false);
                        return ControlFlow::Wait;
                    }
                    if self.pane_pointer_down(idx, position) {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::PointerMoved { position } => {
                    self.panes[idx].last_pointer = position;
                    if let Some(cursor) = self.panes[idx].cursor_change(position) {
                        window.set_cursor(cursor);
                    }
                    // A finger scrolling a list (or about to) doesn't move
                    // anything else.
                    if self.panes[idx].touch.holds_moves() {
                        return ControlFlow::Wait;
                    }
                    // Forward moves over a viewport to its content, unless a Stipple
                    // drag/selection latched on a press outside it is in progress.
                    if !self.panes[idx].pointer_latched()
                        && self.try_forward_pointer(idx, position, PointerKind::Move)
                    {
                        present(&mut self, &mut surfaces, idx, window, false);
                        return ControlFlow::Wait;
                    }
                    let moved = self.pane_pointer_move(idx, position);
                    // Files or text dragged out of the window go on as a
                    // drag other applications can take.
                    let out = self.pane_drag_out(idx, position, window);
                    if moved || out {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::PointerLeft => {
                    // Nothing is hovered any more (unless a press holds the
                    // pointer).
                    if self.pane_pointer_left(idx) {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::PointerButton {
                    button: PointerButton::Left,
                    state: ButtonState::Released,
                    position,
                } => {
                    // Release inside a viewport forwards to its content (button 0).
                    if !self.panes[idx].dnd.dragging_internally()
                        && self.try_forward_pointer(idx, position, PointerKind::Up(0))
                    {
                        present(&mut self, &mut surfaces, idx, window, false);
                        return ControlFlow::Wait;
                    }
                    if self.pane_pointer_up(idx, position) {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::Clipboard { kind, content } => {
                    if self.clipboard_event(kind, content) {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::RawKey(key) => {
                    // The focused element's raw key handler, after the menus'
                    // claim (see `app_keys`). Consumed keys aren't translated
                    // into `Key`/`Text` by the backend.
                    let outcome = self.raw_key(idx, &key);
                    if outcome.consumed {
                        crate::platform::consume_key();
                    }
                    if outcome.ran {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                // A middle click on editable text pastes the primary selection
                // there (X11/Wayland's select-and-middle-click).
                Event::PointerButton {
                    button: PointerButton::Middle,
                    state: ButtonState::Pressed,
                    position,
                } if self.pane_paste_primary_at(idx, position, Some(window)) => {
                    present(&mut self, &mut surfaces, idx, window, false);
                    ControlFlow::Wait
                }
                Event::Text(text) => {
                    // An open menu takes typed letters as mnemonics.
                    if self.menu_text(idx, &text) {
                        present(&mut self, &mut surfaces, idx, window, false);
                        return ControlFlow::Wait;
                    }
                    // A viewport with input focus consumes typed text.
                    if self.try_forward_key(idx, KeyInput::Text(text.clone())) {
                        present(&mut self, &mut surfaces, idx, window, false);
                        return ControlFlow::Wait;
                    }
                    if self.pane_type_text(idx, &text) {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::Ime(ime) => {
                    let input = match ime {
                        Ime::Preedit { text, cursor } => KeyInput::Preedit { text, cursor },
                        Ime::Commit(text) => KeyInput::Text(text),
                        Ime::DeleteSurrounding { before, after } => {
                            KeyInput::DeleteSurrounding { before, after }
                        }
                        Ime::SetSelection { anchor, caret } => {
                            KeyInput::SetSelection { anchor, caret }
                        }
                    };
                    if self.try_forward_key(idx, input.clone()) {
                        present(&mut self, &mut surfaces, idx, window, false);
                        return ControlFlow::Wait;
                    }
                    let composing =
                        matches!(&input, KeyInput::Preedit { text, .. } if !text.is_empty());
                    let ran = self.pane_press_key(idx, input);
                    let pane = &mut self.panes[idx];
                    pane.preedit_owner = if composing && ran { pane.focused } else { None };
                    if ran {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::Key {
                    code: KeyCode::Alt,
                    state: ButtonState::Released,
                    ..
                } => {
                    if self.alt_release(idx) {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::Key {
                    code: KeyCode::Tab,
                    state: ButtonState::Pressed,
                    modifiers,
                } => {
                    if self.menu_key(idx, KeyCode::Tab, modifiers) || self.tab_key(idx, modifiers) {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::Key {
                    code: KeyCode::Escape,
                    state: ButtonState::Pressed,
                    ..
                } if self.panes[idx].dnd.dragging_internally() => {
                    // Escape cancels an in-app drag.
                    self.pane_source_cancel(idx);
                    self.cross_drag_end();
                    present(&mut self, &mut surfaces, idx, window, false);
                    ControlFlow::Wait
                }
                Event::DragEnter { position, offer } => {
                    let accepted = self.pane_drag_enter(idx, position, offer);
                    app_dbg(format_args!(
                        "drag enter at {position:?} {offer:?}: accepted {accepted}"
                    ));
                    window.set_drop_accepted(accepted);
                    present(&mut self, &mut surfaces, idx, window, false);
                    ControlFlow::Wait
                }
                Event::DragOver { position } => {
                    let accepted = self.pane_drag_over(idx, position);
                    window.set_drop_accepted(accepted);
                    present(&mut self, &mut surfaces, idx, window, false);
                    ControlFlow::Wait
                }
                Event::DragLeave => {
                    self.pane_drag_leave(idx);
                    present(&mut self, &mut surfaces, idx, window, false);
                    ControlFlow::Wait
                }
                Event::DragLift { position } => {
                    // The platform's lift asks what's under the finger.
                    if self.pane_lift(idx, position, window) {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::Drop { position, data } => {
                    let taken = self.pane_drop(idx, position, &data);
                    app_dbg(format_args!("drop at {position:?}: taken {taken}"));
                    present(&mut self, &mut surfaces, idx, window, false);
                    ControlFlow::Wait
                }
                Event::Key {
                    code,
                    state: ButtonState::Pressed,
                    modifiers,
                } => {
                    // Menus first: an open menu, the menu bar's keys, context
                    // menu keys and shortcuts.
                    if self.menu_key(idx, code, modifiers) {
                        present(&mut self, &mut surfaces, idx, window, false);
                        return ControlFlow::Wait;
                    }
                    if let Some(input) = map_key(code, modifiers) {
                        // A viewport with input focus consumes editing/navigation
                        // keys too (no clipboard sync — that's the content's job).
                        if self.try_forward_key(idx, input.clone()) {
                            present(&mut self, &mut surfaces, idx, window, false);
                            return ControlFlow::Wait;
                        }
                        // Pull the OS clipboard into the mirror before a paste,
                        // and push the mirror to the OS after a copy/cut, so
                        // editing interoperates with other apps (the mirror alone
                        // covers the in-app case + headless).
                        // (On X11 the owner may answer later: the paste then
                        // happens on `Event::Clipboard`.)
                        if input == KeyInput::Paste && !self.clipboard_before_paste(idx, window) {
                            return ControlFlow::Wait;
                        }
                        let writes_clipboard = matches!(input, KeyInput::Copy | KeyInput::Cut);
                        let escape = input == KeyInput::Escape;
                        let changed = self.pane_press_key(idx, input);
                        // Unused, Escape goes back in a game's menus.
                        let changed = changed || (escape && self.escape_back(idx));
                        // (Unless the handler put richer content there itself,
                        // which the present below hands over.)
                        if writes_clipboard && !crate::core::clipboard_write_queued() {
                            let text = crate::core::clipboard_text();
                            window.write_clipboard(
                                crate::platform::clipboard::ClipboardKind::Clipboard,
                                &crate::platform::clipboard::ClipboardContent::from_text(text),
                            );
                        }
                        if changed {
                            present(&mut self, &mut surfaces, idx, window, false);
                        }
                    }
                    ControlFlow::Wait
                }
                Event::Scroll { delta } => {
                    // A wheel over a viewport scrolls its content, not the chrome.
                    let at = self.panes[idx].last_pointer;
                    let (dx, dy) = delta.in_pixels();
                    if self.try_forward_wheel(idx, at, dy) || self.pane_scroll_by(idx, dx, dy) {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::NativeView { id, event } => {
                    if self.pane_native_view(idx, id, event) {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::EditAction(action) => {
                    if self.pane_edit_action(idx, action, Some(window)) {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::Touch(touch) => {
                    if self.pane_touch(idx, touch) {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                // In the background nothing is on screen: updates and timers
                // ran above, and the windows repaint when the app comes back.
                Event::Wake if self.in_background() => ControlFlow::Wait,
                // Nor is a hidden window: it's drawn when it shows again.
                Event::Wake if self.window_hidden_at_wake(idx, crate::platform::time::now()) => {
                    ControlFlow::Wait
                }
                Event::Occluded(hidden) => {
                    if self.window_occluded(idx, hidden) {
                        present(&mut self, &mut surfaces, idx, window, true);
                    }
                    ControlFlow::Wait
                }
                Event::Lifecycle(change) => {
                    if self.lifecycle_changed(change) {
                        present(&mut self, &mut surfaces, idx, window, true);
                    }
                    ControlFlow::Wait
                }
                Event::Wake => {
                    // Fallback fonts the window's text was drawn without
                    // came in (see `render::font::warm`): draw it again, in
                    // full (the layout may not change, the glyphs do).
                    let fonts = crate::render::font::warm::generation();
                    let refont = self.panes[idx].fonts_seen != fonts;
                    if refont {
                        self.panes[idx].fonts_seen = fonts;
                        self.panes[idx].dirty = true;
                    }
                    // A fling scrolls on with every frame.
                    let flung = self.pane_fling(idx);
                    // A finger held down long enough opens the context menu.
                    let held = self.pane_long_press(idx, Some(window));
                    // A press held on a scroll bar pages (or steps) again.
                    let held = self.pane_scroll_bar_repeat(idx) | held;
                    // Updates and timers ran above (the loop wakes again at
                    // the next timer); re-render if they did, or if this
                    // window changed since it last presented (another
                    // window's event changed the state).
                    let pane = &mut self.panes[idx];
                    let content =
                        !pane.canvas_pending.is_empty() || !pane.viewports_pending.is_empty();
                    if !ran && !pane.animating && !pane.dirty {
                        // Repeated, this means a deadline that keeps coming due.
                        app_dbg(format_args!("wake with nothing to do"));
                    }
                    // A frame for an animation (or a fade) re-renders too:
                    // when nothing else changed, maybe without a rebuild.
                    pane.anim_only = pane.animating && !pane.dirty && !ran && !flung && !held;
                    pane.dirty |= pane.animating && !pane.anim_only;
                    if ran || flung || held || pane.dirty || pane.anim_only {
                        present(&mut self, &mut surfaces, idx, window, refont);
                    } else if content {
                        // Only canvases or viewport content changed: no
                        // rebuild, just those areas.
                        self.panes[idx].repaint_only = true;
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::ThemeChanged => {
                    // The system's look changed: forget the controls the OS drew
                    // in the old one, follow it if the theme is native, and
                    // repaint.
                    crate::platform::native::clear_cache();
                    crate::anim::set_system_motion_scale(crate::platform::native::motion_scale());
                    if self.base_theme.follows_system {
                        let mut native = Theme::native();
                        native.layout_direction = self.base_theme.layout_direction;
                        native.follows_locale = self.base_theme.follows_locale;
                        native.native_text_editing = self.base_theme.native_text_editing;
                        self.base_theme = native;
                        self.refresh_theme();
                        let dark = self.theme.is_dark();
                        for pane in &mut self.panes {
                            pane.attrs.dark = Some(dark);
                            pane.attrs.background = Some(self.theme.palette.background);
                        }
                    }
                    for pane in &mut self.panes {
                        pane.dirty = true;
                    }
                    // In the background the new look shows on coming back.
                    if !self.in_background() {
                        present(&mut self, &mut surfaces, idx, window, true);
                    }
                    ControlFlow::Wait
                }
                Event::LocaleChanged => {
                    // The user's languages or formats changed: a new layout
                    // direction maybe, and views showing dates and numbers
                    // are built again.
                    if self.locale_changed() && !self.in_background() {
                        present(&mut self, &mut surfaces, idx, window, true);
                    }
                    ControlFlow::Wait
                }
                Event::Gamepad(ref pad) => {
                    let heard = self.run_gamepad(pad);
                    let now = crate::platform::time::now();
                    let moved = self.gamepad_nav_event(idx, pad, now);
                    if (heard || moved) && !self.in_background() {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::NotificationTapped(ref id) => {
                    if self.notification_tapped(id) && !self.in_background() {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::OpenUrl(ref url) => {
                    if self.open_url(url) && !self.in_background() {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::Launch(ref launch) => {
                    if self.launched(launch) && !self.in_background() {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::Reopen(visible) => {
                    if self.reopened(visible) && !self.in_background() {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::OpenFiles(ref files) => {
                    if self.open_files(files) && !self.in_background() {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::Transaction(ref t) => {
                    if self.transaction(t) && !self.in_background() {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::Network(ref status) => {
                    if self.network_changed(status) && !self.in_background() {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::GamePlayer(ref player) => {
                    if self.game_player_changed(player) && !self.in_background() {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::MediaCommand(command) => {
                    if self.media_command(command) && !self.in_background() {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::TrayActivated => {
                    if self.run_tray_activate() {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::MenuCommand(id) => {
                    if self.run_menu_command(id, self.panes[idx].id) {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::PointerLockLost => {
                    if self.window_pointer_lock(idx, window, false) {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::FocusChanged(focused) => {
                    self.alt_armed = false;
                    // The pointer lock ends with the focus.
                    if !focused {
                        self.window_pointer_lock(idx, window, false);
                    }
                    // Alt+Tab away leaves no underlines behind.
                    let pane = &mut self.panes[idx];
                    let mut ui = pane.menu_ui.borrow_mut();
                    if ui.cues && !ui.is_active() {
                        ui.cues = false;
                        pane.dirty = true;
                    }
                    drop(ui);
                    if self.window_focus_changed(idx, id, focused) {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::BackRequested => {
                    // Menus close first, then the app's back hook (see
                    // `app_lifecycle`); unhandled, the system goes back.
                    if self.go_back(idx) {
                        crate::platform::handle_back();
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::BackProgress(gesture) => {
                    if self.back_progress(idx, gesture) {
                        present(&mut self, &mut surfaces, idx, window, false);
                    }
                    ControlFlow::Wait
                }
                Event::SaveState => {
                    if let Some(bytes) = self.saved_state() {
                        crate::platform::save_state(bytes);
                    }
                    ControlFlow::Wait
                }
                Event::QuitRequested => {
                    let open: Vec<WindowId> = self.panes.iter().map(|p| p.id).collect();
                    if self.ask_quit(&open) {
                        ControlFlow::Exit
                    } else {
                        present(&mut self, &mut surfaces, idx, window, false);
                        ControlFlow::Wait
                    }
                }
                Event::CloseRequested if !self.ask_close(id) => {
                    // The app keeps the window (it may ask the user first).
                    present(&mut self, &mut surfaces, idx, window, false);
                    ControlFlow::Wait
                }
                Event::CloseRequested => {
                    // Close just this window; end the loop only when the last
                    // window goes away (unless the app keeps running).
                    return self.close_pane(idx, window, &mut surfaces, &mut host);
                }
                Event::ScaleFactorChanged(_) => {
                    // The bitmaps the OS drew at the old scale won't be drawn
                    // again; dropping them frees their GPU textures too.
                    crate::platform::native::clear_cache();
                    ControlFlow::Wait
                }
                _ => ControlFlow::Wait,
            };
            if flow == ControlFlow::Exit {
                return flow;
            }
            let Some(idx) = self.pane_of(wid) else {
                return flow;
            };
            // Keep up with where the window is and what state it is in.
            let info = window.info();
            if info != self.panes[idx].info {
                let pane = &mut self.panes[idx];
                let insets_changed = info.safe_area != pane.info.safe_area;
                // The keyboard moving changes where the view is laid out.
                let keyboard_moved = info.keyboard_inset != pane.info.keyboard_inset;
                // A drawn menu bar is put away in full screen, and back out
                // of it.
                let bar_moved = pane.menu_bar.is_some() && info.fullscreen != pane.info.fullscreen;
                pane.info = info;
                pane.placement.note(&info);
                self.handle.set_window_info(id, Some(info));
                let mut redraw = pane.info_read
                    || keyboard_moved
                    || bar_moved
                    || ((pane.safe_area_read || keyboard_moved) && insets_changed);
                if let Some(f) = self.on_window_change.as_mut() {
                    f(&mut self.state, id, &info);
                    for pane in &mut self.panes {
                        pane.dirty = true;
                    }
                    redraw = true;
                    if self.panes.len() > 1 {
                        crate::platform::wake::wake();
                    }
                }
                if redraw {
                    self.panes[idx].dirty = true;
                    present(&mut self, &mut surfaces, idx, window, false);
                }
            }
            // Pausing or resuming the game loop follows the state and the
            // window (minimized, focused).
            self.game_schedule();
            // An input event that changed this window may have changed what
            // the others show: bring them up to date on their wake.
            if is_input && self.panes[idx].builds != builds && self.panes.len() > 1 {
                for (j, pane) in self.panes.iter_mut().enumerate() {
                    pane.dirty |= j != idx;
                }
                crate::platform::wake::wake();
            }
            flow
        };
        (primary_attrs, handler)
    }

    /// Open the windows registered before [`run`](Self::run) (from the first
    /// event, on the primary `window`). Backends with a single window can't
    /// open them: those are dropped.
    fn start_windows(
        &mut self,
        window: &dyn crate::platform::Window,
        surfaces: &mut Vec<Option<Box<dyn Surface>>>,
    ) {
        let scale = window.scale_factor();
        self.panes[0].native = Some(window.id());
        let mut idx = 1;
        while idx < self.panes.len() {
            let attrs = self.native_attrs(self.panes[idx].open_attrs());
            match window.open_window(attrs) {
                Some(native) => {
                    self.panes[idx].native = Some(native);
                    idx += 1;
                }
                None => {
                    app_dbg(format_args!("the backend has a single window"));
                    self.panes.remove(idx);
                    surfaces.remove(idx);
                }
            }
        }
        for pane in &mut self.panes {
            pane.dark_sent = pane.attrs.dark;
            pane.info = provisional_info(&pane.attrs, scale);
            self.handle.set_window_info(pane.id, Some(pane.info));
            if let Some(native) = pane.native {
                self.handle.set_native(pane.id, native);
            }
        }
    }

    /// Open the windows [`AppHandle::open_window`] asked for, from `window`.
    fn open_requested(
        &mut self,
        window: &dyn crate::platform::Window,
        surfaces: &mut Vec<Option<Box<dyn Surface>>>,
    ) {
        for request in self.handle.take_opens() {
            let mut attrs = request.attrs;
            attrs.dark.get_or_insert(self.theme.is_dark());
            attrs
                .background
                .get_or_insert(self.theme.palette.background);
            let mut pane = Pane::new(request.id, request.view, self.handle.clone());
            pane.primary = self.panes.is_empty();
            pane.gpu.choice = self.renderer;
            pane.menu_bar = self.menu.clone();
            pane.attrs = attrs;
            // It opens at the size its content's layout allows.
            pane.fit_to_content(&mut self.state, &self.theme, self.font.get());
            let attrs = pane.open_attrs();
            let Some(native) = window.open_window(self.native_attrs(attrs.clone())) else {
                app_dbg(format_args!("the backend has a single window"));
                continue;
            };
            pane.native = Some(native);
            pane.dark_sent = attrs.dark;
            pane.info = provisional_info(&pane.attrs, window.scale_factor());
            self.handle.set_window_info(pane.id, Some(pane.info));
            self.handle.set_native(pane.id, native);
            self.panes.push(pane);
            surfaces.push(None);
        }
        // Forget closes for windows that aren't open.
        let panes = &self.panes;
        self.closing.retain(|id| panes.iter().any(|p| p.id == *id));
    }

    /// The pane showing the backend's window `native`.
    fn pane_of(&self, native: WindowId) -> Option<usize> {
        self.panes.iter().position(|p| p.native == Some(native))
    }

    /// Close pane `idx`, shown in `window`. Closing the last one ends the
    /// loop, or hides that window (`host`) when the app keeps running with
    /// none.
    fn close_pane(
        &mut self,
        idx: usize,
        window: &dyn crate::platform::Window,
        surfaces: &mut Vec<Option<Box<dyn Surface>>>,
        host: &mut Option<WindowId>,
    ) -> ControlFlow {
        let id = self.panes[idx].id;
        // The windows that belong to it go with it.
        self.close_children(id);
        let last = self.panes.len() == 1;
        // A locked pointer goes free with its window.
        if self.panes[idx].pointer.locked {
            window.set_pointer_lock(false);
        }
        self.panes.remove(idx);
        crate::widgets::remote_images_closed(id);
        surfaces.remove(idx);
        if let Some(first) = self.panes.first_mut() {
            first.primary = true;
            first.dirty = true;
        } else {
            self.reset_gamepad_nav();
        }
        self.closing.retain(|c| *c != id);
        // The windows left may all be hidden.
        self.sync_frames();
        self.handle.set_window_info(id, None);
        let open: Vec<WindowId> = self.panes.iter().map(|p| p.id).collect();
        self.handle.drop_window_requests(&open);
        if last {
            if self.exit_on_last_closed {
                return ControlFlow::Exit;
            }
            if host.is_none() {
                window.set_visible(false);
                *host = Some(window.id());
                return ControlFlow::Wait;
            }
        }
        window.close_window();
        ControlFlow::Wait
    }
}

/// What a window just opened with `attrs` will be, until the backend says.
fn provisional_info(attrs: &WindowAttributes, scale: ScaleFactor) -> crate::platform::WindowInfo {
    crate::platform::WindowInfo {
        position: attrs.position.map(|(x, y)| Point::new(x as f64, y as f64)),
        inner_size: attrs.logical_size,
        outer_size: attrs.logical_size,
        scale,
        maximized: attrs.maximized,
        minimized: false,
        fullscreen: attrs.fullscreen,
        work_area: None,
        safe_area: crate::geometry::Insets::ZERO,
        keyboard_inset: 0.0,
        restored_position: attrs.position.map(|(x, y)| Point::new(x as f64, y as f64)),
        restored_size: attrs.logical_size,
    }
}

impl<S: 'static> App<S> {
    /// Route a key press through the menus: an open menu or a focused menu bar
    /// takes every key; then the menu bar's own keys (F10, Alt+letter), the
    /// context-menu keys (Menu, Shift+F10) and the menu bar's shortcuts. Alt on
    /// its own only arms [`alt_release`](Self::alt_release). On an Apple
    /// host Option types characters: neither alone nor with a letter does it
    /// reach for the menu bar. Returns whether the key was used.
    fn menu_key(&mut self, idx: usize, code: KeyCode, mods: Modifiers) -> bool {
        let apple = crate::platform::apple_keys();
        if code == KeyCode::Alt && apple {
            self.alt_armed = false;
            return false;
        }
        if code == KeyCode::Alt {
            let pane = &mut self.panes[idx];
            self.alt_armed = pane.menu_bar.is_some() || pane.menu_ui.borrow().is_active();
            // Holding Alt shows the drawn menu bar's mnemonics.
            let mut ui = pane.menu_ui.borrow_mut();
            let show = pane.menu_bar.is_some() && !ui.cues;
            ui.cues |= show;
            pane.dirty |= show;
            return show;
        }
        self.alt_armed = false;
        if let Some(used) = self.menu_nav(idx, menu_key_of(code, self.theme.is_rtl())) {
            return used;
        }
        let App {
            state,
            theme,
            font,
            panes,
            menu,
            ..
        } = self;
        let font = font.get();
        let pane = &mut panes[idx];
        let plain = !(mods.shift || mods.ctrl || mods.alt || mods.meta);
        let has_bar = pane.menu_bar.is_some();
        if code == KeyCode::F10 && plain && has_bar && pane.menu_ui.borrow_mut().focus_bar() {
            pane.dirty = true;
            return true;
        }
        let shift_only = mods.shift && !(mods.ctrl || mods.alt || mods.meta);
        if (code == KeyCode::ContextMenu || (code == KeyCode::F10 && shift_only))
            && pane.context_by_key(state, theme, font)
        {
            return true;
        }
        if has_bar
            && !apple
            && mods.alt
            && !(mods.ctrl || mods.meta)
            && let KeyCode::Char(c) = code
            && pane.menu_ui.borrow_mut().open_by_mnemonic(c)
        {
            pane.dirty = true;
            return true;
        }
        // Shortcuts, unless the key edits the focused text (Ctrl+C in a field
        // copies its selection rather than running Edit > Copy).
        let Some(menu) = menu.clone() else {
            return false;
        };
        if pane.focused_is_editable() && map_key(code, mods).is_some() {
            return false;
        }
        let bar = menu(state);
        match bar.find_shortcut(code, mods) {
            Some(item) => {
                item.activate_in(state, pane.id);
                for pane in panes.iter_mut() {
                    pane.dirty = true;
                }
                true
            }
            None => false,
        }
    }

    /// Typed text while a menu is open: its first character is a mnemonic.
    fn menu_text(&mut self, idx: usize, text: &str) -> bool {
        let key = text
            .chars()
            .next()
            .and_then(|c| c.to_lowercase().next())
            .map(crate::widgets::menus::MenuKey::Char);
        self.alt_armed = false;
        self.menu_nav(idx, key).unwrap_or(false)
    }

    /// Hand `key` to pane `idx`'s open menu or focused menu bar. `None` when no
    /// menu is active there; otherwise whether the key was used (keys menus
    /// don't navigate with are swallowed while one is open).
    fn menu_nav(
        &mut self,
        idx: usize,
        key: Option<crate::widgets::menus::MenuKey>,
    ) -> Option<bool> {
        use crate::widgets::menus::KeyResult;
        let App {
            state,
            theme,
            font,
            panes,
            ..
        } = self;
        let pane = &mut panes[idx];
        if !pane.menu_ui.borrow().is_active() {
            return None;
        }
        pane.ensure_tree(state, theme, font.get());
        let result = match key {
            Some(key) => pane.menu_ui.borrow_mut().handle_key(key),
            None => KeyResult::Handled,
        };
        match result {
            KeyResult::Ignored => return Some(false),
            KeyResult::Handled => pane.dirty = true,
            KeyResult::Activate(id) => {
                pane.handlers.dispatch(id, state);
                for pane in panes.iter_mut() {
                    pane.dirty = true;
                }
            }
        }
        Some(true)
    }

    /// Alt was released: if nothing else was pressed since it went down, focus
    /// the menu bar (or leave the menus). Returns whether anything changed.
    fn alt_release(&mut self, idx: usize) -> bool {
        if !std::mem::take(&mut self.alt_armed) {
            // Alt went with another key: hide the cues it showed, unless the
            // keyboard went on into the menus.
            let pane = &mut self.panes[idx];
            let mut ui = pane.menu_ui.borrow_mut();
            let hide = ui.cues && !ui.is_active();
            ui.cues &= !hide;
            pane.dirty |= hide;
            return hide;
        }
        let App {
            state,
            theme,
            font,
            panes,
            ..
        } = self;
        let pane = &mut panes[idx];
        pane.ensure_tree(state, theme, font.get());
        let changed = {
            let mut ui = pane.menu_ui.borrow_mut();
            if ui.is_active() {
                ui.close();
                true
            } else {
                ui.focus_bar()
            }
        };
        pane.dirty |= changed;
        changed
    }

    /// Run the menu bar command with native id `id` (from
    /// [`Event::MenuCommand`]), picked from `window`. Returns whether it ran.
    fn run_menu_command(&mut self, id: u32, window: WindowId) -> bool {
        if id >= crate::platform::DOCK_ID_BASE {
            return self.run_dock_command(id);
        }
        let ran = if id >= crate::platform::TRAY_ID_BASE {
            let Some(tray) = self.tray.clone() else {
                return false;
            };
            tray(&self.state).activate_command(id, &mut self.state, window)
        } else {
            let Some(menu) = self.menu.clone() else {
                return false;
            };
            menu(&self.state).activate_in(id, &mut self.state, window)
        };
        if ran {
            for pane in &mut self.panes {
                pane.dirty = true;
            }
        }
        ran
    }

    /// Run the tray icon's click action ([`Event::TrayActivated`]). Returns
    /// whether it ran.
    fn run_tray_activate(&mut self) -> bool {
        let Some(tray) = self.tray.clone() else {
            return false;
        };
        let ran = tray(&self.state).activate(&mut self.state);
        if ran {
            for pane in &mut self.panes {
                pane.dirty = true;
            }
        }
        ran
    }

    /// Hand the tray icon to `window` when it changed.
    fn sync_tray(&mut self, window: &dyn crate::platform::Window) {
        let Some(tray) = self.tray.clone() else {
            return;
        };
        let native = tray(&self.state).to_native();
        if self.native_tray.as_ref() == Some(&native) {
            return;
        }
        let shown = window.set_tray(Some(&native));
        crate::platform::shell::set_tray_shown(shown);
        self.native_tray = Some(native);
    }

    /// Hand the menu bar to pane `idx`'s `window` as a native one when it
    /// changed. Where the platform shows it, the window stops drawing its own.
    /// Every window gets it: where menu bars are per window (Windows), each
    /// has its own; macOS has one for the app, which the backend sets once.
    fn sync_menu_bar(&mut self, idx: usize, window: &dyn crate::platform::Window) {
        if self.menu_in_window || self.native_menu_unsupported {
            return;
        }
        let Some(menu) = self.menu.clone() else {
            return;
        };
        // The application menu is named after the app (the bundle's name,
        // or `App::app_info`'s), else the primary window's title as the app
        // started, kept when that window closes.
        let name = self.menu_app_name.get_or_insert_with(|| {
            crate::platform::declared_name()
                .or_else(|| Some(self.panes[0].attrs.title.clone()).filter(|t| !t.is_empty()))
                .unwrap_or_else(|| crate::platform::app_info().name)
        });
        let native = menu(&self.state).to_native(name);
        let pane = &mut self.panes[idx];
        if pane.native_menu.as_ref() == Some(&native) {
            return;
        }
        let shown = window.set_menu_bar(&native);
        pane.native_menu = Some(native);
        self.native_menu_unsupported = !shown;
        if shown && pane.menu_bar.is_some() {
            pane.menu_bar = None;
            pane.dirty = true;
        }
    }

    /// A context menu just opened in pane `idx`: show it as the platform's
    /// own popup menu where there is one (and the menus aren't drawn in the
    /// window by choice), and run what was picked. The drawn menu stays open
    /// where the platform has none.
    /// A tap the app's view took on a live select: its own menu opens
    /// (`Window::open_native_menu`), or, where the window can't open it,
    /// the tap opens Stipple's list as on a picture.
    fn native_select_menu(&mut self, idx: usize, window: &dyn crate::platform::Window) {
        let Some((id, at)) = self.panes[idx].os_select_tap.take() else {
            return;
        };
        if !window.open_native_menu(id) {
            self.pane_click_at(idx, at);
        }
    }

    fn native_context_menu(&mut self, idx: usize, window: &dyn crate::platform::Window) {
        use crate::platform::MenuPopup;
        use crate::widgets::menus::MenuRoot;
        if self.menu_in_window || self.native_popup_unsupported {
            return;
        }
        let pane = &mut self.panes[idx];
        let Some(MenuRoot::Context { id, at }) = pane.menu_ui.borrow().root else {
            return;
        };
        let Some((_, menu)) = pane.context_menus.iter().find(|(m, _)| *m == id) else {
            return;
        };
        let native = menu.to_native();
        let keyboard = pane.menu_ui.borrow().cues;
        // Not drawn meanwhile (and the next frame shows it closed).
        pane.menu_ui.borrow_mut().close();
        pane.dirty = true;
        match window.popup_menu(&native, at) {
            MenuPopup::Unsupported => {
                self.native_popup_unsupported = true;
                pane.menu_ui.borrow_mut().open_context(id, at, keyboard);
            }
            MenuPopup::Dismissed => {}
            MenuPopup::Picked(cmd) => {
                let action = menu.command(cmd).and_then(|item| item.action());
                let id = pane.id;
                if let Some(action) = action {
                    (action.borrow_mut())(&mut self.state, id);
                    for pane in &mut self.panes {
                        pane.dirty = true;
                    }
                }
            }
        }
    }

    /// Press `code` with `modifiers` in the primary window, as a key event
    /// from the platform would: menus and shortcuts first, then the focused
    /// element (Tab moves focus). For tests and scripted input. Returns whether
    /// anything handled it.
    pub fn press_key_code(&mut self, code: KeyCode, modifiers: Modifiers) -> bool {
        if self.menu_key(0, code, modifiers) {
            return true;
        }
        if code == KeyCode::Tab {
            return self.tab_key(0, modifiers);
        }
        map_key(code, modifiers).is_some_and(|input| {
            let escape = input == KeyInput::Escape;
            self.pane_press_key(0, input) || (escape && self.escape_back(0))
        })
    }

    /// Release `code` in the primary window: Alt released on its own focuses
    /// the menu bar. Returns whether anything changed.
    pub fn release_key_code(&mut self, code: KeyCode) -> bool {
        code == KeyCode::Alt && self.alt_release(0)
    }

    /// Route a secondary (right) click at `pos` in the primary window: it opens
    /// the context menu of the element there. Returns whether anything
    /// handled it.
    pub fn right_click_at(&mut self, pos: Point) -> bool {
        self.pane_context_at(0, pos)
    }

    /// Run the menu bar command with native id `id`, as a pick from a native
    /// menu bar does (see [`MenuBar::commands`](crate::core::MenuBar::commands)).
    pub fn menu_command(&mut self, id: u32) -> bool {
        self.run_menu_command(id, WindowId::PRIMARY)
    }

    /// Click the tray icon, as [`Event::TrayActivated`] does. Returns whether
    /// a click action ran.
    pub fn tray_activate(&mut self) -> bool {
        self.run_tray_activate()
    }
}

/// The menu navigation key for `code`, if menus use it. In a mirrored (`rtl`)
/// UI the menu bar runs right to left and submenus open leftwards, so Left and
/// Right swap.
fn menu_key_of(code: KeyCode, rtl: bool) -> Option<crate::widgets::menus::MenuKey> {
    use crate::widgets::menus::MenuKey;
    Some(match code {
        KeyCode::ArrowUp => MenuKey::Up,
        KeyCode::ArrowDown => MenuKey::Down,
        KeyCode::ArrowLeft if rtl => MenuKey::Right,
        KeyCode::ArrowRight if rtl => MenuKey::Left,
        KeyCode::ArrowLeft => MenuKey::Left,
        KeyCode::ArrowRight => MenuKey::Right,
        KeyCode::Home => MenuKey::Home,
        KeyCode::End => MenuKey::End,
        KeyCode::Enter => MenuKey::Enter,
        KeyCode::Escape => MenuKey::Escape,
        KeyCode::Tab => MenuKey::Tab,
        KeyCode::Space => MenuKey::Char(' '),
        KeyCode::Char(c) => MenuKey::Char(c.to_lowercase().next()?),
        _ => return None,
    })
}

/// Translate a platform [`KeyCode`] (plus active `modifiers`) into a core
/// [`KeyInput`] editing command. Character input arrives via [`Event::Text`], so
/// only editing/navigation keys map here. Shift turns caret motions into
/// selection-extending motions; Ctrl/Cmd+Z undoes and Ctrl+Y or
/// Ctrl/Cmd+Shift+Z redoes; Ctrl+Home and Ctrl+End go to the text's start
/// and end. The rest follows the host (see [`map_key_for`]): on Windows and
/// Linux, Ctrl+A selects all and Ctrl moves and deletes by word; on an Apple
/// host (macOS, iOS, a browser on a Mac, iPhone or iPad), Cmd+A selects all,
/// Option moves and deletes by word, Option+Up and Down by paragraph,
/// Cmd+arrows go to the line's and the text's ends, and Control takes
/// Cocoa's text bindings (Ctrl+A, E, F, B, N, P, D, H, K and V).
fn map_key(code: KeyCode, modifiers: Modifiers) -> Option<KeyInput> {
    map_key_for(code, modifiers, crate::platform::apple_keys())
}

/// [`map_key`] with the platform convention explicit, so both can be tested.
/// On an Apple host (`mac`) the word modifier is Alt (Option);
/// Cmd+Left/Right (and Ctrl+Left/Right) are Home and End, Cmd+Up/Down the
/// text's start and end, Option+Up/Down a paragraph's (Cocoa's
/// `moveBackward:` and `moveToBeginningOfParagraph:`, `moveForward:` and
/// `moveToEndOfParagraph:`), Cmd+Backspace deletes to the line's start;
/// Cmd+A selects all, while Control and a letter is Cocoa's binding for it
/// ([`cocoa_control`]); PageUp and PageDown scroll a page and leave the caret
/// (Cocoa's `scrollPageUp:`), Option with them moves it (`pageUp:`) and
/// Shift selects (`pageUpAndModifySelection:`); Home and End scroll to the
/// text's start and end and leave the caret (`scrollToBeginningOfDocument:`),
/// Shift with them selecting to there
/// (`moveToBeginningOfDocumentAndModifySelection:`), and Ctrl+Home and
/// Ctrl+End move the caret there. Elsewhere the word modifier
/// is Ctrl, Ctrl+A (or the logo key and A) selects all, Alt+Up/Down are Up
/// and Down, PageUp and PageDown move the caret a page, and Home and End to
/// the line's start and end, Shift selecting. With Ctrl or Cmd (the logo
/// key) held, PageUp and PageDown are the app's (a tab's switch), on every
/// host.
fn map_key_for(code: KeyCode, modifiers: Modifiers, mac: bool) -> Option<KeyInput> {
    let shift = modifiers.shift;
    let command = modifiers.ctrl || modifiers.meta;
    if mac
        && modifiers.ctrl
        && !(modifiers.meta || modifiers.alt)
        && let KeyCode::Char(c) = code
        && let Some(input) = cocoa_control(c.to_ascii_lowercase(), shift)
    {
        return Some(input);
    }
    let word = if mac { modifiers.alt } else { modifiers.ctrl };
    // To the line's ends: Cmd+Left/Right, and Ctrl+Left/Right (Cocoa's
    // moveToLeftEndOfLine:), on an Apple host.
    let line = mac && (modifiers.meta || modifiers.ctrl);
    // To the text's ends: Cmd+Up/Down on an Apple host.
    let doc = mac && modifiers.meta;
    // To a paragraph's ends, then the next one's: Option+Up/Down there.
    let paragraph = mac && modifiers.alt && !(modifiers.meta || modifiers.ctrl);
    // Ctrl+A goes to the line's start on an Apple host (above).
    let select_all = if mac { modifiers.meta } else { command };
    // PageUp and PageDown alone scroll on an Apple host, leaving the caret;
    // with Option they move it, as they do alone elsewhere.
    let scroll_page = mac && !modifiers.alt;
    Some(match code {
        KeyCode::PageUp | KeyCode::PageDown if command => return None,
        KeyCode::PageUp if shift => KeyInput::SelectPageUp,
        KeyCode::PageDown if shift => KeyInput::SelectPageDown,
        KeyCode::PageUp if scroll_page => KeyInput::ScrollPageUp,
        KeyCode::PageDown if scroll_page => KeyInput::ScrollPageDown,
        KeyCode::PageUp => KeyInput::PageUp,
        KeyCode::PageDown => KeyInput::PageDown,
        KeyCode::ArrowLeft if line && shift => KeyInput::SelectHome,
        KeyCode::ArrowLeft if line => KeyInput::Home,
        KeyCode::ArrowRight if line && shift => KeyInput::SelectEnd,
        KeyCode::ArrowRight if line => KeyInput::End,
        KeyCode::ArrowUp if doc && shift => KeyInput::SelectDocumentStart,
        KeyCode::ArrowUp if doc => KeyInput::DocumentStart,
        KeyCode::ArrowDown if doc && shift => KeyInput::SelectDocumentEnd,
        KeyCode::ArrowDown if doc => KeyInput::DocumentEnd,
        KeyCode::ArrowUp if paragraph && shift => KeyInput::SelectParagraphStart,
        KeyCode::ArrowUp if paragraph => KeyInput::ParagraphStart,
        KeyCode::ArrowDown if paragraph && shift => KeyInput::SelectParagraphEnd,
        KeyCode::ArrowDown if paragraph => KeyInput::ParagraphEnd,
        KeyCode::Home if modifiers.ctrl && shift => KeyInput::SelectDocumentStart,
        KeyCode::Home if modifiers.ctrl => KeyInput::DocumentStart,
        KeyCode::End if modifiers.ctrl && shift => KeyInput::SelectDocumentEnd,
        KeyCode::End if modifiers.ctrl => KeyInput::DocumentEnd,
        // Cocoa's Home and End scroll the text, and select to its ends.
        KeyCode::Home if mac && shift => KeyInput::SelectDocumentStart,
        KeyCode::Home if mac => KeyInput::ScrollToStart,
        KeyCode::End if mac && shift => KeyInput::SelectDocumentEnd,
        KeyCode::End if mac => KeyInput::ScrollToEnd,
        KeyCode::Backspace if mac && modifiers.meta => KeyInput::DeleteToLineStart,
        KeyCode::Backspace if word => KeyInput::DeleteWordBackward,
        KeyCode::Backspace => KeyInput::Backspace,
        KeyCode::Delete if word => KeyInput::DeleteWordForward,
        KeyCode::Delete => KeyInput::Delete,
        KeyCode::ArrowLeft if word && shift => KeyInput::SelectWordLeft,
        KeyCode::ArrowLeft if word => KeyInput::WordLeft,
        KeyCode::ArrowRight if word && shift => KeyInput::SelectWordRight,
        KeyCode::ArrowRight if word => KeyInput::WordRight,
        KeyCode::ArrowLeft if shift => KeyInput::SelectLeft,
        KeyCode::ArrowLeft => KeyInput::Left,
        KeyCode::ArrowRight if shift => KeyInput::SelectRight,
        KeyCode::ArrowRight => KeyInput::Right,
        KeyCode::ArrowUp if shift => KeyInput::SelectUp,
        KeyCode::ArrowUp => KeyInput::Up,
        KeyCode::ArrowDown if shift => KeyInput::SelectDown,
        KeyCode::ArrowDown => KeyInput::Down,
        KeyCode::Home if shift => KeyInput::SelectHome,
        KeyCode::Home => KeyInput::Home,
        KeyCode::End if shift => KeyInput::SelectEnd,
        KeyCode::End => KeyInput::End,
        KeyCode::Char('a') | KeyCode::Char('A') if select_all => KeyInput::SelectAll,
        KeyCode::Char('c') | KeyCode::Char('C') if command => KeyInput::Copy,
        KeyCode::Char('x') | KeyCode::Char('X') if command => KeyInput::Cut,
        KeyCode::Char('v') | KeyCode::Char('V') if command => KeyInput::Paste,
        // With Shift held the backend may report the shifted keysym ('Z').
        KeyCode::Char('z') | KeyCode::Char('Z') if command && shift => KeyInput::Redo,
        KeyCode::Char('z') | KeyCode::Char('Z') if command => KeyInput::Undo,
        KeyCode::Char('y') | KeyCode::Char('Y') if modifiers.ctrl && !mac => KeyInput::Redo,
        KeyCode::Enter => KeyInput::Enter,
        KeyCode::Escape => KeyInput::Escape,
        _ => return None,
    })
}

/// Cocoa's Control bindings for text, from AppKit's `StandardKeyBinding.dict`,
/// for Control and the letter `c` (`shift`: with Shift, which selects) on an
/// Apple host: Ctrl+A and E to the start and end of the line
/// (`moveToBeginningOfParagraph:`, `moveToEndOfParagraph:`), F and B a
/// character forward and back, N and P a line down and up, V a page down
/// (`pageDown:`; Cmd+V pastes there), D deletes forward, H back, and K to
/// the line's end (`deleteToEndOfParagraph:`). `None` for the others
/// (Ctrl+C, X, Z, which stay the clipboard's and undo's).
fn cocoa_control(c: char, shift: bool) -> Option<KeyInput> {
    Some(match (c, shift) {
        ('a', false) => KeyInput::Home,
        ('a', true) => KeyInput::SelectHome,
        ('e', false) => KeyInput::End,
        ('e', true) => KeyInput::SelectEnd,
        ('f', false) => KeyInput::Right,
        ('f', true) => KeyInput::SelectRight,
        ('b', false) => KeyInput::Left,
        ('b', true) => KeyInput::SelectLeft,
        ('n', false) => KeyInput::Down,
        ('n', true) => KeyInput::SelectDown,
        ('p', false) => KeyInput::Up,
        ('p', true) => KeyInput::SelectUp,
        ('v', false) => KeyInput::PageDown,
        ('v', true) => KeyInput::SelectPageDown,
        ('d', false) => KeyInput::Delete,
        ('h', false) => KeyInput::Backspace,
        ('k', false) => KeyInput::DeleteToLineEnd,
        _ => return None,
    })
}

/// What an element that doesn't edit text gets for a key that moves to the
/// text's start or end: Home or End (a list's first or last row, a log's
/// top or end), with Shift its selecting kin; for one that moves by
/// paragraph (Option+Up and Down on an Apple host), Up and Down, as the keys
/// were before they moved by paragraph; for one that scrolls a page past
/// the caret (PageUp and PageDown on an Apple host), PageUp and PageDown:
/// with no caret, paging is scrolling; and for one that scrolls to the
/// text's ends (Home and End there), Home and End.
fn document_as_line(input: KeyInput) -> KeyInput {
    match input {
        KeyInput::ScrollToStart => KeyInput::Home,
        KeyInput::ScrollToEnd => KeyInput::End,
        KeyInput::DocumentStart => KeyInput::Home,
        KeyInput::DocumentEnd => KeyInput::End,
        KeyInput::SelectDocumentStart => KeyInput::SelectHome,
        KeyInput::SelectDocumentEnd => KeyInput::SelectEnd,
        KeyInput::ParagraphStart => KeyInput::Up,
        KeyInput::ParagraphEnd => KeyInput::Down,
        KeyInput::SelectParagraphStart => KeyInput::SelectUp,
        KeyInput::SelectParagraphEnd => KeyInput::SelectDown,
        KeyInput::ScrollPageUp => KeyInput::PageUp,
        KeyInput::ScrollPageDown => KeyInput::PageDown,
        other => other,
    }
}

/// The common imports for building a Stipple app.
pub mod prelude {
    pub use crate::anim::SpringParams;
    pub use crate::anim::{Easing, Spring, Tween};
    pub use crate::core::Role;
    pub use crate::core::{
        Align, Anchor, AppHandle, BoxStyle, Cx, Element, KeyInput, OverlaySpec, TimerId, View,
    };
    pub use crate::core::{AnimProp, Effect, ElementKey, Interaction, Transition};
    pub use crate::core::{CanvasId, ViewportId};
    pub use crate::core::{DROP_FADE, DropState};
    pub use crate::core::{FocusGroup, Handled};
    pub use crate::core::{Menu, MenuBar, MenuItem, MenuRole, Shortcut, Tray};
    pub use crate::core::{PointerEvent, PointerEventKind, WheelEvent};
    pub use crate::geometry::Transform;
    pub use crate::geometry::{Insets, PhysicalSize, Point, Rect, ScaleFactor, Size};
    pub use crate::layout::{Axis, LayoutDirection, Track};
    pub use crate::platform::Notification;
    pub use crate::platform::PointerButton;
    pub use crate::platform::dialog::{MessageBox, MessageKind, MessageResponse};
    pub use crate::platform::{Autocapitalize, Autofill, EnterAction, InputKind};
    pub use crate::platform::{BackGesture, KeyCode, Lifecycle, Modifiers};
    pub use crate::platform::{CursorIcon, DragOffer, DropData, UserAttention, WindowRequest};
    pub use crate::platform::{KeyEvent, OptionAsMeta, PhysicalKey};
    pub use crate::platform::{Orientation, Orientations};
    pub use crate::platform::{WindowAttributes, WindowId, WindowInfo};
    pub use crate::render::Ellipsis;
    pub use crate::render::{
        AnimatedImage, BlendMode, Canvas, Color, Font, GlyphRun, ImageFit, Path, Pixmap,
        StrokeStyle, Svg, TextDirection,
    };
    pub use crate::render::{Decoration, FontStyle, FontWeight, TextPaint, UnderlineStyle};
    pub use crate::render::{FloatImage, FlowItem, FlowOptions, FlowShape, TextFlow, WrapSide};
    pub use crate::render::{InlineIcon, RichText, SpanStyle, TextOutline, TextShadow};
    pub use crate::style::Theme;
    pub use crate::style::{FocusLook, MotionTokens, Palette, ScrollBarLook, Spacing, Typography};
    pub use crate::widgets::{
        AppBar, BottomSheet, NavStack, PageTransition, SheetDetent, app_bar, bottom_sheet,
        nav_stack,
    };
    pub use crate::widgets::{BlockKind, Marks, RichDocument, RichEditor, RichImage, rich_editor};
    pub use crate::widgets::{
        Button, EditBuffer, TextInput, Toggle, Variant, button, checkbox, column, dialog, divider,
        grid, heading, label, open_menu, panel, paragraph, progress_bar, radio, row, scroll,
        scroll_both, scroll_horizontal, slider, spacer, spinner, swatch, switch, tabs, text_area,
        text_field, tooltip, viewport,
    };
    pub use crate::widgets::{
        Chip, ColorPicker, PasswordField, Tab, TabBar, TabBarState, TabIndicator, chip,
        choice_chips, color_button, color_picker, filter_chips, password_field, tab_bar,
    };
    pub use crate::widgets::{
        Column, ListState, SelectionMode, SortOrder, TableSpec, TableState, TreeModel, TreeSpec,
        TreeState, VirtualList, table, tree, virtual_list,
    };
    pub use crate::widgets::{ComboBox, combo_box};
    pub use crate::widgets::{ImageLoader, animated_image, image, remote_image, svg};
    pub use crate::widgets::{
        NavBadge, NavIcon, NavItem, NavLook, NavigationBar, navigation_bar, navigation_rail,
        page_stack, safe_area,
    };
    pub use crate::widgets::{
        NumberInput, Select, SplitPane, ToastKind, ToastPlacement, Toasts, ToolButton,
        number_input, select, split_pane, toasts, tool_button, tool_separator, toolbar,
    };
    pub use crate::widgets::{
        RefreshState, SwipeAction, SwipeActions, SwipeState, pull_to_refresh, swipe_row,
    };
    pub use crate::widgets::{ScrollAlign, TextView, TextViewOptions, text_view};
    pub use crate::{App, CloseResponse};
    pub use std::time::Duration;
}

/// A diagnostic line on stderr when `STIPPLE_APP_DEBUG` is set: what a press,
/// a release and each present did (CI turns it on to explain a missed click).
fn app_dbg(args: std::fmt::Arguments<'_>) {
    use std::sync::OnceLock;
    static ON: OnceLock<bool> = OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("STIPPLE_APP_DEBUG").is_some()) {
        // Milliseconds since the first line, to see where time goes.
        static START: OnceLock<std::time::Instant> = OnceLock::new();
        let ms = START
            .get_or_init(std::time::Instant::now)
            .elapsed()
            .as_millis();
        eprintln!("stipple app: [{ms} ms] {args}");
    }
}

/// Map the semantic accessibility tree into the platform-neutral mirror the
/// backend's OS bridge consumes (NSAccessibility / UIA / AT-SPI).
pub(crate) fn to_platform_a11y(node: &crate::core::AccessNode) -> crate::platform::A11yNode {
    use crate::core::Role;
    use crate::platform::A11yRole;
    let role = match node.role {
        Role::Window => A11yRole::Window,
        Role::Group => A11yRole::Group,
        Role::Button => A11yRole::Button,
        Role::TextField => A11yRole::TextField,
        Role::Text => A11yRole::Text,
        Role::List => A11yRole::List,
        Role::ListItem => A11yRole::ListItem,
        Role::Table => A11yRole::Table,
        Role::Row => A11yRole::Row,
        Role::Cell => A11yRole::Cell,
        Role::ColumnHeader => A11yRole::ColumnHeader,
        Role::Tree => A11yRole::Tree,
        Role::TreeItem => A11yRole::TreeItem,
        Role::MenuBar => A11yRole::MenuBar,
        Role::Menu => A11yRole::Menu,
        Role::MenuItem => A11yRole::MenuItem,
        Role::ComboBox => A11yRole::ComboBox,
        Role::SpinButton => A11yRole::SpinButton,
        Role::CheckBox => A11yRole::CheckBox,
        Role::RadioButton => A11yRole::RadioButton,
        Role::Switch => A11yRole::Switch,
        Role::Splitter => A11yRole::Splitter,
        Role::Slider => A11yRole::Slider,
        Role::ProgressBar => A11yRole::ProgressBar,
        Role::Toolbar => A11yRole::Toolbar,
        Role::Separator => A11yRole::Separator,
        Role::Alert => A11yRole::Alert,
        Role::TabList => A11yRole::TabList,
        Role::Tab => A11yRole::Tab,
        Role::PasswordField => A11yRole::PasswordField,
        Role::Dialog => A11yRole::Dialog,
        Role::ScrollBar => A11yRole::ScrollBar,
    };
    let scroll = |s: crate::core::AccessScroll| crate::platform::access::A11yScroll {
        offset: s.offset,
        max: s.max,
        viewport: s.viewport,
        horizontal: s.horizontal,
        rtl: s.rtl,
    };
    crate::platform::A11yNode {
        identity: node.identity.get(),
        role,
        name: node.name.clone(),
        bounds: (
            node.bounds.min_x(),
            node.bounds.min_y(),
            node.bounds.width(),
            node.bounds.height(),
        ),
        focused: node.focused,
        selected: node.selected,
        expanded: node.expanded,
        checked: node.checked,
        caret: node.caret,
        text_selection: node.text_selection,
        id: node.id.clone(),
        labelled_by: node.labelled_by.clone(),
        controls: node.controls.clone(),
        level: node.level,
        position: node
            .position
            .map(|p| crate::platform::access::A11yPosition {
                index: p.index,
                count: p.count,
            }),
        placeholder: node.placeholder.clone(),
        scroll: node.scroll.map(scroll),
        scroll_x: node.scroll_x.map(scroll),
        scroll_bar: node.scroll_bar.map(scroll),
        range: node.range.map(|r| crate::platform::access::A11yRange {
            value: r.value,
            min: r.min,
            max: r.max,
            step: r.step,
            rtl: r.rtl,
        }),
        table: node.table.map(|t| crate::platform::access::A11yTable {
            rows: t.rows,
            columns: t.columns,
            frozen: t.frozen,
        }),
        cell: node.cell.map(|c| crate::platform::access::A11yCell {
            row: c.row,
            column: c.column,
        }),
        font: node
            .font
            .as_ref()
            .map(|f| crate::platform::access::A11yFont {
                family: f.family.clone(),
                size: f.size,
                weight: f.weight,
                italic: f.italic,
            }),
        runs: crate::platform::access::A11yRuns(node.run_source().map(|s| {
            std::sync::Arc::new(crate::core::a11y::PlatformRuns(s.clone())) as std::sync::Arc<_>
        })),
        native_view: node.native_view,
        children: node.children.iter().map(to_platform_a11y).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::{button, column};

    struct Counter {
        n: i64,
    }

    /// A counter view: a single 200×80 button at the window origin that
    /// increments the count. Fixed geometry keeps the hit point predictable.
    fn counter_app() -> App<Counter> {
        App::new(
            Counter { n: 0 },
            |_state: &Counter, cx: &mut Cx<Counter>| {
                column(vec![
                    button(cx, "")
                        .width(200.0)
                        .height(80.0)
                        .on_tap(cx, |s| s.n += 1),
                ])
            },
        )
        .no_font()
        .logical_size(Size::new(200.0, 80.0))
    }

    #[test]
    fn click_dispatches_handler_and_mutates_state() {
        let mut app = counter_app();
        assert_eq!(app.state().n, 0);
        // Click inside the button.
        assert!(app.click_at(Point::new(100.0, 40.0)));
        assert_eq!(app.state().n, 1);
        app.click_at(Point::new(100.0, 40.0));
        assert_eq!(app.state().n, 2);
    }

    #[test]
    fn click_outside_any_handler_is_a_noop() {
        let mut app = counter_app().logical_size(Size::new(400.0, 400.0));
        // (300, 300) is outside the 200×80 button.
        assert!(!app.click_at(Point::new(300.0, 300.0)));
        assert_eq!(app.state().n, 0);
    }

    #[test]
    fn render_once_matches_window_size() {
        let mut app = counter_app();
        assert_eq!(
            app.render_once().size(),
            crate::geometry::PhysicalSize::new(200, 80)
        );
    }

    #[test]
    fn input_forwards_to_a_viewport_sink_in_local_coords() {
        use crate::core::{ViewportEvent, ViewportId, collect_viewports};
        use std::cell::RefCell;
        use std::rc::Rc;

        let vid = ViewportId(7);
        let log: Rc<RefCell<Vec<(ViewportId, ViewportEvent)>>> = Rc::new(RefCell::new(Vec::new()));
        let sink_log = log.clone();
        let mut app = App::new((), move |_s: &(), _cx: &mut Cx<()>| {
            column(vec![Element::viewport(vid).width(100.0).height(80.0)])
        })
        .no_font()
        .logical_size(Size::new(200.0, 150.0))
        .on_viewport_input(move |id, ev| sink_log.borrow_mut().push((id, ev)));

        // Build the tree, then find the viewport's on-screen rect.
        app.render_once();
        let mut vps = Vec::new();
        collect_viewports(app.panes[0].tree.as_ref().unwrap(), &mut vps);
        let (_, bounds) = vps[0];
        let inside = Point::new(bounds.min_x() + 10.0, bounds.min_y() + 5.0);

        // Press inside: forwarded as local (10,5) and grabs keyboard focus.
        assert!(app.try_forward_pointer(0, inside, PointerKind::Down(0)));
        assert_eq!(app.panes[0].input_viewport, Some(vid));
        // Typed text now routes to the viewport (it holds input focus)...
        assert!(app.try_forward_key(0, KeyInput::Text("x".into())));
        // ...and release forwards too.
        assert!(app.try_forward_pointer(0, inside, PointerKind::Up(0)));
        // A point outside the viewport is never forwarded.
        let outside = Point::new(bounds.max_x() + 50.0, bounds.max_y() + 50.0);
        assert!(!app.try_forward_pointer(0, outside, PointerKind::Move));

        let got = log.borrow();
        assert_eq!(got.len(), 3, "down + key + up");
        assert!(
            matches!(&got[0], (v, ViewportEvent::PointerDown { local, button: 0 })
                if *v == vid && *local == Point::new(10.0, 5.0)),
            "press forwarded with local coords, got {:?}",
            got[0]
        );
        assert!(matches!(&got[1].1, ViewportEvent::Key(KeyInput::Text(t)) if t == "x"));
        assert!(matches!(
            got[2].1,
            ViewportEvent::PointerUp { button: 0, .. }
        ));
    }

    #[test]
    fn external_viewport_content_is_read_and_composited_on_the_cpu() {
        use crate::core::ViewportId;
        use crate::geometry::PhysicalSize;
        use crate::render::ExternalImage;
        use crate::widgets::viewport;

        let vid = ViewportId(1);
        let mut app = App::new((), move |_s: &(), cx: &mut Cx<()>| {
            column(vec![viewport(cx, vid, 40.0, 30.0)])
                .padding(crate::geometry::Insets::uniform(10.0))
        })
        .no_font()
        .logical_size(Size::new(100.0, 60.0));
        let mut content = Pixmap::new(PhysicalSize::new(40, 30));
        for px in content.as_bytes_mut().as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[0, 200, 100, 255]);
        }
        let image = ExternalImage::from_pixels(std::sync::Arc::new(content));
        app.set_viewport_external(vid, std::sync::Arc::new(image));
        let after = app.render_once();
        assert_eq!(after.pixel(20, 20), Some([0, 200, 100, 255]));
        assert_eq!(after.pixel(49, 39), Some([0, 200, 100, 255]));
        assert_ne!(after.pixel(2, 2), Some([0, 200, 100, 255]));
    }

    #[test]
    fn viewport_content_is_composited_over_the_placeholder() {
        use crate::core::ViewportId;
        use crate::geometry::PhysicalSize;
        use crate::render::Color;
        use crate::widgets::viewport;

        let vid = ViewportId(1);
        // A 100×60 window holding a 40×30 viewport inset at (10,10) by a 10px pad.
        let mut app = App::new((), move |_s: &(), cx: &mut Cx<()>| {
            column(vec![viewport(cx, vid, 40.0, 30.0)])
                .padding(crate::geometry::Insets::uniform(10.0))
        })
        .no_font()
        .logical_size(Size::new(100.0, 60.0));

        // No content yet: the viewport shows the dark-slate placeholder.
        let before = app.render_once();
        assert_eq!(before.pixel(20, 20), Some([0x20, 0x24, 0x2c, 0xff]));

        // Register solid-magenta content sized to the viewport's physical extent.
        let mut content = Pixmap::new(PhysicalSize::new(40, 30));
        for px in content.as_bytes_mut().as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[255, 0, 255, 255]);
        }
        app.set_viewport_content(vid, content);

        // Now the viewport interior is the content color, and pixels outside the
        // viewport (e.g. the padding at (2,2)) are untouched.
        let after = app.render_once();
        assert_eq!(
            after.pixel(20, 20),
            Some([255, 0, 255, 255]),
            "content blitted"
        );
        assert_eq!(
            after.pixel(30, 25),
            Some([255, 0, 255, 255]),
            "interior filled"
        );
        assert_ne!(
            after.pixel(2, 2),
            Some([255, 0, 255, 255]),
            "padding outside the viewport is not painted with content"
        );
        let _ = Color::WHITE;
    }

    /// Two stacked 200×40 boxes; tapping the top one flips a flag that only
    /// recolors the *bottom* box. The layout never moves, so a state change
    /// should damage just the bottom box — not the whole window.
    fn damage_app() -> App<bool> {
        use crate::core::BoxStyle;
        use crate::render::Color;
        App::new(false, |flipped: &bool, cx: &mut Cx<bool>| {
            let bottom = if *flipped {
                Color::rgb(200, 0, 0)
            } else {
                Color::rgb(0, 0, 200)
            };
            column(vec![
                Element::boxed(BoxStyle {
                    fill: Some(Color::rgb(20, 20, 20)),
                    radius: 0.0,
                    border: None,
                })
                .width(200.0)
                .height(40.0)
                .on_tap(cx, |f| *f = !*f),
                Element::boxed(BoxStyle {
                    fill: Some(bottom),
                    radius: 0.0,
                    border: None,
                })
                .width(200.0)
                .height(40.0),
            ])
        })
        .no_font()
        .logical_size(Size::new(200.0, 80.0))
    }

    #[test]
    fn a_spinner_animates_and_a_static_view_idles() {
        let mut busy =
            App::new((), |_: &(), cx: &mut Cx<()>| crate::widgets::spinner(cx)).no_font();
        let _ = busy.render_frame();
        assert!(busy.animating(), "a spinner keeps asking for frames");

        let mut still = damage_app();
        let _ = still.render_frame();
        assert!(!still.animating(), "nothing moves, so no frames");
        // A hover starts a fade, which animates until it settles.
        assert!(still.hover_at(Point::new(100.0, 20.0)));
        let _ = still.render_frame();
        assert!(still.animating(), "the hover highlight fades in");
    }

    /// A tap area that toggles dark mode, through `App::theme_with`.
    fn theme_toggle_app() -> App<bool> {
        App::new(false, |_: &bool, cx: &mut Cx<bool>| {
            Element::boxed(crate::core::BoxStyle {
                fill: None,
                radius: 0.0,
                border: None,
            })
            .width(200.0)
            .height(40.0)
            .on_tap(cx, |dark| *dark = !*dark)
        })
        .no_font()
        .theme_with(|dark: &bool, base: &Theme| if *dark { Theme::dark() } else { *base })
        .logical_size(Size::new(200.0, 80.0))
    }

    #[test]
    fn a_theme_change_cross_fades_from_the_old_frame() {
        let mut app = theme_toggle_app();
        let light = Theme::light().palette.background;
        let dark = Theme::dark().palette.background;
        let (before, _) = app.render_frame();
        assert_eq!(
            before.pixel(150, 70),
            Some([light.r, light.g, light.b, 255])
        );
        assert!(app.click_at(Point::new(100.0, 20.0)));
        let (mid, damage) = app.render_frame();
        assert_eq!(damage, Damage::Full, "a fade repaints everything");
        assert!(app.animating(), "the fade asks for frames");
        let px = mid.pixel(150, 70).unwrap();
        for (c, (from, to)) in [(light.r, dark.r), (light.g, dark.g), (light.b, dark.b)]
            .into_iter()
            .enumerate()
        {
            assert!(px[c] < from && px[c] > to, "between the themes: {px:?}");
        }
        // Once the fade is through, the new theme shows and frames stop.
        crate::platform::time::test_clock::advance(
            crate::core::THEME_FADE + std::time::Duration::from_millis(20),
        );
        let (after, _) = app.render_frame();
        assert_eq!(after.pixel(150, 70), Some([dark.r, dark.g, dark.b, 255]));
        let _ = app.render_frame();
        assert!(!app.animating());
    }

    #[test]
    fn under_reduced_motion_a_theme_change_snaps() {
        crate::anim::set_reduced_motion(Some(true));
        let mut app = theme_toggle_app();
        let dark = Theme::dark().palette.background;
        let _ = app.render_frame();
        assert!(app.click_at(Point::new(100.0, 20.0)));
        let (frame, _) = app.render_frame();
        assert_eq!(frame.pixel(150, 70), Some([dark.r, dark.g, dark.b, 255]));
        assert!(!app.animating(), "no fade, no frames");
        crate::anim::set_reduced_motion(None);
    }

    #[test]
    fn first_frame_is_full_then_unchanged_is_none() {
        let mut app = damage_app();
        let (_p, d0) = app.render_frame();
        assert_eq!(d0, Damage::Full, "first frame must repaint everything");
        // No state change between frames → nothing to repaint.
        let (_p, d1) = app.render_frame();
        assert_eq!(d1, Damage::None);
        assert!(d1.is_empty());
    }

    #[test]
    fn state_change_damages_only_the_changed_box() {
        let mut app = damage_app();
        let _ = app.render_frame(); // prime the baseline (Full)

        // Tap the top box; only the bottom box's color changes.
        assert!(app.click_at(Point::new(100.0, 20.0)));
        let (_p, d) = app.render_frame();

        let bound = match d {
            Damage::Regions(_) => d.bounding().expect("some region"),
            other => panic!("expected localized regions, got {other:?}"),
        };
        // Damage is confined to the bottom box (y in 40..80), not the full 80px.
        assert!(bound.min_y() >= 40.0, "damage strayed above the bottom box");
        assert!(bound.height() <= 40.0, "damage taller than the bottom box");
        assert!(bound.width() <= 200.0);
    }

    #[test]
    fn hover_change_damages_only_the_hovered_box() {
        let mut app = damage_app();
        let _ = app.render_frame(); // prime the baseline (Full)

        // Hover the top (tappable) box: the highlight appears on it alone. The
        // tree is unchanged, so the damage comes purely from hover localization.
        assert!(app.hover_at(Point::new(100.0, 20.0)));
        let (_p, d) = app.render_frame();
        let bound = match &d {
            Damage::Regions(_) => d.bounding().expect("some region"),
            other => panic!("expected localized regions, got {other:?}"),
        };
        // Confined to the top box (y in 0..40), not the full 80px window.
        assert!(
            bound.max_y() <= 40.0,
            "hover damage strayed into the bottom box"
        );
        assert!(bound.height() <= 40.0, "hover damage taller than the box");

        // Let the fade-in settle first: mid-fade, the first fade-out frame can
        // land on the very alpha just painted, so nothing would change.
        crate::platform::time::test_clock::advance(crate::core::highlight::HOVER_FADE * 2);
        let _ = app.render_frame();

        // Moving the hover off any tappable clears the highlight, damaging the
        // box it just left — again localized, not full.
        assert!(app.hover_at(Point::new(100.0, 60.0)));
        let (_p, d) = app.render_frame();
        let bound = match &d {
            Damage::Regions(_) => d.bounding().expect("some region"),
            other => panic!("expected localized regions on unhover, got {other:?}"),
        };
        assert!(
            bound.max_y() <= 40.0,
            "unhover damage strayed past the old box"
        );
    }

    /// An overlay that stays up (a toast) doesn't make every frame whole:
    /// the diff covers its layer like the rest. Its coming and going does.
    #[test]
    fn an_overlay_on_screen_keeps_damage_local() {
        use crate::core::{BoxStyle, OverlaySpec};
        use crate::render::Color;
        let mut app = App::new(false, |gone: &bool, cx: &mut Cx<bool>| {
            if !*gone {
                let toast = Element::boxed(BoxStyle {
                    fill: Some(Color::rgb(90, 90, 90)),
                    radius: 0.0,
                    border: None,
                })
                .width(60.0)
                .height(20.0);
                cx.overlay(OverlaySpec::new(toast, Anchor::At(Point::new(130.0, 50.0))));
            }
            column(vec![
                Element::boxed(BoxStyle {
                    fill: Some(Color::rgb(20, 20, 20)),
                    radius: 0.0,
                    border: None,
                })
                .width(100.0)
                .height(40.0)
                .on_tap(cx, |gone| *gone = true),
            ])
        })
        .no_font()
        .logical_size(Size::new(200.0, 80.0));
        let _ = app.render_frame();
        assert!(app.hover_at(Point::new(50.0, 20.0)));
        let (_p, d) = app.render_frame();
        let bound = match &d {
            Damage::Regions(_) => d.bounding().expect("some region"),
            other => panic!("expected localized regions under an overlay, got {other:?}"),
        };
        assert!(bound.max_x() <= 100.0 && bound.max_y() <= 40.0, "{bound:?}");
        // The toast going repaints where it was (the layers' root changed).
        assert!(app.click_at(Point::new(50.0, 20.0)));
        let (_p, d) = app.render_frame();
        let bound = d
            .bounding()
            .unwrap_or(Rect::from_xywh(0.0, 0.0, 200.0, 80.0));
        assert!(bound.contains(Point::new(150.0, 60.0)), "{d:?}");
    }

    #[derive(Default)]
    struct Form {
        name: crate::widgets::TextInput,
    }

    /// A form with a single text field filling the window.
    fn form_app() -> App<Form> {
        App::new(Form::default(), |state: &Form, cx: &mut Cx<Form>| {
            crate::widgets::text_field(cx, &state.name, |s| &mut s.name)
                .width(300.0)
                .height(100.0)
        })
        .no_font()
        .logical_size(Size::new(300.0, 100.0))
    }

    #[test]
    fn focus_and_type_edits_state() {
        let mut app = form_app();
        // Typing with nothing focused is a no-op.
        assert!(!app.type_text("x"));
        assert_eq!(app.state().name.text(), "");

        // Focus the field by clicking it, then type.
        app.click_at(Point::new(150.0, 50.0));
        assert!(app.focused().is_some());
        assert!(app.type_text("Ada"));
        assert_eq!(app.state().name.text(), "Ada");

        // Backspace removes the last character.
        assert!(app.press_key(KeyInput::Backspace));
        assert_eq!(app.state().name.text(), "Ad");
    }

    #[test]
    fn a_press_and_release_on_a_plain_field_focuses_it() {
        use crate::platform::{Touch, TouchPhase};
        // A plain `text_field` has no tap handler or text position: the
        // release itself has to move focus (it used to take Tab).
        let mut app = form_app();
        app.render_once();
        let at = Point::new(150.0, 50.0);
        for phase in [TouchPhase::Started, TouchPhase::Ended] {
            app.touch(Touch {
                id: 1,
                phase,
                position: at,
            });
        }
        assert!(app.focused().is_some(), "the press focused the field");
        assert!(app.type_text("Hi"));
        assert_eq!(app.state().name.text(), "Hi");
    }

    #[derive(Default)]
    struct Toggles {
        on: bool,
    }

    #[test]
    fn a_labeled_toggle_is_named_by_and_tapped_through_its_label() {
        #[derive(Default)]
        struct Form {
            milk: bool,
            dark: bool,
            size: u8,
        }
        let mut app = App::new(Form::default(), |s: &Form, cx: &mut Cx<Form>| {
            crate::widgets::column(vec![
                crate::widgets::checkbox(cx, "Buy milk", s.milk, |s| s.milk = !s.milk),
                crate::widgets::switch(cx, "Dark", s.dark, |s| s.dark = !s.dark),
                crate::widgets::radio(cx, "Large", s.size == 1, |s| s.size = 1),
                crate::widgets::Toggle::checkbox("Unseen", false)
                    .label_visible(false)
                    .view(cx),
            ])
            .align(crate::core::Align::Start, crate::core::Align::Start)
        })
        .logical_size(Size::new(300.0, 200.0));
        let Some(font) = crate::render::Font::system_default() else {
            return; // the labels' extent needs text metrics
        };
        app = app.font(font);
        use crate::core::Role;
        for (role, name) in [
            (Role::CheckBox, "Buy milk"),
            (Role::Switch, "Dark"),
            (Role::RadioButton, "Large"),
        ] {
            let node = app.find(role, name).unwrap();
            assert_eq!(node.checked, Some(false), "{name}");
            assert!(node.children.is_empty(), "{name}: the label is part of it");
            assert!(node.bounds.width() > 60.0, "{name}: {:?}", node.bounds);
            // A click near the far end lands on the label (the switch's
            // label is before it: its near end).
            let b = node.bounds;
            let x = if role == Role::Switch {
                b.min_x() + 4.0
            } else {
                b.max_x() - 4.0
            };
            assert!(app.click_at(Point::new(x, b.center().y)), "{name}");
            assert_eq!(app.find(role, name).unwrap().checked, Some(true), "{name}");
        }
        let s = app.state();
        assert!(s.milk && s.dark && s.size == 1);
        // Unseen, the label still names it, and the box is all there is.
        let unseen = app.find(Role::CheckBox, "Unseen").unwrap();
        assert_eq!(unseen.bounds.width(), 22.0);
        assert!(app.find_text("Unseen").is_some());
        assert!(!app.click(Role::CheckBox, "Missing"));
    }

    #[test]
    fn hovering_a_labeled_checkbox_lights_its_box_not_its_label() {
        let mut app = App::new(false, |on: &bool, cx: &mut Cx<bool>| {
            let check = crate::widgets::checkbox(cx, "Label", *on, |on| *on = !*on);
            crate::widgets::column(vec![check])
                .align(crate::core::Align::Start, crate::core::Align::Start)
        })
        .theme(Theme::light())
        .logical_size(Size::new(200.0, 60.0));
        let rest = app.render_once();
        let b = app
            .find(crate::core::Role::CheckBox, "Label")
            .unwrap()
            .bounds;
        // In the gap between the 22-pixel box and the label.
        let gap = Point::new(b.min_x() + 25.0, b.center().y);
        let in_box = Point::new(b.min_x() + 11.0, b.center().y);
        app.hover_at(gap);
        let mut lit = app.render_once();
        for _ in 0..20 {
            if !app.animating() {
                break;
            }
            crate::platform::time::test_clock::advance(std::time::Duration::from_millis(20));
            lit = app.render_once();
        }
        let px = |pm: &crate::render::Pixmap, p: Point| pm.pixel(p.x as u32, p.y as u32);
        assert_ne!(px(&rest, in_box), px(&lit, in_box), "the box lights up");
        assert_eq!(px(&rest, gap), px(&lit, gap), "the rest doesn't");
    }

    #[test]
    fn find_and_click_bring_the_layout_up_to_date() {
        let mut app = App::new(0u32, |n: &u32, cx: &mut Cx<u32>| {
            let mut items = vec![crate::widgets::button(cx, "Add").on_tap(cx, |n| *n += 1)];
            for i in 0..*n {
                items.push(crate::widgets::button(cx, "Delete").on_tap(cx, move |n| *n = i));
            }
            items.push(crate::widgets::label(cx, format!("{n} rows")));
            crate::widgets::column(items)
        })
        .logical_size(Size::new(200.0, 300.0));
        use crate::core::Role;
        // No frame drawn yet: find lays the window out.
        assert!(app.find_text("0 rows").is_some());
        assert!(app.click(Role::Button, "Add"));
        assert!(app.click(Role::Button, "Add"));
        assert!(app.click(Role::Button, "Add"));
        assert!(app.find_text("3 rows").is_some());
        assert_eq!(app.find_all(Role::Button, "Delete").len(), 3);
        let second = app.find_all(Role::Button, "Delete")[1].bounds.center();
        assert!(app.click_at(second));
        assert_eq!(*app.state(), 1);
        assert_eq!(app.find_all(Role::Button, "Delete").len(), 1);
    }

    #[test]
    fn checkbox_toggles_on_click() {
        let mut app = App::new(Toggles::default(), |s: &Toggles, cx: &mut Cx<Toggles>| {
            // A checkbox filling the window for a predictable hit point.
            crate::widgets::checkbox(cx, "On", s.on, |t| t.on = !t.on)
                .width(100.0)
                .height(100.0)
        })
        .no_font()
        .logical_size(Size::new(100.0, 100.0));

        assert!(!app.state().on);
        app.click_at(Point::new(50.0, 50.0));
        assert!(app.state().on);
        app.click_at(Point::new(50.0, 50.0));
        assert!(!app.state().on);
    }

    #[derive(Default)]
    struct Volume {
        level: f64,
    }

    #[test]
    fn slider_drag_sets_value_from_position() {
        let mut app = App::new(Volume::default(), |s: &Volume, cx: &mut Cx<Volume>| {
            crate::widgets::slider(cx, s.level, |v, f| v.level = f).width(200.0)
        })
        .no_font()
        .logical_size(Size::new(200.0, 40.0));

        // Press at x=150 of a 200-wide slider -> fraction 0.75.
        app.drag_at_point(Point::new(150.0, 20.0));
        assert!(
            (app.state().level - 0.75).abs() < 1e-9,
            "got {}",
            app.state().level
        );
        // Drag to x=50 -> 0.25.
        app.drag_at_point(Point::new(50.0, 20.0));
        assert!((app.state().level - 0.25).abs() < 1e-9);
        app.end_drag();
    }

    #[test]
    fn a_mirrored_slider_fills_and_drags_from_the_right() {
        use crate::layout::LayoutDirection;
        let mut app = App::new(Volume { level: 0.25 }, |s: &Volume, cx: &mut Cx<Volume>| {
            crate::widgets::slider(cx, s.level, |v, f| v.level = f).width(200.0)
        })
        .no_font()
        .theme(Theme::light().layout_direction(LayoutDirection::Rtl))
        .logical_size(Size::new(200.0, 40.0));
        app.render_once();
        // The knob (the slider's 16-wide child) sits a quarter of the way in
        // from the right: 3px padding, then 0.25 of the 178px of travel.
        let tree = app.panes[0].tree.clone().unwrap();
        let slider = &tree;
        assert!(slider.rtl);
        let knob = slider
            .children
            .iter()
            .find(|c| c.bounds.width() == 16.0)
            .unwrap()
            .bounds;
        assert!(
            (knob.max_x() - (200.0 - 3.0 - 0.25 * 178.0)).abs() < 1e-9,
            "{knob:?}"
        );
        // A press near the right end is near 0; near the left end, near 1.
        app.drag_at_point(Point::new(150.0, 20.0));
        assert!((app.state().level - 0.25).abs() < 1e-9);
        app.drag_at_point(Point::new(20.0, 20.0));
        assert!((app.state().level - 0.9).abs() < 1e-9);
        app.end_drag();
    }

    #[test]
    fn tab_focuses_first_field() {
        let mut app = form_app();
        assert!(app.focused().is_none());
        assert!(app.focus_next());
        assert!(app.focused().is_some());
        assert!(app.type_text("hi"));
        assert_eq!(app.state().name.text(), "hi");
    }

    #[test]
    fn accessibility_tree_reflects_focus() {
        use crate::core::Role;
        // A container root holding a field — the realistic shape (the root is
        // the Window, the field a nested TextField).
        let mut app = App::new(Form::default(), |state: &Form, cx: &mut Cx<Form>| {
            let field = crate::widgets::text_field(cx, &state.name, |s| &mut s.name);
            column(vec![field])
        })
        .no_font()
        .logical_size(Size::new(300.0, 100.0));
        app.focus_next(); // focus the field
        let tree = app.accessibility_tree().expect("a frame was built");
        assert_eq!(tree.role, Role::Window);
        // Exactly one node is focused, and it's a text field.
        let focused: Vec<_> = tree
            .descendants()
            .into_iter()
            .filter(|n| n.focused)
            .collect();
        assert_eq!(focused.len(), 1);
        assert_eq!(focused[0].role, Role::TextField);
    }

    fn mods(shift: bool, ctrl: bool, alt: bool, meta: bool) -> Modifiers {
        Modifiers {
            shift,
            ctrl,
            alt,
            meta,
        }
    }

    #[test]
    fn undo_redo_shortcuts_map() {
        let none = Modifiers::default();
        let ctrl = mods(false, true, false, false);
        let ctrl_shift = mods(true, true, false, false);
        let cmd = mods(false, false, false, true);
        let cmd_shift = mods(true, false, false, true);
        for mac in [false, true] {
            let m = |c, md| map_key_for(KeyCode::Char(c), md, mac);
            assert_eq!(m('z', ctrl), Some(KeyInput::Undo));
            assert_eq!(m('z', cmd), Some(KeyInput::Undo));
            assert_eq!(m('z', ctrl_shift), Some(KeyInput::Redo));
            assert_eq!(m('Z', ctrl_shift), Some(KeyInput::Redo));
            assert_eq!(m('Z', cmd_shift), Some(KeyInput::Redo));
            assert_eq!(m('z', none), None);
        }
        assert_eq!(
            map_key_for(KeyCode::Char('y'), ctrl, false),
            Some(KeyInput::Redo)
        );
        // Ctrl+Y isn't redo on macOS.
        assert_eq!(map_key_for(KeyCode::Char('y'), ctrl, true), None);
    }

    #[test]
    fn word_shortcuts_use_ctrl_or_mac_alt() {
        let ctrl = mods(false, true, false, false);
        let ctrl_shift = mods(true, true, false, false);
        let alt = mods(false, false, true, false);
        let alt_shift = mods(true, false, true, false);
        let cases = [
            (
                KeyCode::ArrowLeft,
                KeyInput::WordLeft,
                KeyInput::SelectWordLeft,
            ),
            (
                KeyCode::ArrowRight,
                KeyInput::WordRight,
                KeyInput::SelectWordRight,
            ),
        ];
        for (code, plain, shifted) in cases {
            assert_eq!(map_key_for(code, ctrl, false), Some(plain.clone()));
            assert_eq!(map_key_for(code, ctrl_shift, false), Some(shifted.clone()));
            assert_eq!(map_key_for(code, alt, true), Some(plain));
            assert_eq!(map_key_for(code, alt_shift, true), Some(shifted));
        }
        assert_eq!(
            map_key_for(KeyCode::Backspace, ctrl, false),
            Some(KeyInput::DeleteWordBackward)
        );
        assert_eq!(
            map_key_for(KeyCode::Delete, ctrl, false),
            Some(KeyInput::DeleteWordForward)
        );
        assert_eq!(
            map_key_for(KeyCode::Backspace, alt, true),
            Some(KeyInput::DeleteWordBackward)
        );
        assert_eq!(
            map_key_for(KeyCode::Delete, alt, true),
            Some(KeyInput::DeleteWordForward)
        );
        // The other platform's word modifier is a plain motion.
        assert_eq!(
            map_key_for(KeyCode::ArrowLeft, alt, false),
            Some(KeyInput::Left)
        );
        assert_eq!(
            map_key_for(KeyCode::Backspace, ctrl, true),
            Some(KeyInput::Backspace)
        );
    }

    #[test]
    fn editing_keys_follow_the_host() {
        use crate::platform::with_apple_keys;
        let ctrl = mods(false, true, false, false);
        let alt = mods(false, false, true, false);
        // macOS, iOS, or a browser on a Mac or an iPad: Option moves by
        // word (Ctrl+Left goes to the line's start, as Cocoa's
        // moveToLeftEndOfLine:), Cmd+Shift+Z redoes and Ctrl+Y isn't redo.
        with_apple_keys(true, || {
            assert_eq!(map_key(KeyCode::ArrowLeft, alt), Some(KeyInput::WordLeft));
            assert_eq!(map_key(KeyCode::ArrowLeft, ctrl), Some(KeyInput::Home));
            assert_eq!(map_key(KeyCode::ArrowRight, ctrl), Some(KeyInput::End));
            assert_eq!(
                map_key(KeyCode::Backspace, alt),
                Some(KeyInput::DeleteWordBackward)
            );
            assert_eq!(map_key(KeyCode::Char('y'), ctrl), None);
            let cmd_shift = Modifiers::command() | Modifiers::SHIFT;
            assert_eq!(map_key(KeyCode::Char('z'), cmd_shift), Some(KeyInput::Redo));
            for (c, input) in [
                ('a', KeyInput::SelectAll),
                ('c', KeyInput::Copy),
                ('x', KeyInput::Cut),
                ('v', KeyInput::Paste),
                ('z', KeyInput::Undo),
            ] {
                assert_eq!(map_key(KeyCode::Char(c), Modifiers::META), Some(input));
            }
        });
        // Cmd+Left/Right go to the line's ends there, as Home and End do.
        with_apple_keys(true, || {
            let cmd = Modifiers::META;
            assert_eq!(map_key(KeyCode::ArrowLeft, cmd), Some(KeyInput::Home));
            assert_eq!(map_key(KeyCode::ArrowRight, cmd), Some(KeyInput::End));
            let cmd_shift = cmd | Modifiers::SHIFT;
            assert_eq!(
                map_key(KeyCode::ArrowLeft, cmd_shift),
                Some(KeyInput::SelectHome)
            );
            assert_eq!(
                map_key(KeyCode::ArrowRight, cmd_shift),
                Some(KeyInput::SelectEnd)
            );
        });
        // Elsewhere: Ctrl moves by word and Ctrl+Y redoes, and the logo key
        // and an arrow is a plain motion.
        with_apple_keys(false, || {
            assert_eq!(
                map_key(KeyCode::ArrowLeft, Modifiers::META),
                Some(KeyInput::Left)
            );
            assert_eq!(map_key(KeyCode::ArrowLeft, ctrl), Some(KeyInput::WordLeft));
            assert_eq!(map_key(KeyCode::ArrowLeft, alt), Some(KeyInput::Left));
            assert_eq!(map_key(KeyCode::Char('y'), ctrl), Some(KeyInput::Redo));
            let cmd_shift = Modifiers::command() | Modifiers::SHIFT;
            assert_eq!(map_key(KeyCode::Char('z'), cmd_shift), Some(KeyInput::Redo));
        });
    }

    /// On an Apple host Control and a letter is Cocoa's text binding for it
    /// (AppKit's StandardKeyBinding.dict), and Cmd+A selects all; elsewhere
    /// Ctrl+A selects all and the other letters edit nothing (Ctrl+F is a
    /// find, Ctrl+N a new document).
    #[test]
    fn control_letters_follow_cocoa_on_apple_hosts_only() {
        let ctrl = mods(false, true, false, false);
        let ctrl_shift = mods(true, true, false, false);
        let key = |c, m, mac| map_key_for(KeyCode::Char(c), m, mac);
        for (c, plain, shifted) in [
            ('a', KeyInput::Home, Some(KeyInput::SelectHome)),
            ('e', KeyInput::End, Some(KeyInput::SelectEnd)),
            ('f', KeyInput::Right, Some(KeyInput::SelectRight)),
            ('b', KeyInput::Left, Some(KeyInput::SelectLeft)),
            ('n', KeyInput::Down, Some(KeyInput::SelectDown)),
            ('p', KeyInput::Up, Some(KeyInput::SelectUp)),
            ('d', KeyInput::Delete, None),
            ('h', KeyInput::Backspace, None),
            ('k', KeyInput::DeleteToLineEnd, None),
        ] {
            assert_eq!(key(c, ctrl, true), Some(plain), "Ctrl+{c} on a Mac");
            if let Some(shifted) = shifted {
                let upper = c.to_ascii_uppercase();
                assert_eq!(key(upper, ctrl_shift, true), Some(shifted.clone()));
                assert_eq!(key(c, ctrl_shift, true), Some(shifted));
            }
            if c != 'a' {
                assert_eq!(key(c, ctrl, false), None, "Ctrl+{c} elsewhere");
            }
        }
        // Select all: Cmd+A there, Ctrl+A (or the logo key and A) elsewhere.
        let cmd = Modifiers::META;
        assert_eq!(key('a', cmd, true), Some(KeyInput::SelectAll));
        assert_eq!(key('a', ctrl, false), Some(KeyInput::SelectAll));
        assert_eq!(key('a', ctrl_shift, false), Some(KeyInput::SelectAll));
        assert_eq!(key('a', cmd, false), Some(KeyInput::SelectAll));
        // Cmd and those letters are the app's menus' on a Mac (Cmd+F finds,
        // Cmd+B is bold in the rich editor), not editing keys.
        for c in ['e', 'f', 'b', 'n', 'p', 'd', 'h', 'k'] {
            assert_eq!(key(c, cmd, true), None, "Cmd+{c}");
        }
        // Copying and undoing stay on Control as well as Command.
        assert_eq!(key('c', ctrl, true), Some(KeyInput::Copy));
        assert_eq!(key('z', ctrl, true), Some(KeyInput::Undo));
        // Ctrl+V pages down on a Mac (Cocoa's pageDown:; with Shift,
        // selecting), where Cmd+V pastes; elsewhere it pastes, with Shift
        // too.
        assert_eq!(key('v', ctrl, true), Some(KeyInput::PageDown));
        assert_eq!(key('V', ctrl_shift, true), Some(KeyInput::SelectPageDown));
        assert_eq!(key('v', ctrl_shift, true), Some(KeyInput::SelectPageDown));
        assert_eq!(key('v', cmd, true), Some(KeyInput::Paste));
        assert_eq!(key('v', ctrl, false), Some(KeyInput::Paste));
        assert_eq!(key('V', ctrl_shift, false), Some(KeyInput::Paste));
        // Control and Option with a letter is no binding of Cocoa's.
        assert_eq!(key('e', mods(false, true, true, false), true), None);
        // Through the host's answer, as the App asks.
        use crate::platform::with_apple_keys;
        with_apple_keys(true, || {
            assert_eq!(map_key(KeyCode::Char('a'), ctrl), Some(KeyInput::Home));
            assert_eq!(map_key(KeyCode::Char('a'), cmd), Some(KeyInput::SelectAll));
        });
        with_apple_keys(false, || {
            assert_eq!(map_key(KeyCode::Char('a'), ctrl), Some(KeyInput::SelectAll));
            assert_eq!(map_key(KeyCode::Char('e'), ctrl), None);
        });
    }

    /// The text's ends: Ctrl+Home and Ctrl+End everywhere, Cmd+Up and
    /// Cmd+Down on an Apple host; Shift selects. Cmd+Backspace deletes to
    /// the line's start there.
    #[test]
    fn the_texts_ends_and_the_lines_start() {
        let ctrl = mods(false, true, false, false);
        let ctrl_shift = mods(true, true, false, false);
        let cmd = Modifiers::META;
        let cmd_shift = mods(true, false, false, true);
        for mac in [false, true] {
            let m = |code, md| map_key_for(code, md, mac);
            assert_eq!(m(KeyCode::Home, ctrl), Some(KeyInput::DocumentStart));
            assert_eq!(m(KeyCode::End, ctrl), Some(KeyInput::DocumentEnd));
            assert_eq!(
                m(KeyCode::Home, ctrl_shift),
                Some(KeyInput::SelectDocumentStart)
            );
            assert_eq!(
                m(KeyCode::End, ctrl_shift),
                Some(KeyInput::SelectDocumentEnd)
            );
            // Plain Home and End: the line's ends off an Apple host; on one
            // they scroll to the text's, Shift selecting to there.
            let (home, select_end) = if mac {
                (KeyInput::ScrollToStart, KeyInput::SelectDocumentEnd)
            } else {
                (KeyInput::Home, KeyInput::SelectEnd)
            };
            assert_eq!(m(KeyCode::Home, Modifiers::NONE), Some(home));
            assert_eq!(m(KeyCode::End, Modifiers::SHIFT), Some(select_end));
        }
        let mac = |code, md| map_key_for(code, md, true);
        let pc = |code, md| map_key_for(code, md, false);
        assert_eq!(mac(KeyCode::ArrowUp, cmd), Some(KeyInput::DocumentStart));
        assert_eq!(mac(KeyCode::ArrowDown, cmd), Some(KeyInput::DocumentEnd));
        assert_eq!(
            mac(KeyCode::ArrowUp, cmd_shift),
            Some(KeyInput::SelectDocumentStart)
        );
        assert_eq!(
            mac(KeyCode::ArrowDown, cmd_shift),
            Some(KeyInput::SelectDocumentEnd)
        );
        assert_eq!(
            mac(KeyCode::Backspace, cmd),
            Some(KeyInput::DeleteToLineStart)
        );
        // Elsewhere the logo key and an arrow is a plain motion, and with
        // Backspace a Backspace.
        assert_eq!(pc(KeyCode::ArrowUp, cmd), Some(KeyInput::Up));
        assert_eq!(
            pc(KeyCode::ArrowDown, cmd_shift),
            Some(KeyInput::SelectDown)
        );
        assert_eq!(pc(KeyCode::Backspace, cmd), Some(KeyInput::Backspace));
        // Ctrl+Up isn't the text's start on a Mac (Cocoa scrolls a page).
        assert_eq!(mac(KeyCode::ArrowUp, ctrl), Some(KeyInput::Up));
    }

    /// Option+Up and Option+Down move by paragraph on an Apple host
    /// (Cocoa's moveBackward: then moveToBeginningOfParagraph:, and
    /// moveForward: then moveToEndOfParagraph:), with Shift selecting;
    /// elsewhere Alt+Up and Alt+Down are Up and Down, as they were. With
    /// Command as well, Cmd's ends of the text win; with Control, no
    /// paragraph.
    #[test]
    fn option_arrows_move_by_paragraph_on_apple_hosts_only() {
        let alt = mods(false, false, true, false);
        let alt_shift = mods(true, false, true, false);
        let mac = |code, md| map_key_for(code, md, true);
        let pc = |code, md| map_key_for(code, md, false);
        assert_eq!(mac(KeyCode::ArrowUp, alt), Some(KeyInput::ParagraphStart));
        assert_eq!(mac(KeyCode::ArrowDown, alt), Some(KeyInput::ParagraphEnd));
        assert_eq!(
            mac(KeyCode::ArrowUp, alt_shift),
            Some(KeyInput::SelectParagraphStart)
        );
        assert_eq!(
            mac(KeyCode::ArrowDown, alt_shift),
            Some(KeyInput::SelectParagraphEnd)
        );
        assert_eq!(pc(KeyCode::ArrowUp, alt), Some(KeyInput::Up));
        assert_eq!(pc(KeyCode::ArrowDown, alt), Some(KeyInput::Down));
        assert_eq!(pc(KeyCode::ArrowUp, alt_shift), Some(KeyInput::SelectUp));
        assert_eq!(
            pc(KeyCode::ArrowDown, alt_shift),
            Some(KeyInput::SelectDown)
        );
        // Cmd+Option+Up is Cmd+Up's; Ctrl+Option+Up a plain Up.
        assert_eq!(
            mac(KeyCode::ArrowUp, mods(false, false, true, true)),
            Some(KeyInput::DocumentStart)
        );
        assert_eq!(
            mac(KeyCode::ArrowUp, mods(false, true, true, false)),
            Some(KeyInput::Up)
        );
        // Option+Left stays a word.
        assert_eq!(mac(KeyCode::ArrowLeft, alt), Some(KeyInput::WordLeft));
        // Through the host's answer, as the App asks.
        use crate::platform::with_apple_keys;
        with_apple_keys(true, || {
            assert_eq!(
                map_key(KeyCode::ArrowDown, alt),
                Some(KeyInput::ParagraphEnd)
            );
            let ctrl = mods(false, true, false, false);
            assert_eq!(map_key(KeyCode::Char('v'), ctrl), Some(KeyInput::PageDown));
        });
        with_apple_keys(false, || {
            assert_eq!(map_key(KeyCode::ArrowDown, alt), Some(KeyInput::Down));
            let ctrl = mods(false, true, false, false);
            assert_eq!(map_key(KeyCode::Char('v'), ctrl), Some(KeyInput::Paste));
        });
    }

    /// What an element that edits no text gets for the paragraph keys: Up
    /// and Down (with Shift, their selecting kin), as Option+Up and Down
    /// were before they moved by paragraph; a page down stays one, and an
    /// Apple host's scroll-only page keys are page keys (with no caret,
    /// paging is scrolling).
    #[test]
    fn paragraph_keys_are_up_and_down_off_text() {
        for (input, off) in [
            (KeyInput::ParagraphStart, KeyInput::Up),
            (KeyInput::ParagraphEnd, KeyInput::Down),
            (KeyInput::SelectParagraphStart, KeyInput::SelectUp),
            (KeyInput::SelectParagraphEnd, KeyInput::SelectDown),
            (KeyInput::PageDown, KeyInput::PageDown),
            (KeyInput::PageUp, KeyInput::PageUp),
            (KeyInput::ScrollPageDown, KeyInput::PageDown),
            (KeyInput::ScrollPageUp, KeyInput::PageUp),
            (KeyInput::SelectPageUp, KeyInput::SelectPageUp),
            (KeyInput::DocumentStart, KeyInput::Home),
        ] {
            assert_eq!(document_as_line(input.clone()), off, "{input:?}");
        }
    }

    /// Home and End: off an Apple host the line's start and end, Shift
    /// selecting, Ctrl the text's; on one, as AppKit's text views take
    /// them, alone (or with Option or Cmd) they scroll to the text's start
    /// and end and leave the caret (Cocoa's scrollToBeginningOfDocument:
    /// and scrollToEndOfDocument:), Shift selects to there
    /// (moveToBeginningOfDocumentAndModifySelection:), and Ctrl moves the
    /// caret there. An element that edits no text takes the scrolling ones
    /// as Home and End.
    #[test]
    fn home_and_end_follow_the_host() {
        let none = Modifiers::NONE;
        let shift = mods(true, false, false, false);
        let alt = mods(false, false, true, false);
        let ctrl = mods(false, true, false, false);
        let cmd = mods(false, false, false, true);
        let (home, end) = (KeyCode::Home, KeyCode::End);
        let mac = |code, md| map_key_for(code, md, true);
        let pc = |code, md| map_key_for(code, md, false);
        assert_eq!(pc(home, none), Some(KeyInput::Home));
        assert_eq!(pc(end, none), Some(KeyInput::End));
        assert_eq!(pc(home, shift), Some(KeyInput::SelectHome));
        assert_eq!(pc(end, shift), Some(KeyInput::SelectEnd));
        assert_eq!(pc(home, alt), Some(KeyInput::Home));
        assert_eq!(pc(end, ctrl), Some(KeyInput::DocumentEnd));
        for md in [none, alt, cmd] {
            assert_eq!(mac(home, md), Some(KeyInput::ScrollToStart), "{md:?}");
            assert_eq!(mac(end, md), Some(KeyInput::ScrollToEnd), "{md:?}");
        }
        assert_eq!(mac(home, shift), Some(KeyInput::SelectDocumentStart));
        assert_eq!(mac(end, shift), Some(KeyInput::SelectDocumentEnd));
        assert_eq!(mac(home, ctrl), Some(KeyInput::DocumentStart));
        assert_eq!(mac(end, ctrl), Some(KeyInput::DocumentEnd));
        assert_eq!(document_as_line(KeyInput::ScrollToStart), KeyInput::Home);
        assert_eq!(document_as_line(KeyInput::ScrollToEnd), KeyInput::End);
        // Through the host's answer, as the App asks.
        crate::platform::with_apple_keys(true, || {
            assert_eq!(map_key(end, none), Some(KeyInput::ScrollToEnd));
        });
        crate::platform::with_apple_keys(false, || {
            assert_eq!(map_key(end, none), Some(KeyInput::End));
        });
    }

    /// The physical PageUp and PageDown: off an Apple host they move the
    /// caret a page, Shift selecting (Alt changes nothing); on one, alone
    /// they scroll and leave the caret (Cocoa's scrollPageUp: and
    /// scrollPageDown:), Option with them moves it (pageUp:, pageDown:) and
    /// Shift selects (pageUpAndModifySelection:), with or without Option.
    /// With Ctrl or Cmd (the logo key) they are the app's on every host.
    #[test]
    fn page_keys_follow_the_host() {
        let none = Modifiers::NONE;
        let shift = mods(true, false, false, false);
        let alt = mods(false, false, true, false);
        let alt_shift = mods(true, false, true, false);
        let (up, down) = (KeyCode::PageUp, KeyCode::PageDown);
        let mac = |code, md| map_key_for(code, md, true);
        let pc = |code, md| map_key_for(code, md, false);
        assert_eq!(pc(up, none), Some(KeyInput::PageUp));
        assert_eq!(pc(down, none), Some(KeyInput::PageDown));
        assert_eq!(pc(up, shift), Some(KeyInput::SelectPageUp));
        assert_eq!(pc(down, shift), Some(KeyInput::SelectPageDown));
        assert_eq!(pc(up, alt), Some(KeyInput::PageUp));
        assert_eq!(pc(down, alt_shift), Some(KeyInput::SelectPageDown));
        assert_eq!(mac(up, none), Some(KeyInput::ScrollPageUp));
        assert_eq!(mac(down, none), Some(KeyInput::ScrollPageDown));
        assert_eq!(mac(up, alt), Some(KeyInput::PageUp));
        assert_eq!(mac(down, alt), Some(KeyInput::PageDown));
        assert_eq!(mac(up, shift), Some(KeyInput::SelectPageUp));
        assert_eq!(mac(down, shift), Some(KeyInput::SelectPageDown));
        assert_eq!(mac(up, alt_shift), Some(KeyInput::SelectPageUp));
        for apple in [false, true] {
            for md in [
                mods(false, true, false, false),
                mods(false, false, false, true),
                mods(true, true, false, false),
            ] {
                assert_eq!(map_key_for(up, md, apple), None, "{md:?}, Apple {apple}");
                assert_eq!(map_key_for(down, md, apple), None, "{md:?}, Apple {apple}");
            }
        }
        // Through the host's answer, as the App asks.
        crate::platform::with_apple_keys(true, || {
            assert_eq!(map_key(down, none), Some(KeyInput::ScrollPageDown));
        });
        crate::platform::with_apple_keys(false, || {
            assert_eq!(map_key(down, none), Some(KeyInput::PageDown));
        });
    }

    /// PageDown and PageUp on a focused button in a scroll container scroll
    /// the container a page (its 200 px less a little: 180), Shift held or
    /// not, page after page to its end, on any host: an Apple host's
    /// PageDown scrolls, and a button has no caret to move. With Ctrl they
    /// scroll nothing.
    #[test]
    fn page_keys_scroll_the_container_around_the_focus() {
        let none = Modifiers::NONE;
        let shift = mods(true, false, false, false);
        let ctrl = mods(false, true, false, false);
        for apple in [false, true] {
            crate::platform::with_apple_keys(apple, || {
                let mut app = list_app();
                app.render_once();
                assert!(app.focus_next());
                assert!(app.press_key_code(KeyCode::PageDown, none));
                assert_eq!(list_offset(&app), 180.0, "Apple {apple}");
                app.render_once();
                assert!(app.press_key_code(KeyCode::PageDown, shift));
                assert_eq!(list_offset(&app), 360.0);
                assert!(app.press_key_code(KeyCode::PageUp, none));
                assert_eq!(list_offset(&app), 180.0);
                assert!(!app.press_key_code(KeyCode::PageDown, ctrl));
                assert_eq!(list_offset(&app), 180.0);
                for _ in 0..5 {
                    app.press_key_code(KeyCode::PageDown, none);
                    app.render_once();
                }
                assert_eq!(list_offset(&app), 800.0, "to the end");
                assert!(!app.press_key_code(KeyCode::PageDown, none), "past it");
                assert_eq!(app.state(), &Vec::<usize>::new(), "no button pressed");
            });
        }
    }

    /// A 200×200 window filled by a scroll container of 20 buttons, each 50
    /// tall: 1000 px of content, so it scrolls up to 800. Tapping row `i`
    /// records `i`.
    fn list_app() -> App<Vec<usize>> {
        App::new(Vec::new(), |_: &Vec<usize>, cx: &mut Cx<Vec<usize>>| {
            let rows = (0..20)
                .map(|i| {
                    button(cx, "")
                        .width(200.0)
                        .height(50.0)
                        .on_tap(cx, move |s| s.push(i))
                })
                .collect();
            crate::widgets::scroll(cx).height(200.0).children(rows)
        })
        .no_font()
        .logical_size(Size::new(200.0, 200.0))
    }

    fn finger(phase: crate::platform::TouchPhase, y: f64) -> crate::platform::Touch {
        crate::platform::Touch {
            id: 1,
            phase,
            position: Point::new(100.0, y),
        }
    }

    fn list_offset(app: &App<Vec<usize>>) -> f64 {
        app.panes[0].scroll_offsets.values().copied().sum()
    }

    /// Drag the finger from `from` to `to` in five moves, `pause` apart on the
    /// test clock. With no pause the moves are simultaneous: too short a span
    /// to measure a velocity, so the lift never flings.
    fn swipe(app: &mut App<Vec<usize>>, from: f64, to: f64, pause: std::time::Duration) {
        use crate::platform::TouchPhase;
        app.touch(finger(TouchPhase::Started, from));
        for i in 1..=5 {
            crate::platform::time::test_clock::advance(pause);
            app.touch(finger(
                TouchPhase::Moved,
                from + (to - from) * i as f64 / 5.0,
            ));
        }
        app.touch(finger(TouchPhase::Ended, to));
    }

    #[test]
    fn a_tap_on_a_touch_screen_still_clicks() {
        use crate::platform::TouchPhase;
        let mut app = list_app();
        app.render_once();
        app.touch(finger(TouchPhase::Started, 75.0));
        // A jitter within the slop.
        app.touch(finger(TouchPhase::Moved, 79.0));
        app.touch(finger(TouchPhase::Ended, 79.0));
        assert_eq!(app.state(), &[1]);
        assert_eq!(list_offset(&app), 0.0);
    }

    #[test]
    fn a_finger_drag_scrolls_the_list_without_clicking() {
        let mut app = list_app();
        app.render_once();
        // Up 100 px in no time on the test clock: no fling.
        swipe(&mut app, 150.0, 50.0, std::time::Duration::ZERO);
        assert!(app.state().is_empty(), "the pressed row didn't click");
        assert_eq!(list_offset(&app), 100.0 - crate::core::touch::SLOP);
        assert!(!app.advance_fling());
        // The rows moved with the content: what's under y=25 is now row 2.
        app.render_once();
        app.click_at(Point::new(100.0, 25.0));
        assert_eq!(app.state(), &[2]);
        // Dragging down past the top stops at the top.
        swipe(&mut app, 20.0, 190.0, std::time::Duration::ZERO);
        assert_eq!(list_offset(&app), 0.0);
        // The mouse wheel still scrolls as before.
        app.hover_at(Point::new(100.0, 100.0));
        assert!(app.scroll_by(40.0));
        app.render_once();
        assert_eq!(list_offset(&app), 40.0);
    }

    #[test]
    fn a_quick_swipe_flings_to_the_end_and_a_touch_stops_it() {
        use crate::platform::TouchPhase;
        let ms = std::time::Duration::from_millis;
        let mut app = list_app();
        app.render_once();
        // 150 px in 50 ms: a fling at a few thousand px/s.
        swipe(&mut app, 180.0, 30.0, ms(10));
        let after_drag = list_offset(&app);
        assert!(app.panes[0].touch.flinging());
        assert!(app.panes[0].animating, "a fling asks for frames");
        crate::platform::time::test_clock::advance(ms(16));
        assert!(app.advance_fling());
        assert!(list_offset(&app) > after_drag, "it keeps going");
        // A finger on the list catches it, and doesn't click the row.
        app.touch(finger(TouchPhase::Started, 100.0));
        assert!(!app.panes[0].touch.flinging());
        app.touch(finger(TouchPhase::Ended, 100.0));
        assert!(app.state().is_empty());

        // From near the end, a fling stops at the end.
        app.panes[0]
            .scroll_offsets
            .iter_mut()
            .for_each(|(_, o)| *o = 700.0);
        app.panes[0].dirty = true;
        app.render_once();
        swipe(&mut app, 180.0, 30.0, ms(10));
        for _ in 0..200 {
            if !app.panes[0].touch.flinging() {
                break;
            }
            crate::platform::time::test_clock::advance(ms(5));
            app.advance_fling();
        }
        assert!(!app.panes[0].touch.flinging(), "the end stops it");
        assert_eq!(list_offset(&app), 800.0);
        assert!(app.state().is_empty());
    }

    #[test]
    fn click_counter_counts_nearby_quick_presses() {
        use crate::platform::time::Instant;
        use std::time::Duration;
        let t0 = Instant::now();
        let p = Point::new(10.0, 10.0);
        let mut c = ClickCounter::default();
        assert_eq!(c.press(t0, p), 1);
        assert_eq!(
            c.press(t0 + Duration::from_millis(200), Point::new(12.0, 9.0)),
            2
        );
        assert_eq!(c.press(t0 + Duration::from_millis(400), p), 3);
        // A fourth press starts over.
        assert_eq!(c.press(t0 + Duration::from_millis(600), p), 1);
        // Too slow: the gap is measured from the previous press.
        assert_eq!(c.press(t0 + Duration::from_millis(1200), p), 1);
        assert_eq!(c.press(t0 + Duration::from_millis(1700), p), 2);
        // Too far away.
        assert_eq!(
            c.press(t0 + Duration::from_millis(1800), Point::new(20.0, 10.0)),
            1
        );
        // Reset forgets the last press.
        c.reset();
        assert_eq!(
            c.press(t0 + Duration::from_millis(1850), Point::new(20.0, 10.0)),
            1
        );
    }

    #[derive(Default)]
    struct Editor {
        buf: crate::widgets::TextInput,
    }

    /// A window that records what the App tells its input method.
    struct ImeWindow(std::cell::RefCell<Vec<Option<crate::platform::ImeState>>>);

    impl crate::platform::Window for ImeWindow {
        fn id(&self) -> WindowId {
            WindowId(1)
        }
        fn inner_size(&self) -> PhysicalSize {
            PhysicalSize::new(300, 100)
        }
        fn scale_factor(&self) -> ScaleFactor {
            ScaleFactor::IDENTITY
        }
        fn request_redraw(&self) {}
        fn set_title(&self, _title: &str) {}
        fn create_surface(&self) -> Box<dyn Surface> {
            unimplemented!("not presented in this test")
        }
        fn set_ime(&self, state: Option<&crate::platform::ImeState>) {
            self.0.borrow_mut().push(state.cloned());
        }
    }

    #[derive(Default)]
    struct TwoFields {
        a: crate::widgets::TextInput,
        b: crate::widgets::TextInput,
    }

    /// An empty field reports no text, before and during a composition: an
    /// input method that holds the document (TSF) must not see the field
    /// change under its composition when the App echoes the preedit.
    #[test]
    fn an_empty_field_reports_the_same_text_while_composing() {
        let mut app = App::new(Editor::default(), |s: &Editor, cx: &mut Cx<Editor>| {
            crate::widgets::text_field(cx, &s.buf, |s| &mut s.buf)
        })
        .no_font()
        .logical_size(Size::new(300.0, 100.0));
        let window = ImeWindow(Default::default());
        assert!(app.focus_next());
        app.render_once();
        app.panes[0].sync_ime(&window, None);
        assert!(app.press_key(KeyInput::Preedit {
            text: "にほん".into(),
            cursor: Some((9, 9)),
        }));
        app.render_once();
        app.panes[0].sync_ime(&window, None);
        let sent = window.0.borrow();
        let before = sent.first().cloned().flatten().expect("the IME is on");
        assert_eq!((before.surrounding.as_str(), before.cursor), ("", 0));
        // Anything sent during the composition says the same.
        for s in sent.iter().skip(1) {
            let s = s.as_ref().expect("still on");
            assert_eq!((s.surrounding.as_str(), s.cursor, s.anchor), ("", 0, 0));
        }
    }

    #[test]
    fn ime_follows_text_focus_and_drops_a_stale_preedit() {
        let mut app = App::new(
            TwoFields::default(),
            |s: &TwoFields, cx: &mut Cx<TwoFields>| {
                let a = crate::widgets::text_field(cx, &s.a, |s| &mut s.a);
                let b = crate::widgets::text_field(cx, &s.b, |s| &mut s.b);
                column(vec![a, b])
            },
        )
        .no_font()
        .logical_size(Size::new(300.0, 100.0));
        let window = ImeWindow(Default::default());
        app.render_once();
        app.panes[0].sync_ime(&window, None);
        // Nothing focused: the IME stays off, and isn't told again.
        assert!(window.0.borrow().is_empty());

        // Focusing a field enables it.
        assert!(app.focus_next());
        app.render_once();
        app.panes[0].sync_ime(&window, None);
        assert_eq!(window.0.borrow().len(), 1);
        assert!(window.0.borrow()[0].is_some());

        // Composition shows in the first field, then focus moves on.
        let preedit = KeyInput::Preedit {
            text: "か".into(),
            cursor: Some((3, 3)),
        };
        assert!(app.press_key(preedit));
        app.panes[0].preedit_owner = app.panes[0].focused;
        assert_eq!(app.state().a.buffer().preedit(), Some("か"));
        assert!(app.focus_next());
        let App { state, panes, .. } = &mut app;
        panes[0].drop_stale_preedit(state);
        assert_eq!(app.state().a.buffer().preedit(), None);
        assert_eq!(app.state().a.text(), "");
        assert_eq!(app.panes[0].preedit_owner, None);
    }

    /// A screen reader's selection (AT-SPI `SetSelection`, delivered as
    /// `Ime::SetSelection`) reaches the focused field, and the field's caret,
    /// selection and label reach the accessibility tree.
    #[test]
    fn an_assistive_selection_reaches_the_field_and_the_tree() {
        let state = Editor {
            buf: crate::widgets::TextInput::from_text("héllo world"),
        };
        let mut app = App::new(state, |s: &Editor, cx: &mut Cx<Editor>| {
            let field = crate::widgets::text_field(cx, &s.buf, |s| &mut s.buf).labelled_by("note");
            column(vec![
                crate::widgets::label(cx, "Note").a11y_id("note"),
                field,
            ])
        })
        .no_font()
        .logical_size(Size::new(300.0, 100.0));
        assert!(app.focus_next());
        assert!(app.press_key(KeyInput::SetSelection {
            anchor: 1,
            caret: 6
        }));
        assert_eq!(
            app.state().buf.buffer().selected_text().as_deref(),
            Some("éllo")
        );
        app.render_once();
        let tree = app.accessibility_tree().unwrap();
        let field = tree
            .descendants()
            .into_iter()
            .find(|n| n.role == crate::core::Role::TextField)
            .unwrap();
        assert_eq!(field.name, "héllo world");
        assert_eq!((field.caret, field.text_selection), (Some(6), Some((1, 6))));
        assert_eq!(field.labelled_by.as_deref(), Some("note"));
        let label = tree.descendants().into_iter().find(|n| n.name == "Note");
        assert_eq!(label.and_then(|l| l.id.as_deref()), Some("note"));
        // A plain caret clears the selection.
        assert!(app.press_key(KeyInput::SetSelection {
            anchor: 99,
            caret: 99
        }));
        assert_eq!(app.state().buf.buffer().selection(), None);
        assert_eq!(app.state().buf.buffer().caret(), "héllo world".len());
    }

    #[test]
    fn double_click_selects_word_and_triple_click_selects_all() {
        use crate::platform::time::Instant;
        use std::time::Duration;
        let Some(font) = Font::system_default() else {
            eprintln!("skipping: no system font found");
            return;
        };
        let state = Editor {
            buf: crate::widgets::TextInput::from_text("hello world"),
        };
        let mut app = App::new(state, |s: &Editor, cx: &mut Cx<Editor>| {
            crate::widgets::text_field(cx, &s.buf, |s| &mut s.buf)
                .width(300.0)
                .height(40.0)
        })
        .logical_size(Size::new(300.0, 40.0))
        .font(font);
        app.render_once();
        // Find a point over "world": the far right of the text, but well inside
        // the field (the text starts after the field's padding).
        let tree = app.panes[0].tree.clone().unwrap();
        let leaf = {
            fn first_text(n: &LayoutNode) -> Option<&LayoutNode> {
                if matches!(n.content, crate::core::NodeContent::Text { .. }) {
                    return Some(n);
                }
                n.children.iter().find_map(first_text)
            }
            first_text(&tree).unwrap().bounds
        };
        let at = Point::new(leaf.max_x() - 8.0, leaf.center().y);
        let press = |app: &mut App<Editor>, t: Instant| {
            let App {
                state,
                theme,
                font,
                panes,
                ..
            } = app;
            assert!(panes[0].text_press_at(state, theme, font.get(), at, t));
            panes[0].end_text_select();
        };
        let t0 = Instant::now();
        press(&mut app, t0);
        assert_eq!(app.state().buf.buffer().selection(), None);
        press(&mut app, t0 + Duration::from_millis(150));
        assert_eq!(
            app.state().buf.buffer().selected_text().as_deref(),
            Some("world")
        );
        press(&mut app, t0 + Duration::from_millis(300));
        assert_eq!(
            app.state().buf.buffer().selected_text().as_deref(),
            Some("hello world")
        );
        // A slow second press is a fresh single click.
        press(&mut app, t0 + Duration::from_millis(2000));
        press(&mut app, t0 + Duration::from_millis(2600));
        assert_eq!(app.state().buf.buffer().selection(), None);
    }

    // --- Transforms and group opacity -------------------------------------

    #[test]
    fn a_scaled_button_is_clicked_where_it_is_drawn() {
        use crate::geometry::Transform;
        let mut app = App::new(
            Counter { n: 0 },
            |_state: &Counter, cx: &mut Cx<Counter>| {
                column(vec![
                    button(cx, "")
                        .width(200.0)
                        .height(80.0)
                        .transform(Transform::IDENTITY.scale(0.5))
                        .on_tap(cx, |s| s.n += 1),
                ])
            },
        )
        .no_font()
        .logical_size(Size::new(200.0, 80.0));
        // Drawn over (50..150, 20..60): its laid-out corner misses.
        assert!(!app.click_at(Point::new(20.0, 10.0)));
        assert_eq!(app.state().n, 0);
        assert!(app.click_at(Point::new(60.0, 30.0)));
        assert_eq!(app.state().n, 1);
    }

    #[test]
    fn a_turned_slider_drags_in_its_own_direction() {
        use crate::geometry::Transform;
        // Turned half a turn, the slider's left end is on the right.
        let mut app = App::new(Volume::default(), |s: &Volume, cx: &mut Cx<Volume>| {
            crate::widgets::slider(cx, s.level, |v, f| v.level = f)
                .width(200.0)
                .transform(Transform::IDENTITY.rotate_degrees(180.0))
        })
        .no_font()
        .logical_size(Size::new(200.0, 40.0));
        // The slider's middle, which a half turn about it leaves in place.
        let _ = app.render_frame();
        let tree = app.panes[0].tree.as_ref().unwrap();
        let (slider, _, _) = crate::core::node_to_window(tree, &|n| n.drag.is_some()).unwrap();
        let mid_y = slider.bounds.center().y;
        // Pressed at x = 150 on screen: x = 50 of the slider, a quarter in.
        app.drag_at_point(Point::new(150.0, mid_y));
        assert!(
            (app.state().level - 0.25).abs() < 1e-9,
            "got {}",
            app.state().level
        );
        app.drag_at_point(Point::new(20.0, mid_y));
        assert!(
            (app.state().level - 0.9).abs() < 1e-9,
            "got {}",
            app.state().level
        );
        app.end_drag();
    }

    /// Growing a box with a transform damages where it is drawn now, which
    /// reaches past its laid-out bounds, and not the whole window.
    #[test]
    fn a_transform_change_damages_the_drawn_area() {
        use crate::core::BoxStyle;
        use crate::geometry::Transform;
        use crate::render::Color;
        let mut app = App::new(false, |grown: &bool, cx: &mut Cx<bool>| {
            let scale = if *grown { 1.5 } else { 1.0 };
            column(vec![
                Element::boxed(BoxStyle::default())
                    .width(300.0)
                    .height(40.0)
                    .on_tap(cx, |g| *g = !*g),
                Element::boxed(BoxStyle {
                    fill: Some(Color::rgb(0, 0, 200)),
                    radius: 0.0,
                    border: None,
                })
                .width(40.0)
                .height(40.0)
                .transform(Transform::IDENTITY.scale(scale)),
            ])
        })
        .no_font()
        .logical_size(Size::new(300.0, 120.0));
        let _ = app.render_frame();
        let _ = app.render_frame();
        app.click_at(Point::new(250.0, 20.0));
        // Hover and focus aside, the box grew about its center (20, 60) to
        // cover (−10..50, 30..90).
        app.hover_at(Point::new(-100.0, -100.0));
        let (_, damage) = app.render_frame();
        let Damage::Regions(_) = &damage else {
            panic!("expected localized damage, got {damage:?}");
        };
        let b = damage.bounding().unwrap();
        assert!(
            b.max_y() >= 90.0 && b.min_x() <= 0.0,
            "covers the grown box: {b:?}"
        );
    }
}
