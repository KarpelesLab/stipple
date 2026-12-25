//! The UI Automation events a window's bridge raises as an app changes,
//! planned from the platform trees it is handed (`uia_logic::events`, the
//! COM-free half of `uia::plan_events`), through the app's event handler as
//! a Windows window drives it: touchdemo's view under its native theme, in
//! a window that hosts live OS controls.
//!
//! A toast coming in puts the window's content a level down, under a new
//! node, with the toast's layer beside it. The window's live controls keep
//! their ids (each its element's), so no OS child window comes or goes:
//! a client listening on the window hears of the toast only from the
//! provider's own structure events, which have to come from inside the
//! window's fragment (a `ChildAdded` on what came in), not only from its
//! root, the window's own element.
//!
//! A scroll bar set through its RangeValue pattern (what `SetValue` does,
//! without the COM) scrolls its list there, and the swap raises the bar's
//! `RangeValue.Value` beside the list's Scroll percent.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use crate::App;
use crate::core::{Cx, Element, Menu, MenuItem};
use crate::geometry::{PhysicalSize, ScaleFactor, Size};
use crate::layout::Axis;
use crate::platform::access::{A11yNode, A11yRole};
use crate::platform::backend::headless::HeadlessSurface;
use crate::platform::native::{NativeView, NativeViewEvent};
use crate::platform::uia_logic::{self, UiaEvent};
use crate::platform::{ControlFlow, Event, Window, WindowId};
use crate::render::Surface;
use crate::style::{ScrollBarLook, Theme};
use crate::widgets::{
    TextInput, ToastKind, Toasts, button, checkbox, column, label, row, text_field, toasts,
};

/// What touchdemo shows on a desktop: a field, two labels, a list of rows
/// built by hand (each with a context menu, "Row 2" raising a toast), a
/// sideways strip of chips, a box with a checkbox beside it, and the
/// toasts.
#[derive(Default)]
struct Demo {
    field: TextInput,
    tapped: Vec<usize>,
    remember: bool,
    toasts: Toasts,
}

fn view(s: &Demo, cx: &mut Cx<Demo>) -> Element {
    let field = text_field(cx, &s.field, |s| &mut s.field).height(44.0);
    let rows = (0..30)
        .map(|i| {
            button(cx, format!("Row {i}"))
                .height(48.0)
                .on_tap(cx, move |s: &mut Demo| {
                    s.tapped.push(i);
                    if i == 2 {
                        s.toasts.push(format!("Row {i} tapped"), ToastKind::Info);
                    }
                })
                .context_menu(
                    cx,
                    Menu::new("").item(MenuItem::new(format!("Pin row {i}"), |_: &mut Demo| {})),
                )
        })
        .collect();
    let id = cx.register_scroll();
    let list = Element::stack(Axis::Vertical, vec![column(rows).gap(4.0)])
        .height(400.0)
        .scrollable(id);
    let chips = (0..12)
        .map(|i| button(cx, format!("Chip {i}")).width(90.0))
        .collect();
    let strip_id = cx.register_scroll();
    let strip = Element::stack(Axis::Horizontal, vec![row(chips).gap(4.0)])
        .height(44.0)
        .scrollable(strip_id);
    toasts(cx, &s.toasts, |s| &mut s.toasts);
    let pinch = label(cx, "Pinch me: 1.00x").height(100.0);
    let remember = checkbox(cx, "Remember", s.remember, |s: &mut Demo| {
        s.remember = !s.remember;
    });
    let tapped = label(cx, format!("Rows tapped: {}", s.tapped.len()));
    column(vec![
        field,
        row(vec![tapped, label(cx, "Drag file")]).gap(24.0),
        list,
        strip,
        row(vec![pinch.grow(1.0), remember]).gap(8.0),
    ])
    .gap(12.0)
    .grow(1.0)
}

/// What the window was handed.
#[derive(Default)]
struct Seen {
    views: Vec<Vec<NativeView>>,
    trees: Vec<A11yNode>,
}

/// A window that hosts live OS controls, as Windows' does.
struct HostWindow {
    seen: Rc<RefCell<Seen>>,
}

