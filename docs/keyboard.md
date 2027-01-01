# The keyboard: raw keys, Tab, repeat and Option as Meta

Most widgets take the keyboard through `Element::on_key`: they get
`KeyInput`s, which the App has already mapped from keys (`Backspace`,
`SelectLeft`, `Copy`, typed `Text`). Keys with no mapping are dropped, Tab
moves focus, and Escape and the menu keys are the toolkit's.

<!-- live: rawkeys -->

An element that needs **every** key, such as a terminal, a game or a key-binding
editor, adds `Element::on_raw_key`.

```rust
let terminal = column(rows)
    .on_raw_key(cx, |term, ev: &KeyEvent| {
        if !ev.is_press() {
            return Handled::No;
        }
        match term.encode(ev) {
            Some(bytes) => {
                term.pty.write(&bytes);
                Handled::Yes
            }
            None => Handled::No, // let the toolkit have it
        }
    })
    // IME commits and dead-key text arrive here.
    .on_key(cx, |term, input: &KeyInput| term.input(input))
    .captures_tab(true)
    .ime_cursor_area(cursor_cell)
    .option_as_meta(OptionAsMeta::Left);
```

## `KeyEvent`

The handler gets each press, including repeats, and each release as a
`KeyEvent`. It follows the W3C split between `code` and `key`:

