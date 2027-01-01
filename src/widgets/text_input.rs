//! Text input: the [`TextInput`] state, and the single-line [`text_field`]
//! and multi-line [`text_area`] that edit it.

use std::cell::RefCell;
use std::rc::Rc;

use crate::core::{Align, Axis, Cx, Element, FocusId, KeyInput};
use crate::geometry::Insets;
use crate::style::Theme;

use super::{EditBuffer, EditKind, field_text};

/// The state of a [`text_field`] or [`text_area`]: an [`EditBuffer`] (the
/// text, caret, selection, undo history and input-method composition), and
/// how the field may be edited. Keep one in your app state per field.
///
/// ```
/// use stipple::core::KeyInput;
/// use stipple::widgets::TextInput;
/// let mut name = TextInput::new().max_length(5);
/// name.apply(&KeyInput::Text("Stipple".into()));
/// assert_eq!(name.text(), "Stipp"); // cut at five characters
/// assert_eq!(name.take(), "Stipp");
/// assert!(name.is_empty());
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextInput {
    buffer: EditBuffer,
    max_length: Option<usize>,
    read_only: bool,
}

impl TextInput {
    /// An empty, editable input with no length limit.
    pub fn new() -> Self {
        Self::default()
    }

    /// An input holding `text`, the caret at its end.
    pub fn from_text(text: impl Into<String>) -> Self {
        Self {
            buffer: EditBuffer::from_text(text),
            ..Self::default()
        }
    }

    /// Accept at most `chars` characters: typing and pasting past it are cut
    /// short. Text already longer than that is left as it is.
    ///
    /// The limit counts code points (`char`s), what a store that limits a
    /// column counts too, but the cut is never inside a grapheme cluster: an
    /// emoji sequence or an accented letter that doesn't wholly fit is left
    /// out. If none of a replacement fits, the selection stays intact,
    /// including when an input method commits its composition.
    pub fn max_length(mut self, chars: usize) -> Self {
        self.max_length = Some(chars);
        self
    }

    /// Make the input read-only (`true`): its text can be selected and copied,
    /// but not changed by the user. [`set_text`](Self::set_text) still works.
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// Whether the user can't change the text.
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Make the input read-only (`true`) or editable.
    pub fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
    }

    /// The text.
    pub fn text(&self) -> &str {
        self.buffer.text()
    }

    /// Whether the text is empty.
    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    /// Replace the text, the caret at its end, and forget the undo history.
    pub fn set_text(&mut self, text: impl Into<String>) {
        let direction = self.buffer.direction();
        self.buffer = EditBuffer::from_text(text);
        self.buffer.set_direction(direction);
    }

    /// Empty the input (forgetting the undo history).
    pub fn clear(&mut self) {
        self.set_text(String::new());
    }

    /// Take the text out, leaving the input empty: what a field's
    /// [`on_submit`](Element::on_submit) handler usually does.
    pub fn take(&mut self) -> String {
        let text = self.buffer.text().to_string();
        self.clear();
        text
    }

    /// The edit buffer: the caret, selection, direction and composition.
    pub fn buffer(&self) -> &EditBuffer {
        &self.buffer
    }

    /// The edit buffer, to move the caret, select, undo, or set the text
    /// direction. Edits made through it skip the length limit and read-only.
    pub fn buffer_mut(&mut self) -> &mut EditBuffer {
        &mut self.buffer
    }

    /// Apply a key as the field does while focused: like
    /// [`EditBuffer::apply`], but within the length limit, and only moving
    /// and copying while read-only. Returns whether the text changed.
    pub fn apply(&mut self, input: &KeyInput) -> bool {
        let revision = self.buffer.revision;
        if self.read_only {
            match input {
                KeyInput::Text(_)
                | KeyInput::Preedit { .. }
                | KeyInput::DeleteSurrounding { .. }
                | KeyInput::Backspace
                | KeyInput::Delete
                | KeyInput::DeleteWordBackward
                | KeyInput::DeleteWordForward
                | KeyInput::DeleteToLineEnd
                | KeyInput::DeleteToLineStart
                | KeyInput::Undo
                | KeyInput::Redo
                | KeyInput::Paste
                | KeyInput::Enter => return false,
                // Cutting copies.
                KeyInput::Cut => self.buffer.apply(&KeyInput::Copy),
                other => self.buffer.apply(other),
            }
            return false;
        }
        match (input, self.max_length) {
            (KeyInput::Text(t), Some(_)) => {
                let fitted = self.fit(t);
                if fitted.is_empty() && !t.is_empty() {
                    self.buffer.clear_preedit();
                } else {
                    self.buffer.commit_text(fitted);
                }
            }
            (KeyInput::Preedit { text, cursor }, Some(_)) => {
                self.buffer.preview_text(text, *cursor);
            }
            (KeyInput::Paste, Some(_)) => self.paste(&crate::core::clipboard_text()),
            (KeyInput::Enter, Some(_)) => {
                if !self.fit("\n").is_empty() {
                    self.buffer.apply(input);
                }
            }
            _ => self.buffer.apply(input),
        }
        self.buffer.revision != revision
    }

    fn apply_line(&mut self, key: &KeyInput) -> bool {
        if !self.read_only && matches!(key, KeyInput::Paste) {
            let revision = self.buffer.revision;
            self.paste(&line_clipboard());
            self.buffer.revision != revision
        } else {
            self.apply(&single_line(key))
        }
    }

    fn paste(&mut self, text: &str) {
        let text = self.fit(text);
        if !text.is_empty() {
            self.buffer.insert_as(text, EditKind::Other);
        }
    }

    /// Type `rest` ahead at the caret (as much as fits in the length limit),
    /// selected so the next key typed replaces it: a combo box's inline
    /// completion. Its own undo step. Returns whether anything was added.
    pub(crate) fn type_ahead(&mut self, rest: &str) -> bool {
        if self.read_only || self.buffer.selection().is_some() {
            return false;
        }
        let rest = self.fit(rest);
        if rest.is_empty() {
            return false;
        }
        let at = self.buffer.caret();
        self.buffer.insert_as(rest, EditKind::Other);
        let end = at + rest.len();
        self.buffer.set_selection(at, end);
        true
    }

    /// As much of `text` as fits in the length limit, in place of the
    /// selection.
    fn fit<'t>(&self, text: &'t str) -> &'t str {
        let Some(max) = self.max_length else {
            return text;
        };
        let b = &self.buffer;
        let selected = b
            .selection()
            .map_or(0, |(s, e)| b.text()[s..e].chars().count());
        let room = max.saturating_sub(b.text().chars().count() - selected);
        // The clusters that wholly fit: a cut inside one would leave half
        // an emoji sequence, or a letter without its accent.
        if text.len() <= room {
            return text;
        }
        let mut end = 0;
        let mut used = 0;
        for cluster in intl::unicode::segment::graphemes(text) {
            used += cluster.chars().count();
            if used > room {
                break;
            }
            end += cluster.len();
        }
        &text[..end]
    }
}

/// What a field runs besides editing: [`Element::on_submit`] and
/// [`Element::on_change`] handlers, attached after the field is built.
pub(crate) struct FieldHooks<S> {
    submit: Handlers<S>,
    change: Handlers<S>,
}

/// A field's handlers of one kind.
type Handlers<S> = RefCell<Vec<Box<dyn FnMut(&mut S)>>>;

impl<S> FieldHooks<S> {
    pub(crate) fn new() -> Rc<Self> {
        Rc::new(Self {
            submit: RefCell::new(Vec::new()),
            change: RefCell::new(Vec::new()),
        })
    }

    /// Run the submit handlers.
    pub(crate) fn submit(&self, state: &mut S) {
        for handler in self.submit.borrow_mut().iter_mut() {
            handler(state);
        }
    }

    /// Whether Enter runs anything (an `on_submit` handler).
    pub(crate) fn submits(&self) -> bool {
        !self.submit.borrow().is_empty()
    }

    /// Run the change handlers.
    pub(crate) fn changed(&self, state: &mut S) {
        for handler in self.change.borrow_mut().iter_mut() {
            handler(state);
        }
    }
}

impl Element {
    /// Run `handler` when Enter is pressed in this field: a [`text_field`],
    /// or a [`password_field`](super::password_field). A [`text_area`]
    /// takes Enter as a new line instead and never submits. On any other
    /// element this does nothing.
    ///
    /// ```
    /// use stipple::prelude::*;
    /// struct Todo { draft: TextInput, items: Vec<String> }
    /// fn view(state: &Todo, cx: &mut Cx<Todo>) -> Element {
    ///     text_field(cx, &state.draft, |s| &mut s.draft)
    ///         .placeholder("What needs doing?")
    ///         .on_submit(cx, |s| {
    ///             let item = s.draft.take();
    ///             s.items.push(item);
    ///         })
    /// }
    /// # let theme = Theme::light();
    /// # let _ = view(&Todo { draft: TextInput::new(), items: vec![] }, &mut Cx::new(&theme));
    /// ```
    pub fn on_submit<S>(self, cx: &mut Cx<'_, S>, handler: impl FnMut(&mut S) + 'static) -> Self {
        if let Some(hooks) = self.focus.and_then(|id| cx.field_hooks(id)) {
            hooks.submit.borrow_mut().push(Box::new(handler));
        }
        self
    }

    /// Run `handler` after the user changes this field's text: a
    /// [`text_field`], [`text_area`],
    /// [`password_field`](super::password_field) or
    /// [`combo_box`](super::combo_box) (typing, or taking a suggestion); or
    /// after the user chooses another option of a [`select`](super::select).
    /// It runs after the change, so the state already holds the new text or
    /// choice. On any other element this does nothing.
    pub fn on_change<S>(self, cx: &mut Cx<'_, S>, handler: impl FnMut(&mut S) + 'static) -> Self {
        if let Some(hooks) = self.focus.and_then(|id| cx.field_hooks(id)) {
            hooks.change.borrow_mut().push(Box::new(handler));
        }
        self
    }
}

