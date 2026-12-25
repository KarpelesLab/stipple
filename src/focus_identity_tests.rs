//! Keyboard focus, and what else a window keeps by the handles a build hands
//! out, follows its element's identity from one build to the next rather
//! than the order handlers were registered in: rows inserted above the
//! focused one, or reordered around it, leave the focus on it when they are
//! keyed; a focused keyed element that goes takes the focus with it instead
//! of passing it to a neighbour; a field keeps its input-method composition
//! through rows inserted above it; and a press or an open context menu
//! stays with its element.
//!
//! An unkeyed element is its place below its nearest keyed ancestor: what
//! changes outside that ancestor leaves it focused, and rows inserted before
//! it among its unkeyed siblings move the focus with the place. Where its
//! identity has no key at all and the place finds no field, or something
//! before it moved the place (an error label appearing above an unkeyed
//! form, its fields in a column of their own or right under the label), the
//! focus and the composition stay in the field by its number, as they did
//! before identities; a field coming into a toolbar beside the form, which
//! takes the form's numbers and leaves its places, has the focus follow the
//! place.

use std::collections::HashMap;

use crate::App;
use crate::core::{Cx, Element, KeyInput, Menu, MenuItem, Role};
use crate::geometry::{PhysicalSize, Point, ScaleFactor, Size};
use crate::platform::{ButtonState, Event, ImeState, PointerButton, Window, WindowId};
use crate::render::Surface;
use crate::widgets::{TextInput, button, column, label, row, text_field};

#[derive(Default)]
struct Feed {
    /// The rows, top first, by id.
    rows: Vec<u32>,
    /// Each row keyed by its id.
    keyed: bool,
    /// The rows are text fields (else buttons with a context menu).
    fields: bool,
    /// The list keyed as a whole (its rows' paths start there).
    keyed_list: bool,
    /// A banner with a button above the list.
    banner: bool,
    inputs: HashMap<u32, TextInput>,
    tapped: Vec<u32>,
    picked: Vec<String>,
}

fn feed(s: &Feed, cx: &mut Cx<Feed>) -> Element {
    // The banner's button registers before the rows (a tap handler, by
    // number before theirs).
    let mut children = Vec::new();
    if s.banner {
        children.push(column(vec![
            label(cx, "Offline"),
            button(cx, "Retry").on_tap(cx, |s: &mut Feed| s.tapped.push(0)),
        ]));
    }
    let empty = TextInput::new();
    let rows = s
        .rows
        .iter()
        .map(|&id| {
            let row = if s.fields {
                let input = s.inputs.get(&id).unwrap_or(&empty);
                text_field(cx, input, move |s: &mut Feed| {
                    s.inputs.entry(id).or_default()
                })
                .placeholder(format!("Field {id}"))
            } else {
                let menu = Menu::new("").item(MenuItem::new(
                    format!("Delete {id}"),
                    move |s: &mut Feed| s.picked.push(format!("delete {id}")),
                ));
                button(cx, format!("Row {id}"))
                    .on_tap(cx, move |s: &mut Feed| s.tapped.push(id))
                    .context_menu(cx, menu)
            };
            let row = row.height(30.0);
            if s.keyed { row.key(("row", id)) } else { row }
        })
        .collect();
    let list = column(rows);
    let list = if s.keyed_list { list.key("list") } else { list };
    children.push(list);
    column(children)
}

fn app(state: Feed) -> App<Feed> {
    let mut app = App::new(state, feed)
        .no_font()
        .logical_size(Size::new(300.0, 500.0));
    app.render_once();
    app
}

fn rows(ids: &[u32], keyed: bool) -> Feed {
    Feed {
        rows: ids.to_vec(),
        keyed,
        ..Feed::default()
    }
}

/// Change the state as a handler would, and build the next frame.
fn change(app: &mut App<Feed>, f: impl FnOnce(&mut Feed)) {
    f(&mut app.state);
    app.panes[0].dirty = true;
    app.render_once();
}