| Field | What it is |
|---|---|
| `state` | `Pressed` or `Released`. |
| `logical` | The key under the current layout. It is either a named key (`Enter`, `F5`, `PageUp`, `Shift`, `Control`, `Alt`, `Meta`, `AltGraph`, `CapsLock`…) or `Char(c)`. `c` is the character with Shift applied as held, but without Ctrl, Alt or AltGr: `Char('a')`, `Char('A')` with Shift, and `Char('1')` for keypad 1 with Num Lock on. With Num Lock off the keypad's keys are the navigation keys they are marked with (`End` for keypad 1, `PageUp` for 9, `Clear` for 5; see [The keypad](#the-keypad)). This is the identity `Event::Key` and `Shortcut`s use. |
| `physical` | The key's position, whatever the layout. It is a USB HID usage, and `.name()` gives the W3C `code` (`"KeyA"`, `"Numpad1"`, `"ShiftRight"`). On AZERTY, the key with `physical.name() == Some("KeyA")` types `q`. |
| `location` | `Standard`, `Left` or `Right` (modifiers), or `Numpad`. Keypad keys can be told apart from the main block, which DECKPAM application keypad mode needs. |
| `modifiers` | Shift, Ctrl, Alt and the logo key, as elsewhere. |
| `sides` | Which physical modifier keys are held, left and right apart (`sides.left_alt()`, `sides.right_ctrl()`…). |
| `repeat` | `true` for a press the OS (or, on Wayland, Stipple) generated because the key is held. |
| `text` | What the key types with the modifiers held, as a text field would get it: Shift, AltGr and, on macOS, Option applied, but not Ctrl or Cmd. It is `None` for named keys and releases, and never a control character. A terminal maps Ctrl itself from `logical`. |
| `text_ignoring_modifiers` | What the key types with only Shift applied (AppKit's `charactersIgnoringModifiers`). On macOS, Option+B gives `text` `"∫"` and this `"b"`: "Option as Meta" sends `ESC b`. |
| `scancode` | The platform's own code, for logging: the X11 or xkb keycode, the Windows scan code (`0xe0`-prefixed when extended), the macOS virtual key code, the Android key code. |

## Who gets a key first

For a key press in a window, in this order:

1. **The OS.** It may keep keys for itself: Alt+Tab, the Windows key, and
   global shortcuts. On macOS, the native menu bar matches its key
   equivalents.
2. **The input method and dead keys.** When the focused element takes IME
   input (a text field, or an element with `ime_input`), the IME sees the key
   first and may keep it, for example to compose `にほん`. Stipple's Compose
   state on X11 and Wayland also keeps the keys of a dead-key or Compose
   sequence. Text that comes out of either arrives through `on_key` as
   `KeyInput::Preedit` and `KeyInput::Text`, not as raw keys.
3. **Menus.** An open menu, or a menu bar focused from the keyboard, takes
   every key. A key that matches a menu bar `Shortcut` runs its command. So
   Cmd+T can still open a tab in a terminal.
4. **An in-app drag.** Escape cancels it.
5. **The focused element's `on_raw_key`.** Returning `Handled::Yes` ends the
   key here: no `Event::Key` or `Event::Text` follows for it, so it is never
   mapped, never moves focus and never types.
6. **The toolkit**, for keys the raw handler returned `Handled::No` for, or
   when there is no raw handler:
   - Tab moves focus, unless the element captures Tab; Shift+Tab moves it
     back. Buttons and the other controls a tap activates are in the Tab
     order too, and Enter or Space presses the focused one (see
     [accessibility.md](accessibility.md#keyboard-focus)).
   - F10, Alt+letter and the context-menu key open the menus.
   - Editing keys go to `on_key` as `KeyInput`s.
   - Typed characters go to `on_key` as `KeyInput::Text`.

Releases go to the raw handler too, after an open menu. Alt pressed and
released on its own focuses the in-window menu bar, unless the raw handler
used the press.

A viewport that holds input focus (see `Element::viewport`) gets keys through
its `ViewportEvent::Key` sink instead. Raw key handlers don't run then.

## Responding to focus changes

Use `on_focus` to start editing and `on_blur` to commit or validate a field
when the user leaves it. A change runs the old field's blur handler before
the new field's focus handler. Deactivating the window also fires blur.
Reactivating it fires focus on the control that kept keyboard focus.

```rust
use stipple::prelude::*;

struct Form { address: TextInput, editing: bool }

fn view(s: &Form, cx: &mut Cx<Form>) -> Element {
    text_field(cx, &s.address, |s| &mut s.address)
        .on_focus(cx, |s| s.editing = true)
        .on_blur(cx, |s| s.editing = false)
}
```

Attach these handlers after creating a focusable control. Give fields in
reorderable lists stable keys so that moving the same field preserves focus.

## Keeping Tab

`Element::captures_tab(true)` keeps Tab and Shift+Tab with the element.
Focus doesn't move. The raw handler gets the keys first. If it doesn't
handle Tab, `on_key` gets `KeyInput::Text("\t")`; an unhandled Shift+Tab does
nothing.

A raw handler that returns `Handled::Yes` for Tab keeps it even without
`captures_tab`. `captures_tab` makes sure focus stays even when the handler
passes Tab on, and it gives Tab to elements that only have `on_key`.

## Input methods for custom elements

Text fields switch the IME on when they take focus. For any other element,
`Element::ime_input(true)` does the same. `Element::ime_cursor_area(rect)`
also places the IME's candidate window: `rect` is relative to the element's
top-left, so a terminal passes its cursor cell. Without it, the window goes
by the element's whole box.

The composition arrives at the element's `on_key` handler. It comes as
`KeyInput::Preedit { text, cursor }`, which the element draws at its cursor,
and committed text comes as `KeyInput::Text`. If focus moves away
mid-composition, the element gets an empty preedit. This works on every
platform with an IME: `text-input-v3` on Wayland, XIM on X11, IMM32 on
Windows, `NSTextInputClient` on macOS, and the hidden textarea on the web. A
viewport element (`Element::viewport(id).ime_input(true)`) gets the IME while
it holds input focus. See [ime.md](ime.md).

With the IME on, keys it doesn't use still arrive raw: Ctrl combinations,
arrows, and on X11 every key an XIM server sends back. On macOS, so does a key
that types its text with no composition under way: the raw press comes first,
with its `text`, and the commit follows only if the handler passes the key on.
Keys the IME composes with arrive as preedits and commits instead.

## Option as Meta (macOS)

`Element::option_as_meta(OptionAsMeta::Left)` makes the left Option key a Meta
key while the element has focus. `Right` and `Both` work the same way. With
such an Option key held:

- the keyboard layout doesn't compose, so `KeyEvent::text` is `"b"` for
  Option+B, not `"∫"`;
- the key skips the input method.

The other Option key still composes, which suits users who type `@` or `€`
with right Option. Elsewhere Alt doesn't compose, so this setting has no
effect there. `KeyEvent::text_ignoring_modifiers` and `KeyEvent::sides` let
an app make the same choice itself.

## Key repeat

| Platform | Repeat comes from | `repeat` flag |
|---|---|---|
| X11 | The X server. Stipple turns on XKB's *detectable* auto-repeat (`XkbPerClientFlags`), so a held key sends presses with no fake release between them. | A press of a key already down. Without XKB, a press with the timestamp of the release just before it. |
| Wayland | Stipple. The compositor sends `wl_keyboard.repeat_info` (rate and delay), and the event loop repeats the last key pressed while it is held. The repeat runs on the same deadline as the loop's timers, so it doesn't busy-wait. A rate of 0 turns repeat off. Releasing the key, pressing another one or focus leaving the window (`wl_keyboard.leave`) stops it. Modifiers don't repeat and don't stop it. | Set on the repeats. Each repeat also sends the key's `Key`/`Text`, so a held Backspace or letter repeats in a text field. |
| Windows | The OS: `WM_KEYDOWN`. | `lParam` bit 30. |
| macOS | The OS: `keyDown:`. | `isARepeat`. |
| Web | The browser. | `KeyboardEvent.repeat`. |
| Android | The OS. | `getRepeatCount() > 0`. |
| iOS | UIKit, through `insertText:`. | Always `false`; `pressesBegan:` doesn't say. |

## Per platform

- **X11.** The physical key is the keycode minus 8 (the evdev code, under
  every XKB keymap). The text comes from the core keyboard mapping, at the
  level Shift, Caps Lock, Num Lock and AltGr select, and the key's
  `Event::Key` or `Event::Text` from the same level. Sides are tracked from
  the modifier keys' own events. A Stipple client that initializes XKB also
  selects `XkbNewKeyboardNotify` and `XkbMapNotify` events to keep refreshing
  its keymap. `STIPPLE_X11_NO_XKB_REPEAT=1` leaves XKB off.
- **Wayland.** The physical key is the evdev code, when the compositor's
  keymap uses xkb's evdev keycodes, as a real keyboard's does. A virtual
  keyboard such as `wtype`'s numbers its own keycodes in the order it first
  types the keys, so there the physical key is unidentified
  (`PhysicalKey::UNIDENTIFIED`) rather than wrong. Stipple reads the
  keymap's text itself (no libxkbcommon): every level of every group of a
  key, the type each group names, the key types (`xkb_types`), and which
  real modifiers the virtual ones stand for, as the compat section's
  interprets bind them through the `modifier_map` (when it binds them to
  none, Num Lock is Mod2, Alt Mod1, the logo key Mod4 and AltGr
  (`ISO_Level3_Shift`) Mod5; Level 5 is wherever `ISO_Level5_Shift` is).
  The group `wl_keyboard.modifiers` reports picks the layout: with
  `us,ru` switched to Russian, Q types `й`. A key with fewer groups goes
  around its own, unless it clamps or redirects the group (`groupsClamp`,
  `groupsRedirect`). The text comes from the level the group's type
  selects by its map in the keymap: AltGr picks levels 3 and 4 (AltGr+Q is
  `@` on a German layout), Level 5 levels 5 to 8, Shift the second of each
  pair, Caps Lock inverts Shift on letters as the type says (a
  semi-alphabetic key such as German's Q only at levels 1 and 2), Num Lock
  picks the keypad's digit, and a layout's own type selects as it is
  written (Control picking a level, say). A type the keymap names without
  defining it selects as xkb's standard types do, and a key with no type
  named gets the one xkb would give it from its symbols. The logical key
  and `text_ignoring_modifiers` come from the group's level without AltGr
  or Level 5 (nor Control, Alt or the logo key), as on X11. With Control,
  Alt or the logo key held, a letter that isn't Latin in the group is the
  key's Latin letter in another group (Ctrl+С under Russian is
  `Char('c')`), so shortcuts work in either layout, as in GTK and
  browsers; its text stays the group's. Sides are tracked from the
  modifier keys' own events.
- **Windows.** The physical key comes from the scan code and the extended-key
  flag. Sides come from `GetKeyState(VK_LSHIFT…)`. The text comes from
  `ToUnicode` with flag 4, which leaves a pending dead key alone (Windows 10
  1607 and later). Keys the IME takes (`VK_PROCESSKEY`) aren't raw. When the
  app uses a key, the `WM_CHAR`s posted for it are dropped.
- **macOS.** The physical key comes from `keyCode`. Sides come from the
  device-dependent bits of `modifierFlags`. The text is `characters`, and
  `text_ignoring_modifiers` is `charactersIgnoringModifiers`. Modifier keys on
  their own (`flagsChanged:`) are raw keys too. A key the app uses doesn't go
  on to AppKit. With the input method on, a key-down goes through
  `interpretKeyEvents:` first, and what the input context does with it decides
  the rest: a preedit (`setMarkedText:`), or text while one is under way, is
  the IME's; a command (`doCommandBySelector:`, or a Tab inserted as text) is a
  key, raw first; plain text (`insertText:` with nothing marked) is a raw key
  first, and the text only if the app doesn't use the key.
- **Web.** The physical key is `KeyboardEvent.code`. The text is
  `KeyboardEvent.key`. `text_ignoring_modifiers` is worked out from `code`
  for letters, digits and Space, and is `key` otherwise. A key the app uses
  gets `preventDefault`.
- **Android.** The physical key comes from the scan code (evdev). Sides come
  from the meta state. The text comes from `KeyCharacterMap` over JNI.
- **iOS.** The physical key is `UIKey.keyCode` (a HID usage). A press the app
  uses doesn't go on to UIKit's text system.

## The keypad

With Num Lock on, the keypad's digits and point type; with it off, its keys
are the navigation keys they are marked with, and arrive as the main
block's: `Event::Key` and a raw key's `logical` say `PageUp` for its 9,
`PageDown` for 3, `Home` for 7, `End` for 1, the arrows for 8, 2, 4 and 6,
`Insert` for 0 and `Delete` for its point, while the physical key stays
the keypad's (`Numpad9`) and `location` is `Numpad`. Its 5 is
`KeyCode::Clear`, which edits nothing. Shift with a keypad key picks the
other one, as the platforms do.

| Platform | Num Lock off gives |
|---|---|
| X11 | the keypad's navigation keysyms (`KP_Prior`, `KP_Home`, `KP_Begin`…), the level the key event's modifier state selects (Num Lock is Mod2) |
| Wayland | the same keysyms, by the modifier the keymap binds Num Lock to (Mod2 unless its `modifier_map` says otherwise); without a keymap, the keypad's evdev codes by Mod2 |
| Windows | the main block's virtual keys (`VK_PRIOR`, `VK_HOME`…, without the extended-key flag, which only the physical key reads) and `VK_CLEAR` |
| Android | `KEYCODE_NUMPAD_0`…`9` and `_DOT` without `META_NUM_LOCK_ON`, which Stipple maps as the generic key character map's fallbacks do (its 5 being Clear rather than D-pad center) |
| Web | `KeyboardEvent.key` `"PageUp"` (and so on, `"Clear"` for its 5) with the `code` `"Numpad9"` |
| macOS, iOS | nothing to map: an Apple keyboard's keypad has no Num Lock |

## Media keys

The transport keys have names of their own: `KeyCode::MediaPlayPause`,
`MediaPlay`, `MediaPause`, `MediaStop`, `MediaTrackNext` and
`MediaTrackPrevious` (the W3C `key` values), and physical keys named by
their W3C `code` (`"MediaPlayPause"`, `"MediaTrackNext"`…). Those sit on
HID's Consumer page rather than the keyboard page: their `PhysicalKey` is
0x0C00 plus their usage there (`MediaPlayPause` is `PhysicalKey(0x0CCD)`).

| Platform | From |
|---|---|
| X11, Wayland | the keysyms `XF86AudioPlay` (Play/Pause), `XF86AudioPause`, `XF86AudioStop`, `XF86AudioNext`, `XF86AudioPrev`; the evdev codes `KEY_PLAYPAUSE`, `KEY_NEXTSONG`, `KEY_PREVIOUSSONG`, `KEY_STOPCD`, `KEY_PLAYCD`, `KEY_PAUSECD` |
| Windows | `VK_MEDIA_PLAY_PAUSE`, `VK_MEDIA_NEXT_TRACK`, `VK_MEDIA_PREV_TRACK`, `VK_MEDIA_STOP`, and their extended scan codes |
| macOS | `NSEventTypeSystemDefined` events of subtype 8 (`NX_SUBTYPE_AUX_CONTROL_BUTTONS`), the key in `data1`: `NX_KEYTYPE_PLAY` (`MediaPlayPause`), `NX_KEYTYPE_NEXT` and `NX_KEYTYPE_FAST` (`MediaTrackNext`), `NX_KEYTYPE_PREVIOUS` and `NX_KEYTYPE_REWIND` (`MediaTrackPrevious`); Apple's keyboards send Fast and Rewind for their ⏩ and ⏪ keys. `scancode` is the `NX_KEYTYPE_*` value |
| Android | `KEYCODE_MEDIA_PLAY_PAUSE`, `_PLAY`, `_PAUSE`, `_STOP`, `_NEXT`, `_PREVIOUS` |
| Web | `KeyboardEvent.key` and `code` `MediaPlayPause`, `MediaPlay`, `MediaPause`, `MediaStop`, `MediaTrackNext`, `MediaTrackPrevious` |

A window gets them as keys while the app has no
[media session](media-session.md); with one, the system hands them to the
session as commands (`App::on_media_command`), focused or not. On Windows
and Android a media key goes on to the system after the window sees it
(`DefWindowProc`, an unhandled key), so a player in the background still
hears it, and while the app has a session the window doesn't see it at all.
On Linux the desktop's media-key daemon usually grabs the keys before any
window. On macOS AppKit hands them to the active app only, which gets them
as keys while it has no session; macOS also routes them to the Now Playing
app on its own, so a key the app sees may act on another app that is Now
Playing too (or start Music when none is). With a session the window
doesn't see them, and macOS hands them to the session. iOS hands them to the
Now Playing app rather than the focused one.

## Below the App

Apps that drive a backend directly see `Event::RawKey(KeyEvent)` before each
key's `Event::Key` or `Event::Text`. Calling
`stipple::platform::consume_key()` while handling it stops the backend from
translating that key any further.

## Testing

Unit tests cover:

- the HID tables (evdev, Windows scan codes, macOS key codes, W3C names),
  and the media keys on each platform (on macOS, read from a
  system-defined event's `data1`: down, up, repeats, the keys that aren't
  media keys);
- keysym levels and text;
- side tracking and the repeat timer;
- the X11 XKB requests and repeat detection;
- the Wayland key path, including repeats;
- at App level, the order of precedence: raw keys before Tab, editing keys
  and Ctrl+C; menu shortcuts and open menus before raw keys; fall-through to
  `on_key`; `captures_tab`; the IME and Option-as-Meta following the focused
  custom element;
- the host's conventions both ways (Command or Ctrl for menu shortcuts and
  their labels, Option or Ctrl for words, Cmd+Left/Right, Cmd+Up/Down and
  Ctrl+Home/End to the text's ends, Option+Up/Down by paragraph against
  Alt+Up/Down a line, Cocoa's Control bindings such as Ctrl+A to the
  line's start against Ctrl+A selecting all and Ctrl+V a page down against
  Ctrl+V pasting, PageUp/PageDown scrolling past the caret against moving
  it a page, a lone Option leaving the drawn menu bar alone against
  Alt focusing it), as an Apple host (macOS, iOS, a Mac's browser) and as
  anywhere else, through the App in a field, a text area of several
  paragraphs (a page being the lines it shows), a text area in a scroll
  container, the rich editor and a slider, and what the web page leaves to
  the browser on each;
- PageUp/PageDown in an element that edits no text scrolling a page: a
  button's scroll container, a list's rows (its selection staying) and a
  `text_view`, on either host; and each backend's PageUp/PageDown key
  (`VK_PRIOR`/`VK_NEXT`, the `Prior`/`Next` keysyms, macOS key codes 116
  and 121, the HID usages iOS reports, `KEYCODE_PAGE_UP`/`DOWN`, the W3C
  key names);
- a text area scrolling its own lines: an Apple host's PageUp/PageDown
  and Home/End scrolling them and leaving the caret, then the form around
  the area once they can't move, typing bringing the caret back, and the
  wheel over a long area scrolling its lines and over a short one the form;
  elsewhere a page down moving the caret with its line scrolled into view;
- Home/End both ways (the line's ends against scrolling to the text's,
  Shift selecting to there), with each modifier;
- a page key that moves a text area's caret (PageUp/PageDown off an Apple
  host, Option with them on one, Shift selecting) scrolling its lines by as
  much, the caret keeping its place on screen, to the text's end;
- an open select's list paging its highlight with PageUp/PageDown, the
  form behind it staying, searchable or not, on either host, and an open
  combo box's suggestions likewise, from the typed text and back to it,
  Home and End staying the field's;
- the keypad with Num Lock off on each backend: the keypad's keysyms and
  X11's level choice by Num Lock, Wayland's keymap with Num Lock on Mod2 or
  elsewhere, by value and without a keymap, Windows' virtual keys beside
  the keypad's physical key, Android's `KEYCODE_NUMPAD_*` by meta state,
  and the web's `key` with a `Numpad` code;
- Wayland's levels in a German keymap as xkbcommon serializes it: AltGr+Q
  `@`, Shift+AltGr+Q `Ω`, AltGr+E `€`, Caps Lock on semi-alphabetic,
  alphabetic and `TWO_LEVEL` keys, a key of eight levels under Level 5,
  and the raw key's logical key and text for AltGr+Q and AltGr+E;
- Wayland's groups in a `us,ru` keymap as xkbcommon serializes it: Q `й`
  in the Russian group, `Й` with Shift or Caps Lock by the type's map,
  keys with one group typing it in either, the virtual modifiers bound by
  the compat section's interprets, the raw key and the field's text, and
  Ctrl+Q the shortcut Ctrl+Q there; a group a key hasn't wrapped, clamped
  or redirected, in the compact `[ … ], [ … ]` form too; and a keymap's own
  types: Control selecting a level, a redefined `TWO_LEVEL`, and a Level 5
  entry that selects only once Level 5 is bound.

In CI, on X11, `xdotool` types F-keys, Ctrl+letters, Tab, Shift+Tab, Escape
and Page Up into `examples/rawkeys`, and holds a key. The job checks what
arrives: each key's logical and physical identity, modifiers and sides, that
Ctrl+T runs the menu command instead of reaching the element, and one press,
then repeats, then one release for the held key. Under sway, `wtype` does the
same with F5, Ctrl+D and Tab, and holds a key past the repeat delay. The job
checks the logical keys and modifiers (wtype's keycodes aren't positions, so
the physical keys are unidentified there), that `repeat_info` arrived, and one
press, then repeats, then one release for the held key.

In headless Chrome (`.github/scripts/web-wheel-keys.py`, on trial until
it has passed), the physical PageUp and PageDown page a text area of 25
lines (Shift selecting a page; the keypad's 9 with Num Lock off too) and
scroll tabledemo's table a page; in a Mac's browser PageDown scrolls the
area's lines and leaves the caret, Home and End scroll to its ends,
Option+PageDown moves the caret and Shift+End selects to the end.

Windows, macOS and the web get keys with their modifiers held as a keyboard
gives them, into `rawkeys` and into `clipboarddemo`'s field, whose every
change the app prints: Shift+Left twice selects two characters, which
typing replaces; Ctrl+A (Cmd+A on macOS) selects all; Ctrl+C then End,
Ctrl+V (Cmd on macOS) double the field through the system clipboard.

- **The web** (required): headless Chrome's `Input.dispatchKeyEvent` with
  Ctrl, Shift, Alt and Meta. The raw-keys element gets the Control key
  itself, Ctrl+D, Shift+A, Meta+K, Alt+X, Shift+Tab and Ctrl+Shift+T, while
  Ctrl+T runs the menu's command; the field also takes Meta+A, and Ctrl+C
  and Ctrl+V go through the browser's own copy and paste, and AltGr+Q (as
  Ctrl+Alt with its text) types one `@`; in `textarea`, Ctrl+Home and
  Ctrl+End go to the text's ends (on trial). Then the browser
  says it runs on a Mac (its user agent, `navigator.platform` and client
  hints), and the keys are a Mac's
  ([web.md](platforms/web.md#shortcuts-on-a-mac)): Cmd+T is the menu's and
  Ctrl+T reaches the element; Cmd+D runs `menudemo`'s Add Item and Ctrl+D
  doesn't, and a lone Option or Option+F leaves its menu bar alone; Cmd+A, Cmd+C and Cmd+V edit the field, Option+Left moves back a
  word, Cmd+Right to the end, and Ctrl+A and Ctrl+E to the line's ends; in
  `textarea`, Cmd+Up and Cmd+Down go to the text's ends and Ctrl+K
  deletes to the line's end, joining the next line there, and (on trial)
  Option+Up and Option+Down go to a paragraph's start and end, then the
  previous and next one's, Shift+Option+Up selects so, Ctrl+V pages down
  and Ctrl+Shift+V selects a page. What the app shows is read from the
  ARIA overlay.
  [`web-wheel-keys.py`](../.github/scripts/web-wheel-keys.py).
- **Windows** (required): `SendInput` keys with their scan codes: the left
  Control, Ctrl+D, Shift+A with its text, Tab and Shift+Tab with the left
  Shift's side, each with its physical key; Ctrl+T runs the menu's command;
  Ctrl+C reaches `Get-Clipboard`.
  [`wheel-keys-windows.ps1`](../.github/scripts/wheel-keys-windows.ps1).
- **macOS** (required): posted `CGEvent`s, each modifier's `flagsChanged`
  (with its left-hand device bit) around the key: Control, Ctrl+D, Cmd+K as
  Meta, Shift+A with its text (which the element takes, so no text follows),
  Tab and Shift+Tab with the left Shift's side, each with its physical key;
  Cmd+T runs the menu's command; Cmd+C reaches `pbpaste`; Option+E, then E,
  types é in the field through the layout's dead key; Ctrl+A and Ctrl+E go
  to the line's start and end, as Cocoa binds them (on trial).
  [`wheel-keys-macos.sh`](../.github/scripts/wheel-keys-macos.sh).

Under sway, a further step (required) has `wtype` hold Shift: Shift+Tab and
Ctrl+Shift+T reach the raw-keys element while Ctrl+T stays the menu's, and
Shift+Left, Shift+Home and Ctrl+A select in the field
([`wheel-keys-wayland.sh`](../.github/scripts/wheel-keys-wayland.sh)). Under
Mutter and KWin (required) the same keys come through each compositor's
remote-desktop input (Mutter's `org.gnome.Mutter.RemoteDesktop`, KWin's
libei socket), as evdev key codes in the compositor's own keymap, so the
physical keys are checked too (`Tab`, `KeyT`)
([`wheel-keys-desktop.sh`](../.github/scripts/wheel-keys-desktop.sh)).
iOS and Android are build-checked, with their pure mapping code unit-tested
on Linux.

## Not yet

- On Windows, `DefWindowProc` still sees an Alt+key system message the app
  used, because the window procedure runs before the app answers.
- On macOS, with Option as Meta set but the raw handler passing the key on,
  the usual path still types the composed character.
- On Wayland, a keymap level of several keysyms (`{ a, b }`, which a few
  layouts have) counts as an empty level.
- On X11 and Wayland, Stipple's dead keys and Compose sequences take their
  keys before the raw handler, as an IME would.
- Modifiers pressed while another window had focus are only known by side
  once they are pressed again (X11, Wayland, the web).