impl Element {
    /// The kind of text this field takes, which picks the on-screen keyboard
    /// (a number pad, a phone pad, `@` for an e-mail address) and its
    /// defaults: only plain text is capitalized and corrected. On a
    /// [`text_field`], [`text_area`] or
    /// [`password_field`](super::password_field) (a number one is a PIN pad).
    /// iOS, Android and the web honor it; desktops, with no on-screen
    /// keyboard, ignore it, and the field takes any text everywhere (a hint,
    /// not a filter).
    ///
    /// ```
    /// use stipple::prelude::*;
    /// struct Scan { code: TextInput }
    /// fn view(state: &Scan, cx: &mut Cx<Scan>) -> Element {
    ///     text_field(cx, &state.code, |s| &mut s.code)
    ///         .placeholder("EAN-13")
    ///         .input_kind(InputKind::Number)
    ///         .enter_action(EnterAction::Done)
    ///         .on_submit(cx, |s| println!("{}", s.code.text()))
    /// }
    /// # let theme = Theme::light();
    /// # let _ = view(&Scan { code: TextInput::new() }, &mut Cx::new(&theme));
    /// ```
    pub fn input_kind(mut self, kind: crate::platform::InputKind) -> Self {
        self.input_hints().kind = kind;
        self
    }

    /// Which letters the on-screen keyboard capitalizes on its own. Default:
    /// sentences for [`InputKind::Text`](crate::platform::InputKind::Text),
    /// none for the other kinds and for passwords. iOS, Android and the web.
    pub fn autocapitalize(mut self, mode: crate::platform::Autocapitalize) -> Self {
        self.input_hints().autocapitalize = Some(mode);
        self
    }

    /// Whether the on-screen keyboard corrects words and offers suggestions
    /// (`false` keeps a code or a name exactly as typed). Default: on for
    /// plain text and search terms, off for the other kinds; never on a
    /// password. iOS, Android and the web.
    pub fn autocorrect(mut self, on: bool) -> Self {
        self.input_hints().autocorrect = Some(on);
        self
    }

    /// What the on-screen keyboard's action key says: Done, Go, Next, Search
    /// or Send. Each submits the field (runs its
    /// [`on_submit`](Element::on_submit) handlers), as Enter does;
    /// [`Next`](crate::platform::EnterAction::Next) then moves focus to the
    /// next field, on every platform (Enter on a desktop too). Default: the
    /// platform's own (Done on Android, Return on iOS). A [`text_area`]'s
    /// Enter stays a new line: there only `Next` takes effect, moving focus
    /// on without one.
    pub fn enter_action(mut self, action: crate::platform::EnterAction) -> Self {
        self.input_hints().action = Some(action);
        self
    }

    /// What the field holds, for the system's autofill to offer: a saved
    /// password, a one-time code from a text message, an address. iOS
    /// (`textContentType`) and the web (`autocomplete`).
    pub fn autofill(mut self, content: crate::platform::Autofill) -> Self {
        self.input_hints().autofill = Some(content);
        self
    }

    /// This element's keyboard hints, made on first use.
    pub(crate) fn input_hints(&mut self) -> &mut crate::platform::InputHints {
        self.semantics
            .get_or_insert_with(Default::default)
            .input
            .get_or_insert_with(Default::default)
    }
}

/// Register a field's key handler: `edit` applies a key to the field's state
/// and says whether the text changed; Enter submits instead when `submits`.
pub(crate) fn field_keys<S: 'static>(
    cx: &mut Cx<S>,
    el: Element,
    submits: bool,
    mut edit: impl FnMut(&mut S, &KeyInput) -> bool + 'static,
) -> (Element, FocusId) {
    let hooks = FieldHooks::new();
    let h = hooks.clone();
    let el = el.on_key(cx, move |s, k| {
        if submits && matches!(k, KeyInput::Enter) {
            h.submit(s);
        } else if edit(s, k) {
            h.changed(s);
        }
    });
    let id = el.focus.expect("on_key sets it");
    cx.set_field_hooks(id, hooks);
    (el, id)
}

/// The text leaf of a field for `buffer`: its text with the caret,
/// selection and composition, filling the field (so right-to-left lines can
/// sit at its right edge) and shrinking to it, so text (or a placeholder)
/// longer than the field doesn't widen it; the frame clips what overflows.
fn field_leaf(buffer: &EditBuffer, theme: &Theme) -> Element {
    let shown = buffer.display();
    field_text(shown.text, theme, theme.palette.text)
        .direction(buffer.direction())
        .grow(1.0)
        .shrink(1.0)
        .caret(shown.caret)
        .selection(shown.selection)
        .preedit(shown.preedit)
}

/// The frame around a field's text, clipping it.
fn field_frame(theme: &Theme, leaf: Element) -> Element {
    Element::stack(Axis::Horizontal, vec![leaf])
        .clip()
        .fill(theme.palette.surface)
        .radius(theme.radius)
        .border(theme.palette.border, 1.0)
        .padding(Insets::symmetric(theme.spacing.md, theme.spacing.sm))
}

/// The frame around a text area's lines (their scroll container), which
/// fill it.
fn area_frame(theme: &Theme, lines: Element) -> Element {
    Element::stack(Axis::Vertical, vec![lines])
        .align(Align::Start, Align::Stretch)
        .clip()
        .fill(theme.palette.surface)
        .radius(theme.radius)
        .border(theme.palette.border, 1.0)
        .padding(Insets::symmetric(theme.spacing.md, theme.spacing.sm))
}

/// Wire a click to place the caret (and a drag or shift-click to select) in
/// the field `field` returns.
fn field_pointer<S>(
    cx: &mut Cx<S>,
    el: Element,
    field: impl Fn(&mut S) -> &mut TextInput + Copy + 'static,
) -> Element {
    el.on_text_pos(cx, move |s, index, extend| {
        let b = &mut field(s).buffer;
        let index = b.display_to_text(index);
        if extend {
            b.extend_to(index);
        } else {
            b.place_caret(index);
        }
    })
}

/// A single-line text field editing `input`, the [`TextInput`] that `field`
/// returns from the app state: typing, the caret and selection (by keyboard
/// and pointer), undo and redo, the clipboard, input methods and
/// right-to-left text. Line breaks in pasted or committed text become
/// spaces before the length limit is applied. Enter runs its [`on_submit`](Element::on_submit)
/// handlers, and an edit its [`on_change`](Element::on_change) ones; give it
/// a hint with [`placeholder`](Element::placeholder). Default width 200
/// logical px; override with `.width(..)`.
///
/// `field` is an accessor, `|s| &mut s.name`; the state type comes from `cx`,
/// so it needs no annotation.
///
/// ```
/// use stipple::prelude::*;
/// struct App { name: TextInput }
/// fn view(state: &App, cx: &mut Cx<App>) -> Element {
///     column(vec![
///         label(cx, "Name"),
///         text_field(cx, &state.name, |s| &mut s.name).placeholder("Your name"),
///     ])
/// }
/// # let theme = Theme::light();
/// # let _ = view(&App { name: TextInput::new() }, &mut Cx::new(&theme));
/// ```
pub fn text_field<S: 'static>(
    cx: &mut Cx<S>,
    input: &TextInput,
    field: impl Fn(&mut S) -> &mut TextInput + Copy + 'static,
) -> Element {
    let theme = *cx.theme();
    let el = field_frame(&theme, field_leaf(&input.buffer, &theme))
        .default_width(200.0)
        .native_text_frame(&theme)
        .native_text_state(&theme, &input.buffer, input.read_only, false, false);
    let (el, _) = field_keys(cx, el, true, move |s, k| match k {
        // Single-line: a triple-click selects the whole field.
        KeyInput::SelectLine => {
            field(s).buffer.select_all();
            false
        }
        _ => field(s).apply_line(k),
    });
    field_pointer(cx, el, field)
}

/// Turn each line break into a space, treating CRLF as one. Leave ordinary
/// keystrokes alone, including the tab used for combo box completion.
fn flatten_lines(text: &str) -> Option<String> {
    let first = text.find(['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}'])?;
    let mut line = String::with_capacity(text.len());
    line.push_str(&text[..first]);
    let mut chars = text[first..].chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                chars.next_if_eq(&'\n');
                line.push(' ');
            }
            '\n' | '\u{85}' | '\u{2028}' | '\u{2029}' => line.push(' '),
            other => line.push(other),
        }
    }
    Some(line)
}

fn line_clipboard() -> String {
    let text = crate::core::clipboard_text();
    flatten_lines(&text).unwrap_or(text)
}

pub(super) fn paste_line(buffer: &mut EditBuffer) {
    let text = line_clipboard();
    if !text.is_empty() {
        buffer.insert_as(&text, EditKind::Other);
    }
}

/// Key `k` as a single-line field takes it: its paragraph and its page are
/// the whole field, so a key moving to a paragraph's start or up a page goes
/// to its start and one moving to a paragraph's end or down a page to its
/// end (Cocoa's field editor does the same with Option+Up and Down, Ctrl+V
/// and Option+PageUp and PageDown); the rest as they are.
pub(crate) fn single_line(k: &KeyInput) -> std::borrow::Cow<'_, KeyInput> {
    use std::borrow::Cow;
    Cow::Owned(match k {
        KeyInput::Text(t) => match flatten_lines(t) {
            Some(line) => KeyInput::Text(line),
            None => return Cow::Borrowed(k),
        },
        KeyInput::ParagraphStart | KeyInput::PageUp => KeyInput::DocumentStart,
        KeyInput::ParagraphEnd | KeyInput::PageDown => KeyInput::DocumentEnd,
        KeyInput::SelectParagraphStart | KeyInput::SelectPageUp => KeyInput::SelectDocumentStart,
        KeyInput::SelectParagraphEnd | KeyInput::SelectPageDown => KeyInput::SelectDocumentEnd,
        other => return Cow::Borrowed(other),
    })
}