/// The focused element's name (a field's placeholder), as a screen reader
/// sees it.
fn focused(app: &mut App<Feed>) -> Option<String> {
    let tree = app.accessibility_tree()?;
    tree.descendants()
        .into_iter()
        .find(|n| n.focused)
        .map(|n| n.placeholder.clone().unwrap_or_else(|| n.name.clone()))
}

/// Tab until `name` has the focus.
fn tab_to(app: &mut App<Feed>, name: &str) {
    for _ in 0..20 {
        if focused(app).as_deref() == Some(name) {
            return;
        }
        app.focus_next();
        app.render_once();
    }
    panic!("{name} never took the focus");
}

#[test]
fn keyed_rows_inserted_above_the_focused_button_leave_the_focus_on_it() {
    let mut app = app(rows(&[3, 2, 1], true));
    tab_to(&mut app, "Row 2");
    // A message arrives at the top, then two more.
    change(&mut app, |s| s.rows.insert(0, 4));
    change(&mut app, |s| s.rows.splice(0..0, [6, 5]).for_each(drop));
    assert_eq!(focused(&mut app).as_deref(), Some("Row 2"));
    // Enter presses it, not the row now where it was.
    assert!(app.press_key(KeyInput::Enter));
    assert_eq!(app.state().tapped, [2]);
    // Tab goes on from it.
    app.focus_next();
    assert_eq!(focused(&mut app).as_deref(), Some("Row 1"));
}

#[test]
fn keyed_fields_inserted_above_the_focused_field_leave_the_typing_in_it() {
    let mut app = app(Feed {
        fields: true,
        ..rows(&[2, 1], true)
    });
    tab_to(&mut app, "Field 1");
    assert!(app.type_text("ab"));
    // Fields above it register key handlers before it: its handle's number
    // goes to "Field 3" by registration order.
    change(&mut app, |s| s.rows.splice(0..0, [4, 3]).for_each(drop));
    assert_eq!(focused(&mut app).as_deref(), Some("Field 1"));
    assert!(app.type_text("c"));
    assert_eq!(app.state().inputs[&1].text(), "abc");
    assert!(
        app.state()
            .inputs
            .get(&3)
            .is_none_or(|i| i.text().is_empty())
    );
}

#[test]
fn an_unkeyed_element_is_its_place_below_its_nearest_keyed_ancestor() {
    // Unkeyed rows in a keyed list: a banner (with a button) appearing above
    // the list leaves the rows' paths, and the focus, as they were.
    let mut app = app(Feed {
        keyed_list: true,
        ..rows(&[3, 2, 1], false)
    });
    tab_to(&mut app, "Row 2");
    change(&mut app, |s| s.banner = true);
    assert_eq!(focused(&mut app).as_deref(), Some("Row 2"));
    assert!(app.press_key(KeyInput::Enter));
    assert_eq!(app.state().tapped, [2]);
    change(&mut app, |s| s.banner = false);
    assert_eq!(focused(&mut app).as_deref(), Some("Row 2"));
    // A row inserted above it among its unkeyed siblings: the second row's
    // place is the focused one, and the row now there has it.
    change(&mut app, |s| s.rows.insert(0, 4));
    assert_eq!(focused(&mut app).as_deref(), Some("Row 3"));
}

#[test]
fn a_focused_element_that_goes_takes_the_focus_with_it() {
    for keyed in [true, false] {
        let mut app = app(rows(&[3, 2, 1], keyed));
        tab_to(&mut app, "Row 1");
        // The last row goes: nothing else is it (by key, or by place).
        change(&mut app, |s| s.rows.retain(|&r| r != 1));
        assert_eq!(app.focused(), None, "keyed {keyed}");
        assert_eq!(focused(&mut app), None);
        assert!(!app.press_key(KeyInput::Enter));
        assert!(app.state().tapped.is_empty());
        // Tab starts again from the top.
        app.focus_next();
        assert_eq!(focused(&mut app).as_deref(), Some("Row 3"));
    }
    // A keyed row going from the middle doesn't hand the focus to the row
    // after it, which took its number.
    let mut app = app(rows(&[3, 2, 1], true));
    tab_to(&mut app, "Row 2");
    change(&mut app, |s| s.rows.retain(|&r| r != 2));
    assert_eq!(focused(&mut app), None);
    assert!(!app.press_key(KeyInput::Enter));
    assert!(app.state().tapped.is_empty());
}