impl Window for HostWindow {
    fn id(&self) -> WindowId {
        WindowId(1)
    }
    fn inner_size(&self) -> PhysicalSize {
        PhysicalSize::new(360, 720)
    }
    fn scale_factor(&self) -> ScaleFactor {
        ScaleFactor::IDENTITY
    }
    fn request_redraw(&self) {}
    fn set_title(&self, _title: &str) {}
    fn create_surface(&self) -> Box<dyn Surface> {
        Box::new(HeadlessSurface::new(self.inner_size()).0)
    }
    fn hosts_native_views(&self) -> bool {
        true
    }
    fn set_native_views(&self, views: &[NativeView]) {
        self.seen.borrow_mut().views.push(views.to_vec());
    }
    fn set_accessibility_tree(&self, root: &A11yNode) {
        self.seen.borrow_mut().trees.push(root.clone());
    }
}

type Handler = Box<dyn FnMut(Event, &dyn Window) -> ControlFlow>;

/// The path to the first node `pred` picks, depth first.
fn path_to(n: &A11yNode, pred: &dyn Fn(&A11yNode) -> bool) -> Option<Vec<usize>> {
    if pred(n) {
        return Some(Vec::new());
    }
    n.children.iter().enumerate().find_map(|(i, c)| {
        path_to(c, pred).map(|mut p| {
            p.insert(0, i);
            p
        })
    })
}

/// touchdemo's theme.
fn demo_theme() -> Theme {
    Theme::native().native_text_editing(false)
}

/// touchdemo's app in `theme` in a window that hosts live OS controls, and
/// the handler that drives it.
fn demo_window(theme: Theme) -> (Handler, HostWindow, Rc<RefCell<Seen>>) {
    let app = App::new(Demo::default(), view)
        .no_font()
        .theme(theme)
        .logical_size(Size::new(360.0, 720.0));
    let (_, handler) = app.into_handler();
    let seen = Rc::new(RefCell::new(Seen::default()));
    let window = HostWindow { seen: seen.clone() };
    (Box::new(handler), window, seen)
}

/// Half a second of frames, on the test clock.
fn frames(handler: &mut Handler, window: &HostWindow) {
    for _ in 0..30 {
        crate::platform::time::test_clock::advance(std::time::Duration::from_millis(16));
        handler(Event::RedrawRequested, window);
    }
}

#[test]
fn a_toast_coming_in_is_told_from_inside_the_window_whose_live_controls_stay() {
    let (mut handler, window, seen) = demo_window(demo_theme());
    frames(&mut handler, &window);
    let before = seen.borrow().trees.last().cloned().expect("a tree");
    let live: Vec<NativeView> = seen.borrow().views.last().cloned().unwrap_or_default();
    let (trees_before, views_before) = (seen.borrow().trees.len(), seen.borrow().views.len());

    // A tap on "Row 2": its live control's press where it has one (a click
    // on the OS button), else a click in its middle.
    let row2 = path_to(&before, &|n| n.name == "Row 2").expect("Row 2");
    match live.iter().find(|v| v.title == "Row 2") {
        Some(v) => {
            let event = NativeViewEvent::Activated;
            handler(Event::NativeView { id: v.id, event }, &window);
        }
        None => {
            for e in before.at_path(&row2).unwrap().click_events() {
                handler(e, &window);
            }
        }
    }
    frames(&mut handler, &window);

    // The trees the window was handed since, up to the first with the toast.
    let seen = seen.borrow();
    let mut shown = &before;
    let mut planned = Vec::new();
    let mut toast = None;
    for tree in &seen.trees[trees_before..] {
        planned.extend(uia_logic::events(shown, tree));
        shown = tree;
        toast = path_to(tree, &|n| n.role == A11yRole::Alert);
        if toast.is_some() {
            break;
        }
    }
    let toast = toast.expect("the toast came in");
    assert_eq!(toast.len(), 2, "on its layer beside the content: {toast:?}");
    // Its layer is a child added to the root, raised by the layer itself.
    let layer = toast[..1].to_vec();
    assert!(
        planned.contains(&UiaEvent::ChildAdded {
            path: layer.clone()
        }),
        "a ChildAdded on the toast's layer {layer:?}: {planned:?}"
    );
    assert!(planned.contains(&UiaEvent::ChildrenInvalidated { path: vec![] }));

    // No live control came or went: no OS child window was made or
    // destroyed for the toast (on a platform that has them).
    let ids = |views: &[NativeView]| views.iter().map(|v| v.id).collect::<BTreeSet<u64>>();
    for views in &seen.views[views_before..] {
        assert_eq!(ids(views), ids(&live), "the live controls kept their ids");
    }
}

