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
use crate::style::Theme;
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

#[test]
fn a_toast_coming_in_is_told_from_inside_the_window_whose_live_controls_stay() {
    // touchdemo's theme.
    let app = App::new(Demo::default(), view)
        .no_font()
        .theme(Theme::native().native_text_editing(false))
        .logical_size(Size::new(360.0, 720.0));
    let (_, handler) = app.into_handler();
    let mut handler: Handler = Box::new(handler);
    let seen = Rc::new(RefCell::new(Seen::default()));
    let window = HostWindow { seen: seen.clone() };
    let frames = |handler: &mut Handler| {
        for _ in 0..30 {
            crate::platform::time::test_clock::advance(std::time::Duration::from_millis(16));
            handler(Event::RedrawRequested, &window);
        }
    };
    frames(&mut handler);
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
    frames(&mut handler);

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