#[test]
fn focus_in_a_keyed_list_follows_its_row_when_the_rows_reorder() {
    let mut app = app(rows(&[1, 2, 3], true));
    tab_to(&mut app, "Row 3");
    change(&mut app, |s| s.rows = vec![3, 1, 2]);
    assert_eq!(focused(&mut app).as_deref(), Some("Row 3"));
    // Tab order is the new one.
    app.focus_next();
    assert_eq!(focused(&mut app).as_deref(), Some("Row 1"));
    change(&mut app, |s| s.rows.reverse());
    assert_eq!(focused(&mut app).as_deref(), Some("Row 1"));
    assert!(app.press_key(KeyInput::Enter));
    assert_eq!(app.state().tapped, [1]);
}

/// A window that records what the App tells its input method.
struct ImeWindow(std::cell::RefCell<Vec<Option<ImeState>>>);

impl Window for ImeWindow {
    fn id(&self) -> WindowId {
        WindowId(1)
    }
    fn inner_size(&self) -> PhysicalSize {
        PhysicalSize::new(300, 500)
    }
    fn scale_factor(&self) -> ScaleFactor {
        ScaleFactor::IDENTITY
    }
    fn request_redraw(&self) {}
    fn set_title(&self, _title: &str) {}
    fn create_surface(&self) -> Box<dyn Surface> {
        unimplemented!("not presented in this test")
    }
    fn set_ime(&self, state: Option<&ImeState>) {
        self.0.borrow_mut().push(state.cloned());
    }
}

#[test]
fn a_focused_field_keeps_its_composition_through_rows_inserted_above_it() {
    let mut app = app(Feed {
        fields: true,
        ..rows(&[2, 1], true)
    });
    let window = ImeWindow(Default::default());
    tab_to(&mut app, "Field 1");
    assert!(app.type_text("ab"));
    // The input method composes in it (as the run loop takes `Ime::Preedit`).
    let preedit = KeyInput::Preedit {
        text: "か".into(),
        cursor: Some((3, 3)),
    };
    assert!(app.press_key(preedit));
    app.panes[0].preedit_owner = app.panes[0].focused;
    app.render_once();
    app.panes[0].sync_ime(&window, None);
    let before = window.0.borrow().last().cloned().flatten().expect("on");
    // Two fields arrive above it, mid-composition.
    change(&mut app, |s| s.rows.splice(0..0, [4, 3]).for_each(drop));
    assert_eq!(focused(&mut app).as_deref(), Some("Field 1"));
    assert_eq!(app.panes[0].preedit_owner, app.panes[0].focused);
    // The run loop drops a composition whose field lost the focus: this one
    // didn't, so it stays, and nothing went to the field now in its place.
    let App { state, panes, .. } = &mut app;
    panes[0].drop_stale_preedit(state);
    assert_eq!(app.state().inputs[&1].buffer().preedit(), Some("か"));
    assert!(
        app.state()
            .inputs
            .get(&3)
            .is_none_or(|i| i.text().is_empty())
    );
    // The input method is told the same field moved down, its text as it was.
    app.panes[0].sync_ime(&window, None);
    let after = window
        .0
        .borrow()
        .last()
        .cloned()
        .flatten()
        .expect("still on");
    assert_eq!(after.surrounding, before.surrounding);
    assert!(after.cursor_area.min_y() > before.cursor_area.min_y());
    // The composition ends in it.
    assert!(app.press_key(KeyInput::Text("漢".into())));
    assert_eq!(app.state().inputs[&1].text(), "ab漢");
    // The field going mid-composition takes the composition with it.
    app.press_key(KeyInput::Preedit {
        text: "じ".into(),
        cursor: Some((3, 3)),
    });
    app.panes[0].preedit_owner = app.panes[0].focused;
    change(&mut app, |s| s.rows.retain(|&r| r != 1));
    assert_eq!(app.panes[0].preedit_owner, None);
    assert_eq!(app.focused(), None);
    app.panes[0].sync_ime(&window, None);
    assert_eq!(
        window.0.borrow().last(),
        Some(&None),
        "the input method is off"
    );
}