/// What a [`keyed_text_field`]'s key handler did with a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldKey {
    /// It changed the field's text: the change handlers run.
    Changed,
    /// It took the key without changing the text.
    Kept,
    /// The field submits: the submit handlers run.
    Submit,
}

/// A [`text_field`] whose keys all go to `keys` (which edits the field,
/// see [`TextInput::apply`], or does something else with them): the base
/// of a field with a popup taking Up, Down, Enter and Escape. `hooks` are
/// its submit and change handlers ([`Element::on_change`] adds to them),
/// for the popup to run too.
pub(crate) fn keyed_text_field<S: 'static>(
    cx: &mut Cx<S>,
    input: &TextInput,
    field: impl Fn(&mut S) -> &mut TextInput + Copy + 'static,
    hooks: Rc<FieldHooks<S>>,
    mut keys: impl FnMut(&mut S, &KeyInput) -> FieldKey + 'static,
) -> Element {
    let theme = *cx.theme();
    let el = field_frame(&theme, field_leaf(&input.buffer, &theme))
        .default_width(200.0)
        .native_text_frame(&theme)
        .native_text_state(&theme, &input.buffer, input.read_only, false, false);
    let h = hooks.clone();
    let el = el.on_key(cx, move |s, k| match keys(s, k) {
        FieldKey::Changed => h.changed(s),
        FieldKey::Kept => {}
        FieldKey::Submit => h.submit(s),
    });
    let id = el.focus.expect("on_key sets it");
    cx.set_field_hooks(id, hooks);
    field_pointer(cx, el, field)
}

/// A single-line field's own handling of key `k` on `input`: a triple-click
/// selects all of it, Enter submits, the rest edits, a paragraph and a page
/// being the whole field ([`single_line`]).
pub(crate) fn line_key(input: &mut TextInput, k: &KeyInput) -> FieldKey {
    match k {
        KeyInput::SelectLine => {
            input.buffer.select_all();
            FieldKey::Kept
        }
        KeyInput::Enter => FieldKey::Submit,
        _ if input.apply_line(k) => FieldKey::Changed,
        _ => FieldKey::Kept,
    }
}

