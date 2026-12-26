# Text editing

`text_field` (one line) and `text_area` (several) edit a `TextInput` kept in
the app state (for formatted text, see [rich text editing](rich-text-editing.md)). Its `EditBuffer` handles the caret, the selection, the
clipboard and undo. This page lists the keys and clicks they understand.

<!-- live: textarea -->

```rust
struct Form { name: TextInput, notes: TextInput, names: Vec<String> }
let form = Form {
    name: TextInput::new().max_length(40),
    notes: TextInput::from_text("Read-only notes").read_only(true),
    names: Vec::new(),
};
// in the view:
text_field(cx, &state.name, |s| &mut s.name)
    .placeholder("Your name")
    .on_submit(cx, |s| {
        let name = s.name.take();
        s.names.push(name);
    })
    .on_change(cx, |s| println!("now {:?}", s.name.text()));
text_area(cx, &state.notes, |s| &mut s.notes);
```

- `.placeholder("Search")` on a field (these two, and `password_field`) shows
  a hint, muted, while it's empty and nothing is being composed in it; screen
  readers get it as the field's placeholder: its description on AT-SPI,
  `AXPlaceholderValue` on macOS, `HelpText` in UI Automation,
  `accessibilityHint` on iOS, the hint text on Android (8.0 and later) and
  `aria-placeholder` on the web. A hint longer than the field is clipped.
- `.on_submit(cx, ..)` runs on Enter in a `text_field` (and a
  `password_field`); a `text_area` takes Enter as a new line.
- `.on_change(cx, ..)` runs after each edit that changes the text, with the
  new text already in the state.
- `TextInput::max_length(n)` cuts typing and pasting at `n` characters
  (code points, `char`s), never inside a grapheme cluster: an emoji sequence
  that doesn't wholly fit is left out. `read_only(true)` keeps selecting and copying but refuses edits.
- `text()`, `set_text()`, `clear()` and `take()` read and replace the text;
  `buffer()` and `buffer_mut()` reach the `EditBuffer` (caret, selection,
  direction, undo).

Under [`Theme::native()`](native-theme.md#text-fields), in a window on iOS,
macOS and Windows, these fields are the OS's own text controls
(`UITextField`, `NSTextField`, `EDIT`...): the OS does the typing, the caret,
selection, input methods, edit menu and undo, and each edit reaches the
`TextInput` (within its limits) and the field's handlers as described here.
`Theme::native_text_editing(false)` keeps them Stipple's.

## Keyboard hints

On a phone the field picks the on-screen keyboard. Tell it what the field
takes:

```rust
text_field(cx, &state.code, |s| &mut s.code)
    .placeholder("EAN-13")
    .input_kind(InputKind::Number)      // a number pad
    .enter_action(EnterAction::Done)    // the action key says Done
    .on_submit(cx, |s| lookup(s.code.text()));
text_field(cx, &state.email, |s| &mut s.email)
    .input_kind(InputKind::Email)
    .autofill(Autofill::Email)
    .enter_action(EnterAction::Next);   // Return moves on to the next field
```

- `.input_kind(..)`: `Text` (the default), `Number` (digits: barcodes,
  PINs, postal codes), `Decimal`, `Phone`, `Email`, `Url` or `Search`. Only
  `Text` is capitalized and corrected by default; the other kinds type
  exactly what was pressed. It's a hint, not a filter: a hardware keyboard
  or a paste can still put any text in the field.
- `.autocapitalize(Autocapitalize::Off | Characters | Words | Sentences)`
  and `.autocorrect(false)` override the kind's defaults (a code typed in
  capitals: `Characters` and `autocorrect(false)`). A password never gets
  either, whatever is asked.
- `.enter_action(EnterAction::Done | Go | Next | Search | Send)`: the action
  key's label. Each submits the field (its `on_submit` handlers run, as
  Enter does). `Next` then moves focus to the next field, like Tab, on every
  platform (Enter on a desktop too). In a `text_area` Enter stays a new line,
  and only `Next` takes effect (moving on without one). `Search` is the
  default for `InputKind::Search`.