fn press(button: PointerButton, at: Point) -> Event {
    Event::PointerButton {
        button,
        state: ButtonState::Pressed,
        position: at,
    }
}

fn release(button: PointerButton, at: Point) -> Event {
    Event::PointerButton {
        button,
        state: ButtonState::Released,
        position: at,
    }
}

#[test]
fn a_press_stays_with_its_button_when_rows_come_in_above_it() {
    let mut app = app(rows(&[3, 2, 1], true));
    let at = app.find(Role::Button, "Row 2").unwrap().bounds.center();
    app.pointer_event(press(PointerButton::Left, at));
    // A row arrives above before the button is released: "Row 3" moves
    // under the pointer, with the number the pressed button had.
    change(&mut app, |s| s.rows.insert(0, 4));
    assert_eq!(app.find(Role::Button, "Row 3").unwrap().bounds.center(), at);
    app.pointer_event(release(PointerButton::Left, at));
    // Released off the button pressed: nothing is clicked.
    assert!(app.state().tapped.is_empty());
    // Pressed and released on it where it is now, it clicks.
    let now = app.find(Role::Button, "Row 2").unwrap().bounds.center();
    app.pointer_event(press(PointerButton::Left, now));
    change(&mut app, |s| s.rows.insert(0, 5));
    let moved = app.find(Role::Button, "Row 2").unwrap().bounds.center();
    app.pointer_event(release(PointerButton::Left, moved));
    assert_eq!(app.state().tapped, [2]);
}

fn menu_items(app: &mut App<Feed>) -> Vec<String> {
    let tree = app.accessibility_tree().unwrap();
    tree.descendants()
        .into_iter()
        .filter(|n| n.role == Role::MenuItem)
        .map(|n| n.name.clone())
        .collect()
}

#[test]
fn an_open_context_menu_stays_its_rows_when_rows_come_in_above_it() {
    let mut app = app(rows(&[3, 2, 1], true));
    let at = app.find(Role::Button, "Row 2").unwrap().bounds.center();
    app.pointer_event(press(PointerButton::Right, at));
    app.pointer_event(release(PointerButton::Right, at));
    app.render_once();
    assert_eq!(menu_items(&mut app), ["Delete 2"]);
    // A row arrives above: by number, the menu would be "Row 3"'s now.
    change(&mut app, |s| s.rows.insert(0, 4));
    assert_eq!(menu_items(&mut app), ["Delete 2"]);
    assert!(app.click(Role::MenuItem, "Delete 2"));
    assert_eq!(app.state().picked, ["delete 2"]);
    // Its row going closes it.
    let at = app.find(Role::Button, "Row 1").unwrap().bounds.center();
    app.pointer_event(press(PointerButton::Right, at));
    app.pointer_event(release(PointerButton::Right, at));
    app.render_once();
    assert_eq!(menu_items(&mut app), ["Delete 1"]);
    change(&mut app, |s| s.rows.retain(|&r| r != 1));
    assert!(menu_items(&mut app).is_empty());
}

/// A sign-up form: a toolbar (a Find field coming into it when `search`),
/// an error label appearing under it when `error`, then the Name and Mail
/// fields, in a column of their own when `nested` or right in the page's.
/// Nothing is keyed.
#[derive(Default)]
struct Signup {
    search: bool,
    error: bool,
    nested: bool,
    find: TextInput,
    name: TextInput,
    mail: TextInput,
}

