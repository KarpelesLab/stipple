# Windows

The Win32 backend uses `user32`, `gdi32` and friends directly, without the
`windows` crate. A plain `cargo run` gives a working app.

## High-DPI

The backend makes the process per-monitor DPI aware (`PER_MONITOR_AWARE_V2`)
when it starts, follows `WM_DPICHANGED` when the window moves between displays,
and converts mouse positions to logical pixels.

If your app embeds a manifest that sets a DPI awareness, Windows keeps that one
and the backend's call does nothing. Choose per-monitor v2 in the manifest so the
two agree.

> Not yet seen on a scaled display: CI runners are 1x. Reports welcome.

## Appearance

`Theme::native()` reads dark mode from `AppsUseLightTheme` in the registry and
the accent from `DwmGetColorizationColor`. The title bar is made dark through
`DWMWA_USE_IMMERSIVE_DARK_MODE` whenever the theme's background is dark
(Windows 10 20H1 and later). While the app runs, `WM_SETTINGCHANGE` naming
`ImmersiveColorSet` (what Settings broadcasts when the mode changes),
`WM_THEMECHANGED` and `WM_DWMCOLORIZATIONCOLORCHANGED` have it read them
again and restyle.

CI checks the live switch (`.github/scripts/appearance-windows.ps1`): while
`textinput` runs under `Theme::native()`, it writes `AppsUseLightTheme` and
`SystemUsesLightTheme` under
`HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize` and
broadcasts `WM_SETTINGCHANGE` with "ImmersiveColorSet", as Settings does.
Dark, then light again, must each show in the app's log and in a screenshot
of its window. The check passes on the runner and is required.

## OS-drawn controls

Under `Theme::native()` the visual styles engine (`uxtheme`) draws buttons,
checkboxes, radio buttons, sliders, progress bars and text-field frames. Each is
drawn twice, over black and over white, to recover its alpha.

- Win32 has no toggle switch, so `switch` stays self-drawn.
- Dark mode uses the `DarkMode_Explorer` and `DarkMode_CFD` theme classes that
  Windows' own apps use. Microsoft doesn't document them; where one is missing,
  the light class is used.
- The text field draws its own focus, so Stipple's focus ring is left off it.