/// A multi-line text area editing `input`, the [`TextInput`] that `field`
/// returns: the same editing as [`text_field`], but top-aligned so wrapped
/// and `\n`-separated lines stack from the top. Enter inserts a new line, and
/// Up/Down move between lines. Text longer than the area scrolls inside it:
/// the wheel, a finger, its scroll bar and the page keys scroll it, and the
/// caret is kept in view whenever it moves. Default size 280×120 logical
/// px; override with `.width(..)`/`.height(..)`.
pub fn text_area<S: 'static>(
    cx: &mut Cx<S>,
    input: &TextInput,
    field: impl Fn(&mut S) -> &mut TextInput + Copy + 'static,
) -> Element {
    let theme = *cx.theme();
    // Its own scroll container, inside the frame's padding: the text scrolls
    // under the frame, which stays.
    let lines = Element::stack(Axis::Vertical, vec![field_leaf(&input.buffer, &theme)])
        .scrollable(cx.register_scroll())
        .min_height(0.0);
    let el = area_frame(&theme, lines)
        .default_width(280.0)
        .height(120.0)
        .native_text_frame(&theme)
        .native_text_state(&theme, &input.buffer, input.read_only, false, false);
    let (mut el, _) = field_keys(cx, el, false, move |s, k| field(s).apply(k));
    el.input_hints().multiline = true;
    field_pointer(cx, el, field)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::App;
    use crate::core::LayoutNode;
    use crate::geometry::Size;

    #[derive(Default)]
    struct Todo {
        draft: TextInput,
        items: Vec<String>,
        edits: u32,
    }

    fn app() -> App<Todo> {
        App::new(Todo::default(), |s: &Todo, cx: &mut Cx<Todo>| {
            crate::widgets::column(vec![
                text_field(cx, &s.draft, |s| &mut s.draft)
                    .on_submit(cx, |s| {
                        let item = s.draft.take();
                        s.items.push(item);
                    })
                    .on_change(cx, |s| s.edits += 1),
            ])
        })
        .no_font()
        .logical_size(Size::new(300.0, 100.0))
    }

    #[test]
    fn enter_submits_and_edits_report_changes() {
        let mut app = app();
        app.render_once();
        assert!(app.focus_next());
        app.type_text("milk");
        assert_eq!(app.state().draft.text(), "milk");
        let edits = app.state().edits;
        assert!(edits >= 1, "typing changed the text");
        // A caret move changes nothing.
        app.press_key(KeyInput::Left);
        assert_eq!(app.state().edits, edits);
        app.press_key(KeyInput::Enter);
        assert_eq!(app.state().items, ["milk"]);
        assert_eq!(
            app.state().draft.text(),
            "",
            "a single-line field takes no newline"
        );
    }

    #[derive(Default)]
    struct Form {
        first: TextInput,
        second: TextInput,
        notes: TextInput,
        submitted: u32,
    }

    #[test]
    fn hints_reach_the_focused_field_and_next_moves_on() {
        use crate::platform::{Autocapitalize, Autofill, EnterAction, InputKind};
        let mut app = App::new(Form::default(), |s: &Form, cx: &mut Cx<Form>| {
            crate::widgets::column(vec![
                text_field(cx, &s.first, |s| &mut s.first)
                    .input_kind(InputKind::Email)
                    .autocapitalize(Autocapitalize::Off)
                    .autocorrect(false)
                    .autofill(Autofill::Email)
                    .enter_action(EnterAction::Next)
                    .on_submit(cx, |s| s.submitted += 1),
                text_area(cx, &s.notes, |s| &mut s.notes).enter_action(EnterAction::Next),
                text_field(cx, &s.second, |s| &mut s.second),
            ])
        })
        .no_font()
        .logical_size(Size::new(300.0, 400.0));
        app.render_once();
        assert!(app.focus_next());
        let hints = |app: &App<Form>| {
            let pane = &app.panes[0];
            crate::core::input_hints(pane.tree.as_ref().unwrap(), pane.focused)
        };
        let h = hints(&app).expect("a text field has focus");
        assert_eq!(h.kind, InputKind::Email);
        assert_eq!(h.autocapitalize, Some(Autocapitalize::Off));
        assert_eq!(h.autocorrect, Some(false));
        assert_eq!(h.autofill, Some(Autofill::Email));
        assert!(!h.multiline && !h.secure);
        // Next: Enter submits, then focus moves to the text area.
        app.press_key(KeyInput::Enter);
        assert_eq!(app.state().submitted, 1);
        let h = hints(&app).expect("the text area has focus");
        assert!(h.multiline);
        // There, Next moves on without a new line.
        app.press_key(KeyInput::Enter);
        assert_eq!(app.state().notes.text(), "");
        let h = hints(&app).expect("the last field has focus");
        assert_eq!(h, crate::platform::InputHints::default());
    }

    #[test]
    fn the_keyboard_shrinks_the_layout_and_the_focused_field_scrolls_into_view() {
        let mut app = App::new(Form::default(), |s: &Form, cx: &mut Cx<Form>| {
            let fields = vec![
                crate::widgets::spacer().height(500.0),
                text_field(cx, &s.first, |s| &mut s.first),
                crate::widgets::spacer().height(40.0),
            ];
            crate::widgets::column(vec![crate::widgets::scroll(cx).children(fields)])
        })
        .no_font()
        .logical_size(Size::new(300.0, 400.0));
        app.render_once();
        fn field(n: &LayoutNode) -> Option<&LayoutNode> {
            if n.focus.is_some() {
                return Some(n);
            }
            n.children.iter().find_map(field)
        }
        let bounds = |app: &App<Form>| field(app.panes[0].tree.as_ref().unwrap()).unwrap().bounds;
        assert!(bounds(&app).min_y() > 400.0, "below the window to start");
        // Focusing it scrolls it into view.
        assert!(app.focus_next());
        app.render_once();
        let b = bounds(&app);
        assert!(b.max_y() <= 400.0 && b.min_y() >= 0.0, "{b:?}");
        // The keyboard covers the bottom 250: the view is laid out in the 150
        // above it, and the field scrolled up into that.
        app.set_keyboard_inset(250.0);
        app.render_once();
        let b = bounds(&app);
        assert!(b.max_y() <= 150.0 && b.min_y() >= 0.0, "{b:?}");
        let root = app.panes[0].tree.as_ref().unwrap();
        assert_eq!(root.bounds.height(), 150.0);
        // Scrolled away by the user, it stays away until the caret moves.
        let id = *app.panes[0].scroll_offsets.keys().next().unwrap();
        app.panes[0].scroll_offsets.insert(id, 0.0);
        app.panes[0].dirty = true;
        app.render_once();
        assert!(bounds(&app).min_y() > 150.0);
        app.type_text("x");
        app.render_once();
        let b = bounds(&app);
        assert!(b.max_y() <= 150.0, "typing brings it back: {b:?}");
    }

    #[test]
    fn a_rejected_cluster_keeps_the_selection_and_undo_history() {
        for key in [KeyInput::Text("🇯🇵".into()), KeyInput::Paste] {
            crate::core::set_clipboard_text("🇯🇵");
            let mut t = TextInput::from_text("A").max_length(1);
            t.apply(&KeyInput::SelectAll);
            assert!(!t.apply(&key));
            assert_eq!(t.text(), "A");
            assert_eq!(t.buffer().selection(), Some((0, 1)));
            assert!(!t.buffer().can_undo());
        }
    }

    #[test]
    fn a_limited_field_replaces_a_selection_only_on_a_successful_commit() {
        let mut t = TextInput::from_text("aBc").max_length(3);
        t.buffer_mut().set_selection(2, 1);
        let compose = KeyInput::Preedit {
            text: "に".into(),
            cursor: None,
        };
        assert!(!t.apply(&compose));
        assert_eq!(t.buffer().display().text, "aにc");
        assert_eq!(t.buffer().display_to_text(4), 2);
        assert_eq!(t.buffer().display_to_text(5), 3);
        assert!(!t.apply(&KeyInput::Text("🇯🇵".into())));
        assert_eq!(t.buffer().preedit(), None);
        assert_eq!(t.text(), "aBc");
        assert_eq!(t.buffer().selection(), Some((1, 2)));
        assert!(!t.buffer().can_undo());
        t.apply(&compose);
        assert!(t.apply(&KeyInput::Text("日".into())));
        assert_eq!(t.text(), "a日c");
        assert!(t.apply(&KeyInput::Undo));
        assert_eq!(t.text(), "aBc");
        assert!(!t.buffer().can_undo());
    }

    #[test]
    fn only_single_line_fields_flatten_breaks_before_checking_length() {
        let mut app = App::new(
            TextInput::new().max_length(12),
            |s: &TextInput, cx: &mut Cx<TextInput>| text_field(cx, s, |s| s),
        )
        .no_font();
        app.render_once();
        assert!(app.focus_next());
        let clipboard = "first\r\nsecond\nthird";
        crate::core::set_clipboard_text(clipboard);
        app.press_key(KeyInput::Paste);
        assert_eq!(app.state().text(), "first second");
        assert_eq!(crate::core::clipboard_text(), clipboard);
        app.press_key(KeyInput::Undo);
        assert!(app.state().is_empty());
        app.press_key(KeyInput::Text("a\rb\nc\u{2028}d\u{2029}e".into()));
        assert_eq!(app.state().text(), "a b c d e");
        app.press_key(KeyInput::Paste);
        assert_eq!(app.state().text(), "a b c d efir");
        app.press_key(KeyInput::Undo);
        assert_eq!(app.state().text(), "a b c d e");

        let mut area = App::new(TextInput::new(), |s: &TextInput, cx: &mut Cx<TextInput>| {
            text_area(cx, s, |s| s)
        })
        .no_font();
        area.render_once();
        assert!(area.focus_next());
        area.press_key(KeyInput::Paste);
        assert_eq!(area.state().text(), clipboard);
        let mut locked = TextInput::from_text("hi").read_only(true);
        assert!(!locked.apply_line(&KeyInput::Paste));
        assert_eq!(locked.text(), "hi");
    }

    #[test]
    fn max_length_never_cuts_a_cluster() {
        // A family of three is five code points.
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
        let mut t = TextInput::new().max_length(6);
        t.apply(&KeyInput::Text(format!("ab{family}")));
        assert_eq!(t.text(), "ab", "the family doesn't fit whole: none of it");
        t.apply(&KeyInput::Backspace);
        t.apply(&KeyInput::Text(format!("{family}e\u{301}")));
        assert_eq!(
            t.text(),
            format!("a{family}"),
            "it fits; the é after it doesn't"
        );
        // Word motion takes an accented last letter with its word.
        let mut t = TextInput::from_text("un cafe\u{301}");
        t.apply(&KeyInput::WordLeft);
        assert_eq!(t.buffer().caret(), 3);
        t.apply(&KeyInput::WordRight);
        assert_eq!(t.buffer().caret(), t.text().len());
        assert_eq!(t.buffer().word_range_at(4), (3, t.text().len()));
    }

    #[test]
    fn max_length_cuts_typing_and_pasting() {
        let mut t = TextInput::new().max_length(4);
        t.apply(&KeyInput::Text("ab".into()));
        t.apply(&KeyInput::Text("cdef".into()));
        assert_eq!(t.text(), "abcd");
        assert!(
            !t.apply(&KeyInput::Text("x".into())),
            "full: nothing changes"
        );
        // Typing over a selection makes room.
        t.apply(&KeyInput::SelectAll);
        t.apply(&KeyInput::Text("éèêëz".into()));
        assert_eq!(t.text(), "éèêë", "counts characters, not bytes");
        crate::core::set_clipboard_text("123456");
        t.apply(&KeyInput::SelectAll);
        t.apply(&KeyInput::Paste);
        assert_eq!(t.text(), "1234");
    }

    #[test]
    fn read_only_selects_and_copies_but_never_edits() {
        let mut t = TextInput::from_text("fixed").read_only(true);
        for k in [
            KeyInput::Text("x".into()),
            KeyInput::Backspace,
            KeyInput::Paste,
            KeyInput::Enter,
        ] {
            assert!(!t.apply(&k));
        }
        t.apply(&KeyInput::SelectAll);
        t.apply(&KeyInput::Cut);
        assert_eq!(t.text(), "fixed", "cutting only copies");
        assert_eq!(crate::core::clipboard_text(), "fixed");
        assert_eq!(t.buffer().selection(), Some((0, 5)));
    }

    #[test]
    fn a_long_placeholder_is_clipped_to_the_field() {
        let mut app = App::new(Todo::default(), |s: &Todo, cx: &mut Cx<Todo>| {
            crate::widgets::column(vec![
                text_field(cx, &s.draft, |s| &mut s.draft)
                    .placeholder("A hint far longer than the field could ever show in one line"),
            ])
            .align(Align::Start, Align::Start)
        })
        .logical_size(Size::new(600.0, 100.0));
        if let Some(font) = crate::render::Font::system_default() {
            app = app.font(font);
        }
        app.render_once();
        fn field(n: &LayoutNode) -> Option<&LayoutNode> {
            if n.focus.is_some() {
                return Some(n);
            }
            n.children.iter().find_map(field)
        }
        let tree = app.panes[0].tree.as_ref().unwrap();
        let f = field(tree).unwrap();
        assert_eq!(f.bounds.size.width, 200.0, "keeps its width");
        assert!(f.clip, "and clips the hint");
    }

    #[derive(Default)]
    struct Keys {
        field: TextInput,
        area: TextInput,
        level: f64,
    }

    /// A field, a text area and a slider (which edits no text), Tab
    /// focusing each in turn.
    fn keys_app() -> App<Keys> {
        App::new(Keys::default(), |s: &Keys, cx: &mut Cx<Keys>| {
            crate::widgets::column(vec![
                text_field(cx, &s.field, |s| &mut s.field),
                text_area(cx, &s.area, |s| &mut s.area),
                crate::widgets::slider(cx, s.level, |s, v| s.level = v),
            ])
        })
        .no_font()
        .logical_size(Size::new(300.0, 400.0))
    }

    /// The system's font, for a test whose text has to take room: a text
    /// area's lines that overflow it and scroll. With no font, text is laid
    /// out at no size ([`App::no_font`]), so no lines ever overflow. `None`,
    /// and the test is skipped, when there is none.
    fn font() -> Option<crate::render::Font> {
        let f = crate::render::Font::system_default();
        if f.is_none() {
            eprintln!("skipping: no system font");
        }
        f
    }

    /// [`keys_app`] drawing its text in `font`, so the text area's lines
    /// take room (see [`font`]).
    fn keys_app_in(font: &crate::render::Font) -> App<Keys> {
        keys_app().font(font.clone())
    }

    /// In a field on an Apple host (macOS, iOS, a browser on a Mac or an
    /// iPad), Control and a letter is Cocoa's binding, and Cmd+A selects
    /// all; elsewhere Ctrl+A selects all and Ctrl+E, H, K edit nothing.
    #[test]
    fn a_fields_control_letters_follow_the_host() {
        use crate::platform::{KeyCode, Modifiers};
        let ctrl = Modifiers::CTRL;
        let key = |app: &mut App<Keys>, c, m| app.press_key_code(KeyCode::Char(c), m);
        crate::platform::with_apple_keys(true, || {
            let mut app = keys_app();
            app.render_once();
            assert!(app.focus_next());
            app.type_text("bc");
            // Ctrl+A to the line's start, Ctrl+E to its end.
            assert!(key(&mut app, 'a', ctrl));
            app.type_text("a");
            assert!(key(&mut app, 'e', ctrl));
            app.type_text("d");
            assert_eq!(app.state().field.text(), "abcd");
            // Ctrl+B back over d, Ctrl+H deletes c, Ctrl+D deletes d.
            key(&mut app, 'b', ctrl);
            key(&mut app, 'h', ctrl);
            assert_eq!(app.state().field.text(), "abd");
            key(&mut app, 'd', ctrl);
            assert_eq!(app.state().field.text(), "ab");
            // Ctrl+B, Ctrl+K deletes to the end; Ctrl+F at the end stays.
            key(&mut app, 'b', ctrl);
            key(&mut app, 'k', ctrl);
            assert_eq!(app.state().field.text(), "a");
            key(&mut app, 'f', ctrl);
            app.type_text("b");
            assert_eq!(app.state().field.text(), "ab");
            // Ctrl+Shift+A selects to the start, which typing replaces.
            key(&mut app, 'A', ctrl | Modifiers::SHIFT);
            app.type_text("x");
            assert_eq!(app.state().field.text(), "x");
            // Cmd+A selects all.
            key(&mut app, 'a', Modifiers::META);
            app.type_text("y");
            assert_eq!(app.state().field.text(), "y");
        });
        crate::platform::with_apple_keys(false, || {
            let mut app = keys_app();
            app.render_once();
            assert!(app.focus_next());
            app.type_text("bc");
            // Ctrl+A selects all, which typing replaces.
            assert!(key(&mut app, 'a', ctrl));
            app.type_text("a");
            assert_eq!(app.state().field.text(), "a");
            // Ctrl+E, H and K edit nothing here (they're often the app's).
            for c in ['e', 'h', 'k', 'd', 'b'] {
                assert!(!key(&mut app, c, ctrl), "Ctrl+{c}");
            }
            app.type_text("b");
            assert_eq!(app.state().field.text(), "ab");
        });
    }

    /// The text's start and end in a text area: Cmd+Up and Cmd+Down on an
    /// Apple host, Ctrl+Home and Ctrl+End everywhere, with Shift selecting.
    /// An element that edits no text (a slider) takes them as Home and End.
    #[test]
    fn the_texts_ends_in_a_text_area_and_home_and_end_elsewhere() {
        use crate::platform::{KeyCode, Modifiers};
        let (ctrl, cmd, shift) = (Modifiers::CTRL, Modifiers::META, Modifiers::SHIFT);
        let arrows = [(KeyCode::ArrowUp, cmd), (KeyCode::ArrowDown, cmd)];
        let home_end = [(KeyCode::Home, ctrl), (KeyCode::End, ctrl)];
        for (apple, [start, end]) in [(true, arrows), (true, home_end), (false, home_end)] {
            crate::platform::with_apple_keys(apple, || {
                let mut app = keys_app();
                app.render_once();
                app.focus_next();
                app.focus_next();
                app.type_text("ab");
                app.press_key(KeyInput::Enter);
                app.type_text("cd");
                let text = |app: &App<Keys>| app.state().area.text().to_string();
                assert!(app.press_key_code(start.0, start.1));
                app.type_text("X");
                assert_eq!(text(&app), "Xab\ncd", "{start:?}");
                assert!(app.press_key_code(end.0, end.1));
                app.type_text("Y");
                assert_eq!(text(&app), "Xab\ncdY", "{end:?}");
                // With Shift: back to the start, selected; typing replaces.
                app.press_key_code(KeyCode::ArrowLeft, Modifiers::NONE);
                assert!(app.press_key_code(start.0, start.1 | shift));
                app.type_text("Z");
                assert_eq!(text(&app), "ZY");
                // A slider: to its ends.
                app.focus_next();
                assert!(app.press_key_code(end.0, end.1));
                assert_eq!(app.state().level, 1.0, "{end:?} on a slider");
                assert!(app.press_key_code(start.0, start.1));
                assert_eq!(app.state().level, 0.0, "{start:?} on a slider");
            });
        }
    }

    /// Ctrl+K and Cmd+Backspace on an Apple host, in a text area: to the
    /// line's end or start, and at the line's end or start, the line break.
    #[test]
    fn deleting_to_a_lines_ends_joins_lines_at_them() {
        use crate::platform::{KeyCode, Modifiers};
        crate::platform::with_apple_keys(true, || {
            let mut app = keys_app();
            app.render_once();
            app.focus_next();
            app.focus_next();
            app.type_text("ab");
            app.press_key(KeyInput::Enter);
            app.type_text("cd");
            let text = |app: &App<Keys>| app.state().area.text().to_string();
            let ctrl_k =
                |app: &mut App<Keys>| app.press_key_code(KeyCode::Char('k'), Modifiers::CTRL);
            // At "a|b": Ctrl+K deletes b, then joins "cd" to the line.
            app.press_key_code(KeyCode::ArrowUp, Modifiers::META);
            app.press_key_code(KeyCode::ArrowRight, Modifiers::NONE);
            assert!(ctrl_k(&mut app));
            assert_eq!(text(&app), "a\ncd");
            assert!(ctrl_k(&mut app));
            assert_eq!(text(&app), "acd");
            // Cmd+Backspace at "ac|d" deletes "ac"; again at the start of
            // the second line, the line break before it.
            app.press_key_code(KeyCode::ArrowRight, Modifiers::NONE);
            assert!(app.press_key_code(KeyCode::Backspace, Modifiers::META));
            assert_eq!(text(&app), "d");
            app.press_key_code(KeyCode::ArrowUp, Modifiers::META);
            app.type_text("x");
            app.press_key(KeyInput::Enter);
            assert_eq!(text(&app), "x\nd");
            assert!(app.press_key_code(KeyCode::Backspace, Modifiers::META));
            assert_eq!(text(&app), "xd");
            // One undo step each.
            app.press_key_code(KeyCode::Char('z'), Modifiers::META);
            assert_eq!(text(&app), "x\nd");
        });
        // Off Apple hosts Cmd+Backspace is a Backspace (the logo key).
        crate::platform::with_apple_keys(false, || {
            let mut app = keys_app();
            app.render_once();
            app.focus_next();
            app.focus_next();
            app.type_text("ab");
            assert!(app.press_key_code(KeyCode::Backspace, Modifiers::META));
            assert_eq!(app.state().area.text(), "a");
        });
    }

    /// A read-only field moves to the text's ends but deletes nothing.
    #[test]
    fn a_read_only_field_deletes_nothing_to_a_lines_ends() {
        let mut t = TextInput::from_text("ab\ncd");
        t.set_read_only(true);
        assert!(!t.apply(&KeyInput::DeleteToLineStart));
        t.apply(&KeyInput::DocumentStart);
        assert!(!t.apply(&KeyInput::DeleteToLineEnd));
        assert_eq!((t.text(), t.buffer().caret()), ("ab\ncd", 0));
        t.apply(&KeyInput::SelectDocumentEnd);
        assert_eq!(t.buffer().selection(), Some((0, 5)));
    }

    /// By paragraph, in "one two", "three" and "four five": to the
    /// paragraph's start or end, then the previous one's or the next one's,
    /// staying at the text's ends; with Shift, the selection grows so; a
    /// selection moved without Shift goes to its own paragraph's edge.
    #[test]
    fn the_caret_moves_by_paragraph() {
        let mut t = TextInput::from_text("one two\nthree\nfour five");
        let caret = |t: &TextInput| t.buffer().caret();
        // From "four fi|ve" up: 14, 8, 0, and 0 again.
        t.apply(&KeyInput::Left);
        t.apply(&KeyInput::Left);
        for want in [14, 8, 0, 0] {
            t.apply(&KeyInput::ParagraphStart);
            assert_eq!(caret(&t), want);
        }
        // Down: "one two"'s end, "three"'s, "four five"'s, and there again.
        for want in [7, 13, 23, 23] {
            t.apply(&KeyInput::ParagraphEnd);
            assert_eq!(caret(&t), want);
        }
        // With Shift, from the end: back over "four five", then "three".
        t.apply(&KeyInput::SelectParagraphStart);
        assert_eq!(t.buffer().selection(), Some((14, 23)));
        t.apply(&KeyInput::SelectParagraphStart);
        assert_eq!(t.buffer().selection(), Some((8, 23)));
        // Without Shift, from that selection: its start's paragraph start
        // (it is already there: no further), then its end's paragraph end.
        t.apply(&KeyInput::ParagraphStart);
        assert_eq!((caret(&t), t.buffer().selection()), (8, None));
        t.apply(&KeyInput::SelectParagraphEnd);
        assert_eq!(t.buffer().selection(), Some((8, 13)));
        t.apply(&KeyInput::SelectParagraphEnd);
        assert_eq!(t.buffer().selection(), Some((8, 23)));
        t.apply(&KeyInput::ParagraphEnd);
        assert_eq!((caret(&t), t.buffer().selection()), (23, None));
        // A read-only field moves the same.
        t.set_read_only(true);
        assert!(!t.apply(&KeyInput::ParagraphStart));
        assert_eq!(caret(&t), 14);
    }

    /// A page down moves as many lines as the App measured the field
    /// showing (one when nothing measured it), to the text's end from the
    /// last line; with Shift, it selects.
    #[test]
    fn a_page_down_moves_the_lines_a_page_shows() {
        let text: Vec<String> = (0..10).map(|i| format!("l{i}")).collect();
        let mut t = TextInput::from_text(text.join("\n"));
        t.apply(&KeyInput::DocumentStart);
        crate::core::keys::with_page_lines(4, || t.apply(&KeyInput::PageDown));
        assert_eq!(t.buffer().caret(), 12, "line 4");
        crate::core::keys::with_page_lines(4, || t.apply(&KeyInput::SelectPageDown));
        assert_eq!(t.buffer().selection(), Some((12, 24)));
        // Unmeasured: a line.
        t.apply(&KeyInput::PageDown);
        assert_eq!((t.buffer().caret(), t.buffer().selection()), (27, None));
        // Past the last line: the text's end.
        crate::core::keys::with_page_lines(4, || t.apply(&KeyInput::PageDown));
        assert_eq!(t.buffer().caret(), t.text().len());
    }

    /// A page up moves as many lines as the App measured the field showing
    /// (one when nothing measured it), to the text's start from the first
    /// line; with Shift, it selects, from where the caret was.
    #[test]
    fn a_page_up_moves_the_lines_a_page_shows() {
        let text: Vec<String> = (0..10).map(|i| format!("l{i}")).collect();
        let mut t = TextInput::from_text(text.join("\n"));
        // From "l9|" (line 9, its end: byte 29).
        crate::core::keys::with_page_lines(4, || t.apply(&KeyInput::PageUp));
        assert_eq!(t.buffer().caret(), 17, "line 5, the same column");
        crate::core::keys::with_page_lines(4, || t.apply(&KeyInput::SelectPageUp));
        assert_eq!(t.buffer().selection(), Some((5, 17)));
        // Unmeasured: a line, and the selection goes.
        t.apply(&KeyInput::PageUp);
        assert_eq!((t.buffer().caret(), t.buffer().selection()), (2, None));
        // Above the first line: the text's start.
        crate::core::keys::with_page_lines(4, || t.apply(&KeyInput::PageUp));
        assert_eq!(t.buffer().caret(), 0);
        // A single-line field takes a page as the whole field.
        assert_eq!(*single_line(&KeyInput::PageUp), KeyInput::DocumentStart);
        assert_eq!(
            *single_line(&KeyInput::SelectPageUp),
            KeyInput::SelectDocumentStart
        );
        assert_eq!(*single_line(&KeyInput::PageDown), KeyInput::DocumentEnd);
    }

    /// The physical PageDown and PageUp, in a text area of 60 lines: off an
    /// Apple host they move the caret as many lines as the area shows, page
    /// after page, Shift selecting; on one, alone they leave the caret (they
    /// scroll), Option with them moves it and Shift selects. In a field,
    /// PageUp goes to its start and PageDown to its end.
    #[test]
    fn page_keys_move_the_caret_a_page_in_a_text_area() {
        use crate::platform::{KeyCode, Modifiers};
        let (up, down) = (KeyCode::PageUp, KeyCode::PageDown);
        let shift = Modifiers::SHIFT;
        for apple in [false, true] {
            crate::platform::with_apple_keys(apple, || {
                // On an Apple host Option moves the caret; elsewhere the
                // keys alone do.
                let moving = if apple {
                    Modifiers::ALT
                } else {
                    Modifiers::NONE
                };
                let mut app = keys_app();
                app.render_once();
                // The field: to its start, then its end.
                app.focus_next();
                app.type_text("bc");
                assert!(app.press_key_code(up, moving));
                app.type_text("a");
                assert!(app.press_key_code(down, moving));
                app.type_text("d");
                assert_eq!(app.state().field.text(), "abcd", "Apple {apple}");
                // The area: 60 lines of three characters ("l07"), so line k
                // starts at 4k.
                app.focus_next();
                let text: Vec<String> = (0..60).map(|i| format!("l{i:02}")).collect();
                app.state_mut().area.set_text(text.join("\n"));
                app.render_once();
                app.press_key_code(KeyCode::Home, Modifiers::CTRL);
                let lines = app.panes[0].page_lines(&app.theme, None);
                assert!((3..=10).contains(&lines), "a page: {lines} lines");
                let caret = |app: &App<Keys>| app.state().area.buffer().caret();
                assert!(app.press_key_code(down, moving));
                assert_eq!(caret(&app), 4 * lines, "a page down");
                assert!(app.press_key_code(down, moving));
                assert_eq!(caret(&app), 8 * lines, "another");
                assert!(app.press_key_code(up, moving));
                assert_eq!(caret(&app), 4 * lines, "a page up");
                // Shift selects a page, down then back up past where it
                // started.
                assert!(app.press_key_code(down, moving | shift));
                assert_eq!(
                    app.state().area.buffer().selection(),
                    Some((4 * lines, 8 * lines))
                );
                app.press_key_code(up, moving | shift);
                app.press_key_code(up, moving | shift);
                assert_eq!(app.state().area.buffer().selection(), Some((0, 4 * lines)));
                // Alone on an Apple host, the keys leave the caret.
                app.press_key_code(KeyCode::ArrowDown, Modifiers::NONE);
                let at = caret(&app);
                app.press_key_code(down, Modifiers::NONE);
                app.press_key_code(down, Modifiers::NONE);
                if apple {
                    assert_eq!(caret(&app), at, "PageDown scrolls on an Apple host");
                } else {
                    assert_eq!(caret(&app), at + 8 * lines);
                }
            });
        }
    }

    /// A text area in a 200 px scroll container, above 600 px of more: on
    /// an Apple host PageDown and PageUp scroll the container a page (180
    /// px) and leave the caret, which no build then brings back into view;
    /// elsewhere they move the caret, which in one line goes to the text's
    /// ends, and scroll nothing.
    #[test]
    fn an_apple_hosts_page_keys_scroll_around_a_text_area() {
        use crate::platform::{KeyCode, Modifiers};
        let none = Modifiers::NONE;
        let app = || {
            App::new(Keys::default(), |s: &Keys, cx: &mut Cx<Keys>| {
                crate::widgets::scroll(cx).height(200.0).children(vec![
                    text_area(cx, &s.area, |s| &mut s.area),
                    crate::widgets::spacer().height(600.0),
                ])
            })
            .no_font()
            .logical_size(Size::new(300.0, 200.0))
        };
        let offset = |app: &App<Keys>| app.panes[0].scroll_offsets.values().sum::<f64>();
        crate::platform::with_apple_keys(true, || {
            let mut app = app();
            app.render_once();
            assert!(app.focus_next());
            app.type_text("ab");
            app.render_once();
            assert!(app.press_key_code(KeyCode::PageDown, none));
            assert_eq!(offset(&app), 180.0);
            app.render_once();
            assert!(app.press_key_code(KeyCode::PageDown, none));
            assert_eq!(offset(&app), 360.0);
            app.render_once();
            assert!(app.press_key_code(KeyCode::PageUp, none));
            app.render_once();
            assert_eq!(offset(&app), 180.0, "a build doesn't bring the caret back");
            assert_eq!(app.state().area.buffer().caret(), 2);
            // Typing brings the area back into view.
            app.type_text("c");
            app.render_once();
            assert_eq!(offset(&app), 0.0);
        });
        crate::platform::with_apple_keys(false, || {
            let mut app = app();
            app.render_once();
            assert!(app.focus_next());
            app.type_text("ab");
            app.press_key_code(KeyCode::PageUp, none);
            assert_eq!(app.state().area.buffer().caret(), 0);
            app.press_key_code(KeyCode::PageDown, none);
            assert_eq!(app.state().area.buffer().caret(), 2);
            app.render_once();
            assert_eq!(offset(&app), 0.0);
        });
    }

    /// The focused text area's own lines: their scroll container's offset
    /// and height.
    fn own_lines<S: 'static>(app: &App<S>) -> (f64, f64) {
        let pane = &app.panes[0];
        let tree = pane.tree.as_ref().expect("built");
        let lines = crate::core::find_focus(tree, pane.focused.expect("focused"))
            .and_then(crate::core::held_scroll)
            .expect("a text area scrolls its lines");
        let id = lines.scroll.expect("a scroll container");
        let offset = pane.scroll_offsets.get(&id).copied().unwrap_or(0.0);
        (offset, lines.bounds.height())
    }

    /// The offset of the first scroll container in the window's tree: a
    /// form around the text area.
    fn form_offset<S: 'static>(app: &App<S>) -> f64 {
        fn first(n: &LayoutNode) -> Option<crate::core::ScrollId> {
            n.scroll.or_else(|| n.children.iter().find_map(first))
        }
        let pane = &app.panes[0];
        let id = pane.tree.as_ref().and_then(first).expect("a form");
        pane.scroll_offsets.get(&id).copied().unwrap_or(0.0)
    }

    /// Whether the focused text area's caret shows in its lines (placed in
    /// the app's font, as the App places it).
    fn caret_shown<S: 'static>(app: &App<S>) -> bool {
        let pane = &app.panes[0];
        let tree = pane.tree.as_ref().expect("built");
        let (caret, _, _) =
            crate::core::focused_caret(tree, pane.focused, app.font.get()).expect("a caret");
        let shown = crate::core::find_focus(tree, pane.focused.expect("focused"))
            .and_then(crate::core::held_scroll)
            .expect("its lines")
            .bounds;
        caret.min_y() >= shown.min_y() - 0.5 && caret.max_y() <= shown.max_y() + 0.5
    }

    /// How far below the top of the focused text area's own lines its caret
    /// shows (placed in the app's font).
    fn caret_in_lines<S: 'static>(app: &App<S>) -> f64 {
        let pane = &app.panes[0];
        let tree = pane.tree.as_ref().expect("built");
        let (caret, _, _) =
            crate::core::focused_caret(tree, pane.focused, app.font.get()).expect("a caret");
        let shown = crate::core::find_focus(tree, pane.focused.expect("focused"))
            .and_then(crate::core::held_scroll)
            .expect("its lines")
            .bounds;
        caret.min_y() - shown.min_y()
    }

    /// 60 lines of three characters ("l07"), so line k starts at 4k.
    fn sixty_lines() -> String {
        let text: Vec<String> = (0..60).map(|i| format!("l{i:02}")).collect();
        text.join("\n")
    }

    /// On an Apple host PageDown and PageUp in a text area of 60 lines
    /// scroll its own lines a page (their height less a little) and leave
    /// the caret, which no build then brings back into view; typing does.
    /// Elsewhere they move the caret a page, and its line scrolls into
    /// view inside the area. (In a font: with none the lines take no room.)
    #[test]
    fn page_keys_scroll_a_text_areas_own_lines() {
        use crate::platform::{KeyCode, Modifiers};
        let Some(font) = font() else { return };
        let none = Modifiers::NONE;
        crate::platform::with_apple_keys(true, || {
            let mut app = keys_app_in(&font);
            app.render_once();
            app.focus_next();
            app.focus_next();
            app.state_mut().area.set_text(sixty_lines());
            app.render_once();
            assert!(own_lines(&app).0 > 0.0, "the caret, at the end, in view");
            app.press_key_code(KeyCode::ArrowUp, Modifiers::META);
            app.render_once();
            let (top, viewport) = own_lines(&app);
            assert_eq!(top, 0.0);
            let page = crate::core::scroll_bar::page(viewport);
            assert!(app.press_key_code(KeyCode::PageDown, none));
            app.render_once();
            assert_eq!(own_lines(&app).0, page);
            assert!(app.press_key_code(KeyCode::PageDown, none));
            app.render_once();
            assert_eq!(own_lines(&app).0, 2.0 * page);
            assert_eq!(app.state().area.buffer().caret(), 0, "the caret stays");
            assert!(app.press_key_code(KeyCode::PageUp, none));
            app.render_once();
            assert_eq!(own_lines(&app).0, page, "a build doesn't bring it back");
            app.type_text("x");
            app.render_once();
            assert_eq!(own_lines(&app).0, 0.0, "typing does");
            // A page: as many lines as the area's lines show.
            let line = viewport / app.panes[0].page_lines(&app.theme, app.font.get()) as f64;
            assert!(line > 5.0 && line < 40.0, "{line}");
        });
        crate::platform::with_apple_keys(false, || {
            let mut app = keys_app_in(&font);
            app.render_once();
            app.focus_next();
            app.focus_next();
            app.state_mut().area.set_text(sixty_lines());
            app.render_once();
            app.press_key_code(KeyCode::Home, Modifiers::CTRL);
            app.render_once();
            assert_eq!(own_lines(&app).0, 0.0);
            let lines = app.panes[0].page_lines(&app.theme, app.font.get());
            assert!(app.press_key_code(KeyCode::PageDown, none));
            assert_eq!(app.state().area.buffer().caret(), 4 * lines);
            app.render_once();
            assert!(own_lines(&app).0 > 0.0, "the caret's line scrolled in");
            assert!(caret_shown(&app));
        });
    }

    /// A page key that moves a text area's caret (PageDown and PageUp off
    /// an Apple host, Option with them on one, Shift selecting) scrolls its
    /// lines by as much, so the caret keeps its place on screen, as
    /// Windows' edit control, GTK's text view, a browser's textarea and
    /// AppKit's `pageDown:` do. At the text's end the lines go no further,
    /// and the caret goes on to the end, in view. (In a font: with none the
    /// lines take no room.)
    #[test]
    fn a_page_key_scrolls_a_text_areas_lines_with_its_caret() {
        use crate::platform::{KeyCode, Modifiers};
        let Some(font) = font() else { return };
        for apple in [false, true] {
            // The key that moves the caret a page on the host.
            let moves = if apple {
                Modifiers::ALT
            } else {
                Modifiers::NONE
            };
            crate::platform::with_apple_keys(apple, || {
                let mut app = keys_app_in(&font);
                app.render_once();
                app.focus_next();
                app.focus_next();
                app.state_mut().area.set_text(sixty_lines());
                app.render_once();
                // To the top (the lines scroll there with the caret, from
                // the end), then two lines down, which shows already.
                app.press_key(KeyInput::DocumentStart);
                app.render_once();
                app.press_key(KeyInput::Down);
                app.press_key(KeyInput::Down);
                app.render_once();
                assert_eq!(own_lines(&app).0, 0.0);
                let place = caret_in_lines(&app);
                assert!(place > 0.0, "two lines down: {place}");
                let kept = |app: &App<Keys>| (caret_in_lines(app) - place).abs() < 0.5;
                let lines = app.panes[0].page_lines(&app.theme, app.font.get());
                assert!(app.press_key_code(KeyCode::PageDown, moves));
                app.render_once();
                assert_eq!(app.state().area.buffer().caret(), 4 * (2 + lines));
                let page = own_lines(&app).0;
                assert!(page > 0.0, "Apple {apple}");
                assert!(kept(&app), "{} for {place}", caret_in_lines(&app));
                assert!(app.press_key_code(KeyCode::PageDown, moves));
                app.render_once();
                assert_eq!(app.state().area.buffer().caret(), 4 * (2 + 2 * lines));
                assert!((own_lines(&app).0 - 2.0 * page).abs() < 0.5);
                assert!(kept(&app));
                assert!(app.press_key_code(KeyCode::PageUp, moves));
                app.render_once();
                assert_eq!(app.state().area.buffer().caret(), 4 * (2 + lines));
                assert!((own_lines(&app).0 - page).abs() < 0.5);
                assert!(kept(&app));
                // Shift selects a page, the lines scrolling the same.
                assert!(app.press_key_code(KeyCode::PageDown, moves | Modifiers::SHIFT));
                app.render_once();
                assert_eq!(app.state().area.buffer().caret(), 4 * (2 + 2 * lines));
                assert!(app.state().area.buffer().selection().is_some());
                assert!((own_lines(&app).0 - 2.0 * page).abs() < 0.5);
                assert!(kept(&app));
                // To the end: the lines stop at theirs, the caret goes on.
                for _ in 0..20 {
                    app.press_key_code(KeyCode::PageDown, moves | Modifiers::SHIFT);
                    app.render_once();
                }
                assert_eq!(app.state().area.buffer().caret(), sixty_lines().len());
                let (end, viewport) = own_lines(&app);
                assert!(end > 2.0 * page);
                assert!(caret_shown(&app));
                assert!(caret_in_lines(&app) <= viewport);
            });
        }
    }

    /// A text area of 60 lines in a 200 px form above 600 px of more, on an
    /// Apple host: PageDown scrolls the area's own lines page after page,
    /// the form staying, and once they are at their end, the form (a page
    /// of its 200 px less a little: 180). The wheel over the area scrolls
    /// its lines; over a short one, whose lines fit, the form. (In a font:
    /// with none the lines take no room.)
    #[test]
    fn a_text_areas_lines_scroll_before_the_form_around_it() {
        use crate::platform::{KeyCode, Modifiers};
        let Some(font) = font() else { return };
        let none = Modifiers::NONE;
        let app = || {
            App::new(Keys::default(), |s: &Keys, cx: &mut Cx<Keys>| {
                crate::widgets::scroll(cx).height(200.0).children(vec![
                    text_area(cx, &s.area, |s| &mut s.area),
                    crate::widgets::spacer().height(600.0),
                ])
            })
            .font(font.clone())
            .logical_size(Size::new(300.0, 200.0))
        };
        crate::platform::with_apple_keys(true, || {
            let mut app = app();
            app.render_once();
            assert!(app.focus_next());
            app.state_mut().area.set_text(sixty_lines());
            app.render_once();
            app.press_key_code(KeyCode::ArrowUp, Modifiers::META);
            app.render_once();
            assert_eq!((own_lines(&app).0, form_offset(&app)), (0.0, 0.0));
            let mut last = 0.0;
            for _ in 0..40 {
                assert!(app.press_key_code(KeyCode::PageDown, none));
                app.render_once();
                let own = own_lines(&app).0;
                if own == last {
                    break;
                }
                assert_eq!(form_offset(&app), 0.0, "the area's lines first");
                last = own;
            }
            assert!(last > 0.0);
            assert_eq!(form_offset(&app), 180.0, "then the form");
            assert_eq!(app.state().area.buffer().caret(), 0);
        });
        // The wheel.
        let mut app = app();
        app.render_once();
        assert!(app.focus_next());
        app.state_mut().area.set_text(sixty_lines());
        app.press_key(KeyInput::DocumentStart);
        app.render_once();
        let at = {
            let pane = &app.panes[0];
            let tree = pane.tree.as_ref().unwrap();
            crate::core::find_focus(tree, pane.focused.unwrap())
                .unwrap()
                .bounds
                .center()
        };
        app.hover_at(at);
        assert!(app.scroll_by(30.0));
        assert_eq!((own_lines(&app).0, form_offset(&app)), (30.0, 0.0));
        app.state_mut().area.set_text("ab");
        app.render_once();
        app.render_once();
        assert_eq!(own_lines(&app).0, 0.0, "short: nothing to scroll");
        app.hover_at(at);
        assert!(app.scroll_by(30.0));
        assert_eq!(form_offset(&app), 30.0, "the form scrolls under it");
    }

    /// Home and End on an Apple host, as AppKit's text views take them: in
    /// a text area of 60 lines they scroll its lines to their top and end
    /// and leave the caret, which typing brings back into view; with Shift
    /// they select to the text's start and end. In a field they move no
    /// caret either. On a slider (which edits no text) they are Home and
    /// End. Elsewhere they move the caret to the line's start and end. (In
    /// a font: with none the area's lines take no room.)
    #[test]
    fn home_and_end_scroll_a_text_area_on_an_apple_host() {
        use crate::platform::{KeyCode, Modifiers};
        let Some(font) = font() else { return };
        let (none, shift) = (Modifiers::NONE, Modifiers::SHIFT);
        let (home, end) = (KeyCode::Home, KeyCode::End);
        crate::platform::with_apple_keys(true, || {
            let mut app = keys_app_in(&font);
            app.render_once();
            // The field: no caret moves.
            app.focus_next();
            app.type_text("abc");
            app.press_key_code(home, none);
            app.type_text("d");
            assert_eq!(app.state().field.text(), "abcd");
            // Shift+Home selects to its start.
            assert!(app.press_key_code(home, shift));
            app.type_text("x");
            assert_eq!(app.state().field.text(), "x");
            // The area.
            app.focus_next();
            app.state_mut().area.set_text(sixty_lines());
            app.render_once();
            app.press_key_code(KeyCode::ArrowUp, Modifiers::META);
            app.render_once();
            app.press_key(KeyInput::Down);
            app.render_once();
            assert_eq!(own_lines(&app).0, 0.0);
            let caret = |app: &App<Keys>| app.state().area.buffer().caret();
            assert_eq!(caret(&app), 4);
            assert!(app.press_key_code(end, none));
            app.render_once();
            let (bottom, _) = own_lines(&app);
            assert!(bottom > 0.0, "scrolled to the end");
            assert!(app.press_key_code(end, none));
            app.render_once();
            assert_eq!(own_lines(&app).0, bottom, "already there");
            assert_eq!(caret(&app), 4, "the caret stays");
            assert!(app.press_key_code(home, none));
            app.render_once();
            assert_eq!(own_lines(&app).0, 0.0);
            app.press_key_code(end, none);
            app.render_once();
            assert!(!caret_shown(&app));
            app.type_text("x");
            app.render_once();
            assert!(caret_shown(&app), "typing brings the caret back");
            // Shift+End selects to the text's end; Shift+Home from there to
            // its start.
            assert!(app.press_key_code(end, shift));
            let len = app.state().area.text().len();
            assert_eq!(app.state().area.buffer().selection(), Some((5, len)));
            app.press_key_code(KeyCode::ArrowLeft, none);
            assert!(app.press_key_code(home, shift));
            assert_eq!(app.state().area.buffer().selection(), Some((0, 5)));
            // The slider: Home and End.
            app.focus_next();
            assert!(app.press_key_code(end, none));
            assert_eq!(app.state().level, 1.0);
            assert!(app.press_key_code(home, none));
            assert_eq!(app.state().level, 0.0);
        });
        crate::platform::with_apple_keys(false, || {
            let mut app = keys_app();
            app.render_once();
            app.focus_next();
            app.focus_next();
            app.type_text("ab");
            app.press_key(KeyInput::Enter);
            app.type_text("cd");
            assert!(app.press_key_code(home, none));
            app.type_text("X");
            assert!(app.press_key_code(end, none));
            app.type_text("Y");
            assert_eq!(app.state().area.text(), "ab\nXcdY");
            assert!(app.press_key_code(home, shift));
            app.type_text("Z");
            assert_eq!(app.state().area.text(), "ab\nZ");
        });
    }

    /// On an Apple host, End in a text area whose text fits scrolls the
    /// form around it to its end (its 600 px and more, less the 200 shown),
    /// and Home back to its top; the caret stays.
    #[test]
    fn home_and_end_scroll_the_form_around_a_short_text_area() {
        use crate::platform::{KeyCode, Modifiers};
        let none = Modifiers::NONE;
        crate::platform::with_apple_keys(true, || {
            let mut app = App::new(Keys::default(), |s: &Keys, cx: &mut Cx<Keys>| {
                crate::widgets::scroll(cx).height(200.0).children(vec![
                    text_area(cx, &s.area, |s| &mut s.area),
                    crate::widgets::spacer().height(600.0),
                ])
            })
            .no_font()
            .logical_size(Size::new(300.0, 200.0));
            app.render_once();
            assert!(app.focus_next());
            app.type_text("ab");
            app.render_once();
            assert!(app.press_key_code(KeyCode::End, none));
            app.render_once();
            let area = app.panes[0]
                .tree
                .as_ref()
                .and_then(|t| crate::core::find_focus(t, app.panes[0].focused.unwrap()))
                .map(|n| n.bounds.height())
                .unwrap();
            assert_eq!(form_offset(&app), area + 600.0 - 200.0, "the form's end");
            assert_eq!(app.state().area.buffer().caret(), 2);
            assert!(app.press_key_code(KeyCode::Home, none));
            app.render_once();
            assert_eq!(form_offset(&app), 0.0);
        });
    }

    /// Option+Up and Option+Down on an Apple host, in a text area of three
    /// paragraphs: by paragraph, Shift selecting; in a field, its ends; on
    /// a slider (which edits no text), Up and Down. Elsewhere Alt+Up and
    /// Alt+Down move a line, as Up and Down do.
    #[test]
    fn option_arrows_move_by_paragraph_in_a_text_area() {
        use crate::platform::{KeyCode, Modifiers};
        let (alt, shift) = (Modifiers::ALT, Modifiers::SHIFT);
        let (up, down) = (KeyCode::ArrowUp, KeyCode::ArrowDown);
        crate::platform::with_apple_keys(true, || {
            let mut app = keys_app();
            app.render_once();
            // The field: Option+Up to its start, Option+Down to its end.
            app.focus_next();
            app.type_text("bc");
            assert!(app.press_key_code(up, alt));
            app.type_text("a");
            assert!(app.press_key_code(down, alt));
            app.type_text("d");
            assert_eq!(app.state().field.text(), "abcd");
            // The area: "one two", "three", "four five".
            app.focus_next();
            app.type_text("one two");
            app.press_key(KeyInput::Enter);
            app.type_text("three");
            app.press_key(KeyInput::Enter);
            app.type_text("four five");
            let caret = |app: &App<Keys>| app.state().area.buffer().caret();
            app.press_key(KeyInput::Left);
            app.press_key(KeyInput::Left);
            for want in [14, 8, 0] {
                assert!(app.press_key_code(up, alt));
                assert_eq!(caret(&app), want, "Option+Up");
            }
            for want in [7, 13, 23] {
                assert!(app.press_key_code(down, alt));
                assert_eq!(caret(&app), want, "Option+Down");
            }
            // Shift+Option+Up twice selects "three" and "four five", which
            // typing replaces.
            app.press_key_code(up, alt | shift);
            app.press_key_code(up, alt | shift);
            app.type_text("X");
            assert_eq!(app.state().area.text(), "one two\nX");
            // From the start, Shift+Option+Down selects "one two".
            app.press_key_code(up, Modifiers::META);
            app.press_key_code(down, alt | shift);
            app.type_text("Y");
            assert_eq!(app.state().area.text(), "Y\nX");
            // The slider: Option+Up is Up.
            app.focus_next();
            assert!(app.press_key_code(up, alt));
            assert!((app.state().level - 0.05).abs() < 1e-9);
        });
        crate::platform::with_apple_keys(false, || {
            let mut app = keys_app();
            app.render_once();
            app.focus_next();
            app.focus_next();
            app.type_text("ab");
            app.press_key(KeyInput::Enter);
            app.type_text("cd");
            assert!(app.press_key_code(up, alt));
            app.type_text("Z");
            assert_eq!(app.state().area.text(), "abZ\ncd");
        });
    }

    /// Ctrl+V on an Apple host (Cocoa's page down), in a text area of 60
    /// lines: down as many lines as the area shows, page after page, to
    /// the text's end; Ctrl+Shift+V selects a page. In a field, to its
    /// end. Elsewhere Ctrl+V pastes.
    #[test]
    fn ctrl_v_pages_down_on_apple_hosts() {
        use crate::platform::{KeyCode, Modifiers};
        let ctrl = Modifiers::CTRL;
        let v = KeyCode::Char('v');
        crate::platform::with_apple_keys(true, || {
            let mut app = keys_app();
            app.render_once();
            // The field: from its start to its end, then selecting it all.
            app.focus_next();
            app.type_text("abc");
            app.press_key_code(KeyCode::Char('a'), ctrl);
            assert!(app.press_key_code(v, ctrl));
            app.type_text("d");
            assert_eq!(app.state().field.text(), "abcd");
            app.press_key_code(KeyCode::Char('a'), ctrl);
            assert!(app.press_key_code(KeyCode::Char('V'), ctrl | Modifiers::SHIFT));
            app.type_text("x");
            assert_eq!(app.state().field.text(), "x");
            // The area: 60 lines of three characters ("l07"), so line k
            // starts at 4k.
            app.focus_next();
            let text: Vec<String> = (0..60).map(|i| format!("l{i:02}")).collect();
            app.state_mut().area.set_text(text.join("\n"));
            app.render_once();
            app.press_key_code(KeyCode::ArrowUp, Modifiers::META);
            // A page is as many lines as the 120 px area shows.
            let lines = app.panes[0].page_lines(&app.theme, None);
            assert!(
                (3..=10).contains(&lines),
                "a page of the area: {lines} lines"
            );
            let caret = |app: &App<Keys>| app.state().area.buffer().caret();
            assert!(app.press_key_code(v, ctrl));
            assert_eq!(caret(&app), 4 * lines, "a page down");
            assert!(app.press_key_code(v, ctrl));
            assert_eq!(caret(&app), 8 * lines, "another");
            assert!(app.press_key_code(KeyCode::Char('V'), ctrl | Modifiers::SHIFT));
            assert_eq!(
                app.state().area.buffer().selection(),
                Some((8 * lines, 12 * lines)),
                "a page selected"
            );
            for _ in 0..25 {
                app.press_key_code(v, ctrl);
            }
            assert_eq!(caret(&app), app.state().area.text().len(), "the end");
            assert_eq!(app.state().area.buffer().selection(), None);
        });
        crate::platform::with_apple_keys(false, || {
            let mut app = keys_app();
            app.render_once();
            app.focus_next();
            crate::core::set_clipboard_text("pasted");
            assert!(app.press_key_code(v, ctrl));
            assert_eq!(app.state().field.text(), "pasted");
        });
    }

    #[test]
    fn themed_scopes_swap_the_theme_widgets_read() {
        let light = Theme::light();
        let mut cx = Cx::<()>::new(&light);
        let dark = Theme::dark();
        let fill = |el: &Element| el.decoration.fill;
        let inner = cx.themed(dark, |cx| crate::widgets::divider(cx));
        let outer = crate::widgets::divider(&cx);
        assert_eq!(fill(&inner), Some(dark.palette.border));
        assert_eq!(fill(&outer), Some(light.palette.border));
        assert_eq!(*cx.theme(), light, "back after the scope");
    }
}