fn signup(s: &Signup, cx: &mut Cx<Signup>) -> Element {
    let mut tools = vec![button(cx, "Bold").on_tap(cx, |_: &mut Signup| {})];
    if s.search {
        tools.push(text_field(cx, &s.find, |s: &mut Signup| &mut s.find).placeholder("Find"));
    }
    let name = text_field(cx, &s.name, |s: &mut Signup| &mut s.name).placeholder("Name");
    let mail = text_field(cx, &s.mail, |s: &mut Signup| &mut s.mail).placeholder("Mail");
    let mut page = vec![row(tools)];
    if s.error {
        page.push(label(cx, "Name is required"));
    }
    if s.nested {
        page.push(column(vec![name, mail]));
    } else {
        page.extend([name, mail]);
    }
    column(page)
}

fn signup_app(nested: bool) -> App<Signup> {
    let state = Signup {
        nested,
        ..Signup::default()
    };
    let mut app = App::new(state, signup)
        .no_font()
        .logical_size(Size::new(300.0, 400.0));
    app.render_once();
    app
}

fn signup_focused(app: &mut App<Signup>) -> Option<String> {
    let tree = app.accessibility_tree()?;
    tree.descendants()
        .into_iter()
        .find(|n| n.focused)
        .map(|n| n.placeholder.clone().unwrap_or_else(|| n.name.clone()))
}

fn signup_change(app: &mut App<Signup>, f: impl FnOnce(&mut Signup)) {
    f(&mut app.state);
    app.panes[0].dirty = true;
    app.render_once();
}

#[test]
fn an_error_label_above_an_unkeyed_form_leaves_the_focus_and_the_composition_in_its_field() {
    for nested in [true, false] {
        let mut app = signup_app(nested);
        for _ in 0..3 {
            app.focus_next();
        }
        assert_eq!(
            signup_focused(&mut app).as_deref(),
            Some("Mail"),
            "nested {nested}"
        );
        assert!(app.type_text("ab"));
        assert!(app.press_key(KeyInput::Preedit {
            text: "か".into(),
            cursor: Some((3, 3)),
        }));
        app.panes[0].preedit_owner = app.panes[0].focused;
        // Validation shows an error above the form: the fields' places
        // changed (none has Mail's now, or Name has it), their numbers
        // didn't.
        signup_change(&mut app, |s| s.error = true);
        assert_eq!(
            signup_focused(&mut app).as_deref(),
            Some("Mail"),
            "nested {nested}"
        );
        assert_eq!(app.panes[0].preedit_owner, app.panes[0].focused);
        let App { state, panes, .. } = &mut app;
        panes[0].drop_stale_preedit(state);
        assert_eq!(app.state().mail.buffer().preedit(), Some("か"));
        assert!(app.press_key(KeyInput::Text("漢".into())));
        assert_eq!(app.state().mail.text(), "ab漢");
        assert_eq!(app.state().name.text(), "");
        // And when it goes again.
        signup_change(&mut app, |s| s.error = false);
        assert!(app.type_text("x"));
        assert_eq!(app.state().mail.text(), "ab漢x");
    }
}

#[test]
fn a_field_coming_into_a_toolbar_beside_an_unkeyed_form_leaves_the_focus_on_its_field() {
    for nested in [true, false] {
        let mut app = signup_app(nested);
        for _ in 0..3 {
            app.focus_next();
        }
        assert!(app.type_text("ab"));
        // The Find field registers before the form: Mail's number is
        // Name's now; its place is its own still.
        signup_change(&mut app, |s| s.search = true);
        assert_eq!(
            signup_focused(&mut app).as_deref(),
            Some("Mail"),
            "nested {nested}"
        );
        assert!(app.type_text("c"));
        assert_eq!(app.state().mail.text(), "abc");
        assert_eq!(app.state().name.text(), "");
        assert_eq!(app.state().find.text(), "");
    }
}