In a window, buttons, checkboxes, radio buttons, sliders and progress bars
are real child windows instead (`BUTTON`, `msctls_trackbar32`,
`msctls_progress32`; see
[Real controls](../native-theme.md#real-controls)), live: made under an
activation context for Common Controls 6 (the manifest `shell32.dll` carries,
so they get the visual styles without the app shipping a manifest), placed at
the control's frame in physical pixels, in Segoe UI at the app's text size and the window's DPI, and
`DarkMode_Explorer`-themed in dark mode. The window clips them out of its own
painting (`WS_CLIPCHILDREN`) and answers their `WM_PRINTCLIENT` with its
frame, which is what shows behind a themed button's rounded corners. A click
(`BN_CLICKED`) or a slider's move (`WM_HSCROLL`) reaches the app as the
element's tap or drag, and the keyboard focus goes back to the window. Under
UI Automation the window's provider places each child window at its node, in
the app's tree (`IRawElementProviderHwndOverride`): one element, with the
node's role, name and Invoke, where a client walking the tree (NVDA's object
navigation, its say-all) reaches it between its neighbors, instead of a
separate element ahead of the app's tree that the .NET client reads as a pane.

A checkbox or radio button is a `BS_CHECKBOX` / `BS_RADIOBUTTON` over its
whole row, its label its own text (a Win32 one draws, and is named by, a
text of its own; Stipple then draws neither the box nor the label), in the
app's text size. Neither checks itself: a click (`BN_CLICKED`) runs the
row's handler, and the app's state, set with `BM_SETCHECK` each frame,
says what it shows. The window answers its `WM_CTLCOLORSTATIC` with a brush
of the frame's color under it. In the dark appearance they stay pictures:
the visual styles draw a themed checkbox's text black whatever the theme
(`DarkMode_Explorer` darkens the box but not the text, and the text color
`WM_CTLCOLORSTATIC` sets is ignored once a control is themed, which is why
dark Win32 apps such as Notepad++ paint their checkboxes themselves). The
wheel over a slider scrolls what it's in (it is passed to the window, with
a move to the pointer first, as a closed select's is) and a horizontal
wheel moves the slider.

A `select` is a `COMBOBOX` (`CBS_DROPDOWNLIST`, `DarkMode_CFD` in dark
mode): a click opens Windows' own drop-down list, and a pick
(`CBN_SELENDOK`, or `CBN_SELCHANGE` from the keyboard with the list closed)
runs the element's handler for that option; a pick the app refuses is set
back. Its closed height is fitted to the select's (the selection field's
item height), the wheel over a closed one scrolls what it's in rather than
changing the choice, and UI Automation reads it once, as the combo box
(the app's tree leaves its node out). Its name is the select's label,
given through Dynamic Annotation (`IAccPropServices::SetHwndPropStr`) for
the clients that read MSAA's annotations; the .NET UI Automation client
CI uses reads it as a pane named by its choice, as it reads the buttons'
child windows.

Text fields are `EDIT` child windows (`ES_AUTOHSCROLL`, `ES_PASSWORD` for a
password, the hint as the cue banner; a `text_area` `ES_MULTILINE` with
`ES_WANTRETURN` and a scroll bar; `DarkMode_CFD` in dark mode; see
[Text fields](../native-theme.md#text-fields)). Unlike the buttons they keep the
keyboard focus they take, so the message loop hands their keys to them: the
caret, selection, clipboard, undo, context menu and the input method are
Windows'. Each is subclassed: after a key, a character, a click, a paste or the
input method's composition (read with `ImmGetCompositionStringW`), what it holds
is read back (`\r\n` line ends as `\n`) and sent to the app as edits; Return,
Tab, Shift-Tab, Escape and Up and Down in a one-line field go to the app
instead, and Ctrl shortcuts other than the field's own (select all, copy, cut,
paste, undo) and function keys go to the window, for the app's menus. Focus
moving between the window and its fields isn't the window's focus coming or
going, and the window taking the focus back (activated again) hands it to the
field the app has focused. An `EDIT` has no label of its own: like a select's,
its name is the field's label (or hint), through Dynamic Annotation
(`PROPID_ACC_NAME`), which MSAA (and NVDA, which reads an `EDIT` through it)
gives. Under UI Automation the window puts the field's own node in the
`EDIT`'s place, as for the other controls: an edit with Stipple's value and
the hint as its help text, once.

A control in a scroll area is cut to the part the area shows by a window
region (`SetWindowRgn`), which Windows draws, hit-tests and clips the
window's own painting to: one half scrolled out stays live. (A region does
what a clipping container child window would, without moving the controls
into one and relaying their notifications and `WM_PRINTCLIENT`.)

CI's `visual-windows` job (`.github/scripts/native-views-windows.ps1`) runs
`nativegallery`'s self-test, clicks Save and picks Small in the select for
real (a click on the combo box, then one on Small in its drop-down list,
where UI Automation puts it), checks the half-scrolled rows are live
with their regions, types into the text field's `EDIT` for real (a click,
then keys) and checks MSAA names it by its hint. A step of its own (the
same run's extras) checks the checkbox and the radio buttons are `BUTTON`s
titled with their labels, read once by UI Automation (a CheckBox with
Toggle), that real clicks on them reach the app and leave them showing the
app's state, and that a real wheel over the trackbar in a list scrolls the
list without moving the slider and a horizontal one moves it.

The `ime-windows` job types Japanese through the Microsoft IME into
`textinput` twice: into Stipple's own field (TSF) and, with
`STIPPLE_TEXTINPUT_NATIVE` (`Theme::native`), into a live `EDIT`, where
the app's state must show the IME's hiragana preedit, its kanji
conversion and the commit (required).

## Fonts

`Font::system_default()` loads Segoe UI, falling back to Arial, with Segoe UI
Symbol for symbols such as the checkbox's check mark. Text in another script
falls back to the installed family that declares the script and has its
letters, the fonts Windows' own interface uses first (Segoe UI for Arabic
and Hebrew, Leelawadee UI for Thai, Nirmala UI for the scripts of India,
Ebrima, Gadugi …: see [a script's family](../fonts.md#a-scripts-family)).
This compiles for Windows but has not been run there yet; DirectWrite's own
fallback (`IDWriteFontFallback`) isn't asked.

## URLs that open the app

A protocol handler registered in the registry (`HKCU\Software\Classes\myapp`
with `URL Protocol` and `shell\open\command` = `"app.exe" "%1"`) starts the
app with the URL as its argument, which `App::on_open_url` hears as the
loop starts. A URL while the app runs starts a second process: there is no
single-instance forwarding yet. See
[os-integration.md](../os-integration.md#urls-that-open-the-app).

## Reviews and game services

`platform::request_review` opens the Microsoft Store's review page for a
packaged (MSIX) app, found by its package family name
(`GetCurrentPackageFamilyName`, looked up at run time), and answers
`StorePage`; an unpackaged app has no Store page and answers `Unavailable`.
There's no game service (`game_services()` is `Unavailable`; Xbox services
aren't wrapped). See [game-services.md](../game-services.md).

## File dialogs

`open_file`, `save_file` and `pick_folder` show the shell's own dialog
(`IFileOpenDialog` / `IFileSaveDialog`, with `FOS_PICKFOLDERS` for a
folder), modal to the active window, and block until it closes.

`open_files` uses `FOS_ALLOWMULTISELECT` and returns all selected paths.
`FileDialog::accept` supplies extension patterns to `SetFileTypes`,
expanding common MIME types and groups such as `video/*`. From an app
handler use `open_file_then` or `open_files_then` to keep processing events.
The dialog runs on its own thread with the active window as its owner.
The callback runs on the app's UI thread.

CI drives the open, save and folder dialogs from another process
(`os-integration-windows`, *File dialogs*,
`.github/scripts/filedialog-windows.ps1`): `filedialog <open|save|folder>
--window` opens one from its window's event loop; the script finds the
app's `#32770` dialog by its title, puts the path in its name box and
presses Open, Save, Select Folder or Cancel. The box and the buttons are
classic Win32 controls, which .NET's UI Automation client reports as plain
panes with no Value or Invoke pattern, so the script finds them through UI
Automation by control id and window class (edit 1148 in the open dialog,
1001 in the save one, 1152 in the folder one; buttons 1 and 2), sets the
box with `WM_SETTEXT` and reads it back, and presses with `BM_CLICK`
(`ValuePattern` and `InvokePattern` when a control offers them;
`WM_COMMAND` to the dialog if a click doesn't close it). The app must
print the path, write the file for Save (the script reads it back), list
the file the script put in the folder (`pick_folder_then` and its
`Folder`), and print `NONE` for Cancel. The step passes on the runner and
is required.

## Real input in CI

`SendInput` drives the wheel (both ways, sideways, a precision touchpad's
quarter notch) and keys with Ctrl or Shift held into the examples, and the
step is required. See [pointer-events.md](../pointer-events.md#testing) and
[keyboard.md](../keyboard.md#testing).

## Known gaps

- Ctrl and Windows-key shortcuts are recognised on letters and digits only, so
  punctuation shortcuts such as Ctrl+= don't reach the app yet.
- HDR output (`App::hdr(true)`, with Direct3D 11) hasn't been seen on an
  HDR display: CI's runners have none. The tests hold the decode into
  scRGB on WARP (off screen: the app's white at the SDR white level, a PQ
  picture's peak at the headroom times it), and the headroom and the
  swap chain's format worked out from made-up output descriptions; a
  window's swap chain switching to half floats, `IDXGIOutput6` and the
  SDR white level have run nowhere, and whether moving *SDR content
  brightness* tells a window (`WM_DISPLAYCHANGE` or `WM_SETTINGCHANGE`)
  hasn't been seen. See [gpu.md](../gpu.md#hdr-output-in-scrgb) and
  [video.md](../video.md#hdr-output).