- `.autofill(..)`: what the field holds, for the system's autofill
  (`Username`, `Password`, `NewPassword`, `OneTimeCode`, `Email`, `Phone`,
  `Name`, `PostalCode`, `StreetAddress`, `Url`): iOS's `textContentType` and
  the web's `autocomplete`.
- On a `password_field` the same hints apply, masked: `.input_kind(Number)`
  makes a PIN pad.

| | Keyboard | Capitals and corrections | Action key | Autofill |
|---|---|---|---|---|
| Android | `EditorInfo.inputType`: `TYPE_CLASS_NUMBER` (with `FLAG_DECIMAL`), `TYPE_CLASS_PHONE`, `TYPE_CLASS_TEXT` with the e-mail or URI variation; the password variations for a password field | `TYPE_TEXT_FLAG_CAP_*`, `AUTO_CORRECT` or `NO_SUGGESTIONS` | `imeOptions`: `IME_ACTION_DONE` (the default), `GO`, `NEXT`, `SEARCH`, `SEND`; a text area `IME_FLAG_NO_ENTER_ACTION` | not passed |
| iOS | `keyboardType`: number pad, decimal pad, phone pad, e-mail, URL, web search; `secureTextEntry` for a password field | `autocapitalizationType`, `autocorrectionType`, `spellCheckingType` | `returnKeyType`: Done, Go, Next, Search, Send (Return by default) | `textContentType` |
| Web | the hidden textarea's `inputmode` (`numeric`, `decimal`, `tel`, `email`, `url`, `search`) | `autocapitalize`, `autocorrect`, `spellcheck` | `enterkeyhint` | `autocomplete` |
| Desktops | ignored: there is no on-screen keyboard | ignored | `Next` moves focus on Enter | ignored |

When focus moves to a field with other hints, the keyboard changes with it
(Android restarts the input connection, iOS reloads the input views).

## The on-screen keyboard

While the on-screen keyboard is up, the App lays the view out in the part
of the window above it, as if the window were that much shorter, and keeps
the focused field in view: each scroll container around it scrolls just far
enough to show the field (or its caret's line, when the field is taller
than the room left). It does so again whenever focus moves, the caret moves
or the keyboard changes size, so a field the user scrolled away stays there
until they type. `Cx::keyboard_inset()` gives the keyboard's height over
the window's bottom in logical pixels (zero while it's hidden, and on
desktops), for a view that wants to change while the user types (hide a tab
bar); `Cx::safe_area()`'s bottom shrinks by it, since the home indicator is
under the keyboard.

- **iOS**: from `UIKeyboardWillChangeFrameNotification` and
  `UIKeyboardWillHideNotification`, the keyboard's end frame converted to the
  view's coordinates (a floating or split iPad keyboard that doesn't reach
  the bottom covers nothing).
- **Android**: the `ime()` window insets (the system window insets before
  Android 11), both edge to edge and not. The app's content no longer shrinks
  for the keyboard in the backend; the App lays the view out above it as on
  iOS. On older Androids that resize the window themselves, the inset is
  zero.
- **Web**: `visualViewport`: what of the canvas lies below the visual
  viewport's bottom (a phone browser shrinks the visual viewport, not the
  layout viewport, for the keyboard).

A raw key hook isn't part of a field: an element of your own can take keys
with `Element::on_key`, and `Element::on_raw_key` sees physical keys (see
[keyboard.md](keyboard.md)).

## Keyboard shortcuts