#[test]
fn setting_the_lists_scroll_bar_scrolls_it_and_raises_the_bars_value() {
    // Windows' bar (arrow buttons at its ends), a classic one, an overlay
    // and a touch screen's: the wheel at the bar reaches the list each time.
    for look in [
        ScrollBarLook::WINDOWS,
        ScrollBarLook::CLASSIC,
        ScrollBarLook::OVERLAY,
        ScrollBarLook::TOUCH,
    ] {
        set_the_lists_bar(demo_theme().scroll_bar(look));
    }
}

fn set_the_lists_bar(theme: Theme) {
    let (mut handler, window, seen) = demo_window(theme);
    frames(&mut handler, &window);
    let first = seen.borrow().trees.last().cloned().expect("a tree");
    let is_bar = |n: &A11yNode| n.scroll_bar.is_some_and(|s| !s.horizontal);
    let bar_path = path_to(&first, &is_bar).expect("the list's vertical bar");
    let pane_path = bar_path[..bar_path.len() - 1].to_vec();
    let s = first.at_path(&bar_path).unwrap().scroll_bar.unwrap();
    let (value, min, max, small, large) = uia_logic::bar_numbers(&s);
    assert_eq!((value, min), (0.0, 0.0));
    assert!(max > 0.0 && large > small, "{:?}", (max, small, large));
    // Where a row is, read from a tree.
    let top_of = |t: &A11yNode, name: &str| {
        let p = path_to(t, &|n| n.name == name).expect(name);
        t.at_path(&p).unwrap().bounds.1
    };

    let mut shown = first.clone();
    for (want, percent) in [(max, 100.0), (max / 2.0, 50.0)] {
        // SetValue(want) on the bar where it is now (as the provider reads
        // its live node): a wheel at the bar.
        let bar = shown.at_path(&bar_path).unwrap().clone();
        let s = bar.scroll_bar.unwrap();
        let to = uia_logic::bar_target(&s, want).expect("in its range");
        let from = shown.clone();
        let trees_before = seen.borrow().trees.len();
        for e in bar.scroll_by_events(s.to(to)).expect("a scroll") {
            handler(e, &window);
        }
        frames(&mut handler, &window);
        let trees = seen.borrow().trees[trees_before..].to_vec();
        let now = trees.last().cloned().expect("a tree after the scroll");
        let got = now.at_path(&bar_path).unwrap().scroll_bar.unwrap();
        assert!((got.offset - want).abs() < 0.5, "{} for {want}", got.offset);
        // The list moved by as much: its last row came up with it.
        let moved = top_of(&from, "Row 29") - top_of(&now, "Row 29");
        assert!(
            (moved - (want - s.offset)).abs() < 0.5,
            "Row 29 moved {moved} for {}",
            want - s.offset
        );
        // The swaps raised the list's percent and the bar's value, ending
        // where it is.
        let mut planned = Vec::new();
        let mut was = &from;
        for t in &trees {
            planned.extend(uia_logic::events(was, t));
            was = t;
        }
        let last = |property| {
            planned.iter().rev().find_map(|e| match e {
                UiaEvent::Property {
                    path,
                    property: p,
                    new,
                    ..
                } if *p == property && (path == &bar_path || path == &pane_path) => {
                    Some((path.clone(), new.clone()))
                }
                _ => None,
            })
        };
        assert_eq!(
            last(uia_logic::RANGE_VALUE_VALUE),
            Some((bar_path.clone(), uia_logic::Val::R8(got.offset))),
            "{planned:?}"
        );
        match last(uia_logic::SCROLL_VERTICAL_PERCENT) {
            Some((path, uia_logic::Val::R8(p))) => {
                assert_eq!(path, pane_path);
                assert!((p - percent).abs() < 0.1, "{p}% for {percent}%");
            }
            other => panic!("no Scroll percent change on the list: {other:?} {planned:?}"),
        }
        shown = now;
    }
    // Past the end is refused (`E_INVALIDARG`), as for a slider.
    let s = shown.at_path(&bar_path).unwrap().scroll_bar.unwrap();
    assert_eq!(uia_logic::bar_target(&s, max + 1.0), None);
}