The keys follow the platform. The Apple column is macOS's, iOS's with a
hardware keyboard, and a browser's on a Mac, iPhone or iPad (see
[web.md](platforms/web.md#shortcuts-on-a-mac)); it follows Cocoa's key
bindings (AppKit's `StandardKeyBinding.dict`).

| Action | Windows and Linux | macOS, iOS, a browser on an Apple host |
|---|---|---|
| Move by character (a grapheme cluster: an emoji sequence or an accented letter is one) / line | Arrow keys | Arrow keys, or Ctrl+F / Ctrl+B and Ctrl+N / Ctrl+P |
| Start / end of line | Home / End | Cmd+Left / Cmd+Right, or Ctrl+A / Ctrl+E |
| Start / end of the text | Ctrl+Home / Ctrl+End | Cmd+Up / Cmd+Down, or Ctrl+Home / Ctrl+End |
| Scroll to the start / end of the text, leaving the caret | — | Home / End (Shift selects to there) |
| Start / end of the paragraph, then the previous / next one's | — | Option+Up / Option+Down |
| Up / down a page (as many lines as the field shows) | PageUp / PageDown | Option+PageUp / Option+PageDown, or Ctrl+V down |
| Scroll a page, leaving the caret | — | PageUp / PageDown |
| Move by word | Ctrl+Left / Ctrl+Right | Option+Left / Option+Right |
| Extend the selection | Shift + any of the above | Shift + any of the above |
| Delete the character before / after the caret | Backspace / Delete | Backspace / Delete, or Ctrl+H / Ctrl+D |
| Delete the word before / after the caret | Ctrl+Backspace / Ctrl+Delete | Option+Backspace / Option+Delete |
| Delete to the line's start / end (at its start or end, the line break) | — | Cmd+Backspace / Ctrl+K |
| Select all | Ctrl+A | Cmd+A |
| Copy / cut / paste | Ctrl+C / Ctrl+X / Ctrl+V | Cmd+C / Cmd+X / Cmd+V (Ctrl+V pages down) |
| Undo | Ctrl+Z | Cmd+Z |
| Redo | Ctrl+Y or Ctrl+Shift+Z | Cmd+Shift+Z |

On Windows and Linux, Ctrl and the other letters are left to the app (a
find, a new document), and Alt+Up and Alt+Down move a line as Up and Down
do. With Ctrl or Cmd (the logo key) held, PageUp and PageDown are the app's
on every host (a tab's switch, say). An element that edits no text (a list,
a slider, a log) takes the text's start and end (and an Apple host's Home
and End) as Home and End, and a paragraph's as Up and Down. Ctrl+F and
Ctrl+B move left and right on screen, as the arrows do, rather than Cocoa's
backward and forward through the text, which differ in right-to-left text.

A paragraph is the text between line breaks: a line of a text area, which
may wrap. Option+Up goes to the start of the caret's paragraph, or, there
already, to the previous one's, as Cocoa's `moveBackward:` then
`moveToBeginningOfParagraph:` do; a selection goes to its own start's
paragraph start. PageDown (on an Apple host Option+PageDown or Ctrl+V,
Cocoa's `pageDown:`; Cmd+V pastes) moves the caret down as many lines as
the field shows (the App measures that, its height over a line's), and
from the last page to the text's end; PageUp (Option+PageUp there) moves
it up so, to the text's start. A text area's lines scroll by as much with
it, so the caret keeps its place on screen, as Windows' edit control,
GTK's text view, a browser's textarea and AppKit's `pageDown:` do; at the
text's end they go no further and the caret goes on down to the end. In
a single-line field, a paragraph and a
page are the whole field: Option+Up and PageUp go to its start,
Option+Down, PageDown and Ctrl+V to its end. Up and Down, and so a page,
move by the text's lines, not by wrapped rows.

On an Apple host PageUp and PageDown alone scroll and leave the caret where
it is, as Cocoa's `scrollPageUp:` and `scrollPageDown:` do: a text area's
own lines move a page, their height less a little so a line stays in view,
and the caret is brought back into view only when it moves. When they
can't move that way (the text fits, or is at its end), the innermost
scroll container around the field that can takes the page (a form around
a field). Shift with them selects a page, as Cocoa's
`pageUpAndModifySelection:` does.

Home and End there scroll to the text's start and end and leave the caret,
as Cocoa's `scrollToBeginningOfDocument:` and `scrollToEndOfDocument:` do
in AppKit's text views (with Option or Cmd too): a text area's lines go to
their top or end, else the container around the field. Shift+Home and
Shift+End select to the text's start and end
(`moveToBeginningOfDocumentAndModifySelection:`), and Ctrl+Home and
Ctrl+End move the caret there. A single-line field moves no caret for
them, as AppKit's doesn't. iOS with a hardware keyboard, and a browser on
an iPhone or iPad, follow the Mac: UIKit's text views don't take Home and
End as the line's ends (users report they move no caret in Notes or
Pages), and since iOS 17 a scroll view takes them to its top and bottom.
Off an Apple host Home and End stay the line's ends.

A text area's text longer than the area scrolls inside it, under its frame:
the wheel or a trackpad over it, a finger, its scroll bar and these keys
scroll it, and the caret is kept in view whenever it moves (its lines
scroll first, just far enough, or after a page key by the page; then the
containers around the area). While the text fits,
the wheel and a finger over the area scroll what is around it.

In an element that edits no text, PageUp and PageDown, with Shift or not,
scroll a page on every host: the scroll container the element is or holds
(a list's rows, a table's, a tree's, a `text_view`'s lines, scrolled
without moving the list's selection), else, when that can't move that way,
the innermost one around it that can (a form around a focused button). The
element gets the key too, as `KeyInput::PageUp` or `PageDown`; one that
pages itself takes the key in `Element::on_raw_key` instead, which keeps it
from the App. A select whose list is open pages the list: PageDown and
PageUp move the highlighted option by as many as the list shows, less one,
to the last or the first, and the form behind it stays. A combo box whose
suggestions show pages them so too, the typed text standing just above
the first suggestion (PageDown from it goes to the page's last row,
PageUp from the first suggestion back to it); Home and End stay the
field's.

An element's own `on_key` handler gets the new ones as
`KeyInput::DocumentStart` and `DocumentEnd` (with Shift,
`SelectDocumentStart` and `SelectDocumentEnd`), `ParagraphStart` and
`ParagraphEnd` (`SelectParagraphStart`, `SelectParagraphEnd`), `PageDown`
and `PageUp` (`SelectPageDown`, `SelectPageUp`), `ScrollPageDown` and
`ScrollPageUp` (an Apple host's PageDown and PageUp in text),
`ScrollToStart` and `ScrollToEnd` (its Home and End in text), and
`DeleteToLineStart` and `DeleteToLineEnd`.

Left and Right move the caret visually, so in right-to-left text Left moves
forward through the text; word movement, Home and End follow the text's logical
order. See [Right-to-left and bidirectional text](bidi.md).

A word is a run of letters and digits (in any script) and underscores; a run of
punctuation counts as a word of its own, and whitespace separates words. Moving
right stops at the end of a word, moving left at its start.

Japanese, Chinese, Thai, Lao, Khmer and Myanmar are written without spaces, and
there a run of letters is a whole clause: finding its words takes a dictionary,
which Stipple doesn't have. A word in Latin letters or in digits inside such
text is a word of its own ("Rust" in "使用Rust编写", "100" in "ราคา100บาท"): that
boundary is UAX #29's, from the [`intl`](https://crates.io/crates/intl) crate
(`src/render/words.rs`). A double-click in a `text_view` and the word a screen
reader asks for (AT-SPI's word boundaries, UIA's `TextUnit_Word`) find the same
words.

## Undo

Typing a run of characters is one undo step, as is a run of Backspace or Delete
presses. Moving the caret, changing the selection, or switching to a different
kind of edit starts a new step. Pasting, cutting, Enter, deleting a word, and
typing over a selection are each a step of their own. Undo puts the selection
back as it was. A new edit after an undo clears the redo history.

Your code can also call `undo()`, `redo()`, `can_undo()` and `can_redo()` on the
buffer (`input.buffer_mut()`), for example from a toolbar button, and `clear_history()` after loading
new text.

## Mouse

- Click to place the caret, drag to select.
- Double-click selects the word under the pointer (or the run of punctuation or
  spaces).
- Triple-click selects the line in a `text_area`, and the whole field in a
  `text_field`.

Clicks count as one double- or triple-click when they land within 4 logical
pixels of each other and less than 500 ms apart. Stipple doesn't read the
system's double-click setting yet.

The app delivers double- and triple-clicks to the focused element as
`KeyInput::SelectWord` and `KeyInput::SelectLine`, so a custom key handler can
handle them too.

## Editing with a finger

On a touch screen (iOS, Android, and touch in a mobile browser) text fields,
text areas and the [rich editor](rich-text-editing.md) behave as the
platform's own fields do. It's all in the shared core, driven by the same
touches on every platform; nothing to turn on.

- **A tap** places the caret when the finger lifts, so a drag that scrolls
  the page doesn't focus the field or move its caret first. A round handle
  appears under the caret; drag it to move the caret.
- **A tap on the caret** (or on its handle) shows the edit menu, and another
  hides it.
- **A double tap**, or **a long press**, selects the word and shows the
  edit menu. In a field a long press does this instead of opening a context
  menu. Keep the finger down after a long press and move it: the selection
  grows from the word, a word's end at a time; lifting brings the menu back.
- **The selection's handles** sit under its two ends, a knob on a stem in
  the theme's `primary` color. Each takes a finger within 24 logical pixels
  of its knob (below the text, which a tap still places the caret in), and
  keeps the finger's offset from the line while it drags, so the finger
  never covers where the end goes; there is no magnifier.
- **The edit menu** offers Cut, Copy, Paste and Select All, as they apply:
  Cut and Copy with a selection (never in a password field), Select All
  unless everything is selected. Picking one does what Ctrl/Cmd+X, C, V and
  A do, through the system clipboard. Select All keeps the menu up; the
  others close it, as does any touch elsewhere.

The handles go away when the text changes (typing hides them), when focus
moves, and on a mouse press.

| | The edit menu |
|---|---|
| iOS 16 and later | the system's, a `UIEditMenuInteraction` on the view. Its items are UIKit's standard `cut:`, `copy:`, `paste:` and `selectAll:` actions, which the view accepts (`canPerformAction:withSender:`) as the menu offers them; the delegate points it at the selection |
| Android 8 and later | the system's floating toolbar: a floating `ActionMode` started on the app's view, its items titled with the system's own (translated) strings |
| The web, older iOS and Android | drawn by Stipple: a row of buttons above the selection (below it when there's no room), menu items to screen readers |

`App::edit_menu()` says what the menu shows, and `App::edit_action(..)`
picks an item, for tests and scripted input; a backend reports a pick from
the system's menu as `Event::EditAction`.

The focused field stays above the on-screen keyboard as described
[above](#the-on-screen-keyboard), its handles with it.

Not done yet: the caret handle doesn't fade out on its own after a while (as
Android's does), dragging a handle past a single-line field's edge doesn't
scroll its text, and the menu offers Paste even when the clipboard is empty.

## The clipboard

Ctrl/Cmd+C, X and V go through an in-process mirror
(`stipple::core::clipboard_text`), which the app syncs with the system
clipboard around each copy and paste, so copying and pasting work inside the
app even where the system clipboard isn't wired up (and headlessly). On X11 the
system answers a paste later when another application owns the clipboard: the
paste then lands when the content arrives (`Event::Clipboard`), if the same
field still has focus.

**The primary selection.** Whatever text is selected in the focused field
becomes the primary selection, and a middle click on editable text puts the
caret there and inserts it, as on Linux desktops. On X11 and Wayland it is the
system's `PRIMARY` selection, shared with other applications; elsewhere the app
keeps it in process (`stipple::core::primary_text`). `App::paste_primary_at`
does the middle click's paste from code and tests.

**Rich content.** `stipple::platform::clipboard::ClipboardContent` holds plain
text, HTML and an image (a `Pixmap`) at once. A handler that isn't a text
field, a terminal say, writes one with `stipple::core::write_clipboard` and
asks for one with `stipple::core::request_clipboard`; the app hands the answer
to the function set with `App::on_clipboard`:

```rust,ignore
use stipple::core::{request_clipboard, write_clipboard};
use stipple::platform::clipboard::{ClipboardContent, ClipboardFormats, ClipboardKind};

// Copy as text and HTML.
write_clipboard(
    ClipboardKind::Clipboard,
    ClipboardContent::from_text("ls -l").html("<pre>ls -l</pre>"),
);
// Middle click in the terminal: paste the primary selection.
request_clipboard(ClipboardKind::Primary, ClipboardFormats::TEXT);

let app = App::new(state, view).on_clipboard(|state, _kind, content| {
    if let Some(text) = content.and_then(|c| c.text) {
        state.pty_write(&text);
    }
});
```

On X11 and Wayland the types are MIME types (`text/plain;charset=utf-8`,
`UTF8_STRING`, `text/html`, `image/png`); on Windows `CF_UNICODETEXT`,
`HTML Format` (`CF_HTML`), `CF_DIBV5` and `PNG`; on macOS `public.utf8-plain-text`,
`public.html` and `public.png`. The web takes text and HTML, iOS and Android
text only. The crate-internal `platform::clipboard::format` has the encoders (`CF_HTML`,
DIB, PNG).

## Selectable text

Labels and paragraphs aren't editable, but `.selectable()` lets the user
select and copy them: a decoded barcode, an address, an error's details.

<!-- live: richtext -->

```rust
paragraph(cx, "4006381333931").selectable();
// On a container: every text inside it.
column(vec![label(cx, "Order 1042"), label(cx, address)]).selectable();
```

- **Mouse.** Drag across the text to select; double-click selects a word and
  triple-click a line (a paragraph's line between line breaks), with the same
  words and timing as a text field. The pointer is an I-beam over it.
- **Keys.** Once the text has a selection (or a click in it), Shift+arrows,
  Shift+Home/End and Shift+Option/Ctrl+arrows extend it, Ctrl/Cmd+A selects
  all of that text, Ctrl/Cmd+C copies, and Escape clears it. A focused text
  field keeps its own keys: clicking selectable text takes the focus away
  from the field, as on the web.
- **Context menu.** A right-click shows Copy and Select All (on the word
  under the pointer, unless it is inside the selection). An element with a
  context menu of its own keeps that one.
- **Touch.** A finger scrolls rather than selects; a long press selects the
  word under it and opens the same menu. There are no drag handles to adjust
  the selection yet: Select All, then Copy, takes the whole text.
- **One selection per window**, inside one element: a press anywhere else in
  the window (not in the menu) clears it, and it is forgotten when the
  element's text changes. It is found again across rebuilds by the element's
  place in the tree, or by its `.key(..)` when it moves.
- **Copying** writes plain text: rich text's images become their
  alternative text (`InlineIcon::alt`). On X11 and Wayland the selection is
  also the primary selection.
- **Screen readers** get the text as before, and the selection as the text's
  selection over AT-SPI (`GetSelection`, `text-selection-changed`). UI
  Automation and NSAccessibility read the text but not the selection yet.

The highlight is the theme's `palette.selection`, drawn under the glyphs.

## Large read-only text: logs

A log, a terminal's scrollback or a build's output is too big for one
selectable paragraph, and a list of selectable labels can't select across
them. `text_view` shows a `TextView` (in the app state) a line at a time on
the virtualized list's engine: only the lines on screen are laid out, so a
10,000-line, megabyte log costs what a screenful does. The `logview` example
follows a live log:

```sh
cargo run --example logview
```

<!-- live: logview -->

```rust
use stipple::prelude::*;
use stipple::widgets::{FindOptions, TextView, TextViewOptions, text_view};

struct App { log: TextView }

fn view(state: &App, cx: &mut Cx<App>) -> Element {
    // Fills the rest of the column; opens at the end and follows it.
    let options = TextViewOptions::default().stick_to_end(true);
    column(vec![heading(cx, "Output"), text_view(cx, &state.log, |s| &mut s.log, options)])
}

// Keep the last 10,000 lines.
let mut log = TextView::new().max_lines(10_000);
// As a process writes it: a chunk continues the open line, `\n` ends one.
log.append_text("Compiling stipple v0.0.9\nwarning: unused ");
log.append_text("variable\n");
log.push_line("Finished");
```

- **Lines** are shown unwrapped in the system's monospaced font
  (`TextViewOptions::font` for another); the view scrolls sideways when one
  is wider than it (see *Long lines* below).
  `max_lines` drops the oldest as new ones come; what's on screen stays put
  while you read, and `dropped()` counts the lines gone.
- **Selection** spans any lines, scrolled out of view or not: drag (past the
  edge to scroll more lines in), double-click a word, triple-click a line,
  Shift+arrows. Ctrl/Cmd+C or the context menu copies it as the lines joined
  by `\n`; Ctrl/Cmd+A selects all, Escape deselects. From code:
  `select(LinePos::new(line, byte), ..)`, `selection()`, `selected_text()`.
  Its ends are always at a character's edge, a character being a grapheme
  cluster as in the text fields: Shift+Left and Shift+Right step over an
  emoji sequence or an accented letter whole, and a drag, a line up or down
  or a `select` that would end inside one ends at its start; a
  double-clicked word includes its last letter's combining marks.
- **Find**: `find(query, FindOptions::default().case_sensitive(false))`
  highlights every match, in the lines appended later too; `find_next` and
  `find_previous` go to the next one (highlighted more) and scroll it into
  view; `matches()` and `current_match()` read them. A match covers whole
  characters: one that would end inside a grapheme cluster (an `e` found in
  an `é` spelled with a combining accent, one person of a family emoji) is
  widened to the cluster, and two in one cluster are one match.
- **Regex find**: with `FindOptions::default().regex(true)` the query is a
  regular expression, matched within each line (case ignored unless
  `case_sensitive(true)`): literals, `.`, classes `[a-z]` and `[^...]`,
  `\d` `\w` `\s` and `\D` `\W` `\S`, anchors `^` `$` (the line's ends), `\b`
  (a word's edge) and `\B` (anywhere else), groups `(...)` / `(?:...)` with `|`, and `*` `+` `?` `{m}` `{m,}` `{m,n}`,
  greedy or lazy (`*?`, `{m,n}?`). Matching is leftmost-first, as in Perl.
  The engine is Stipple's own (`widgets/text_view/regex.rs`): a Pike VM, so
  no backtracking, and a search takes time linear in the line's length times
  the pattern's size whatever the pattern (`(a*)*b`, `(a|aa)+$` stay fast;
  the program is capped at 20,000 instructions, counts at 1,000, nesting at
  200 groups). As with most engines, listing every match of a line can
  rescan the text after a match whose end needed a look further on, so a
  pattern built to do that on a long line costs up to its length squared.
  An invalid pattern finds nothing and `find_error()` says what's wrong and
  where (a `RegexError`); `try_find` returns it as an error.
- **Scrolling**: `stick_to_end` as for `virtual_list`; `scroll_to_line(i,
  ScrollAlign::Center)` and `scroll_to_end()` from any handler; Up/Down
  scroll a line and Home/End to the top and end while the view has the focus.
- **Long lines** scroll sideways: a horizontal wheel or trackpad swipe, a
  vertical wheel with Shift held, Left/Right (four characters) while the
  view has the focus, a sideways finger drag, or the bar along the bottom
  (dragged or paged, beside the vertical one with the corner between them).
  The scroll width is the longest line's (counted in code points at the
  font's advance, exact in a monospaced font, or the lines on screen
  measured when wider), kept from the bottom by its own count of lines per
  length, so a megabyte log costs no measuring. `find_next` and
  `find_previous` scroll the match into view sideways too, as Shift+arrows
  and a drag past the left or right edge do with the selection's end, and
  `scroll_to(LinePos)` does from any handler. With the classic bars, the
  last line scrolls clear of the sideways bar and line ends clear of the
  vertical one. Underneath, the view is a vertical scroll container that
  also scrolls sideways (one container, two offsets, two bars), not two
  nested ones, so each bar stays at the viewport's edge.
- **Screen readers** read it as text named by the lines on screen.

The highlights are rich text backgrounds, which any text can have:
`SpanStyle::new().background(color)` fills behind a run, as tall as its line.

## Input methods

Chinese, Japanese and Korean input methods, dead keys and compose sequences show
their composition at the caret, underlined, until it is committed; the
composition isn't part of the text or the undo history until then. See
[ime.md](ime.md).

When an input method asks for text around the caret to be deleted
(`Ime::DeleteSurrounding`, `KeyInput::DeleteSurrounding`,
`EditBuffer::delete_surrounding`), the field deletes that much before the
selection and that much after it, as one undo step. The selection itself
stays, and stays selected; what the input method commits next replaces it, as
typing does. With nothing selected that is the text around the caret. A
caller that means the caret whatever is selected puts the selection down
first (`Ime::SetSelection` with equal ends), which is what the paths that
edit a range do when the range isn't laid around the selection.

What was asked is deleted, widened to whole code points but, unlike Backspace and
Delete, not to grapheme clusters. That is what each platform's own fields
do, and the input method counts on it: it asked for what it means to
replace (a jamo, the last code point of a sequence) and goes on from the
text it expects.

| Protocol | The request | What is deleted | A selection |
|---|---|---|---|
| Wayland `text-input-v3` `delete_surrounding_text` | bytes "before and after the current cursor index (excluding the selection)" | those bytes (GTK and Qt count them as code points and delete those); a count ending inside a code point takes all of it | stays, counted around: the protocol's words. `commit_string` in the same `done` then replaces it. (GTK's own entry counts from the cursor, into the selection when the cursor is at its end.) |
| Android `deleteSurroundingText` | UTF-16 units before and after the selection, "excluding the selection" | those units, as `TextView` does, except that a surrogate pair the count reaches only half of stays whole (`TextView` would leave half; UTF-8 can't) | stays, moved back by what went before it, as `InputConnection` says |
| Android `deleteSurroundingTextInCodePoints` | code points, the same way | those code points | stays |
| Windows TSF (`ITextStoreACP::SetText`, `InsertTextAtSelection`) | a UTF-16 range | the range; an edit that would begin or end inside a surrogate pair takes the pair | the store works out its edit around the field's caret, so it puts the selection down first and the edit covers what of it changed |
| iOS `replaceRange:withText:` | a UTF-16 range made from the document's own positions | the range; an end inside a surrogate pair moves to the pair's end | the range has to cover it: the text around it is deleted and the new text replaces it; with no new text it is put down first and the whole range deleted |
| Assistive technologies setting a field's text | the whole text | all of it | put down first (focusing a field may select all of it) |

A password field shows a bullet per grapheme cluster, so its bullets are
the caret's stops and a click between two bullets is a caret position.
