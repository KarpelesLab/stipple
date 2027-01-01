# macOS

The Cocoa backend calls AppKit through `objc_msgSend` directly, without the
`objc` or `cocoa` crates. A plain `cargo run` opens a regular window, with a Dock
icon, and no app bundle is needed.

## Apple silicon and Intel

Apps run on both kinds of Mac (`aarch64-apple-darwin` and
`x86_64-apple-darwin`). A message send is `objc_msgSend` cast to the
method's C signature, but on x86_64 a method returning a struct over 16
bytes (`NSRect`, `NSEdgeInsets`) returns it through a hidden pointer, and
has to be sent through `objc_msgSend_stret`, which arm64 doesn't have.
Stipple's sends pick the entry point by architecture; before they did, apps
crashed on an Intel Mac as they started.

CI's `intel-mac` job builds the examples on GitHub's Intel runner
(`macos-15-intel`) and runs their self-tests
(`.github/scripts/intel-macos.sh`): windows, timers and the frame clock, the
accessibility tree, a dropped file, the menu bar and a context menu, the
reference app, an `NSAlert` sheet, Core Text's fonts, frame pacing, Metal
where the runner has a device, and the real AppKit controls. Under
Rosetta 2 on an Apple silicon Mac, the windowed examples crashed as they
started before the fix, and their self-tests pass with it.

## High-DPI

The framebuffer renders at the window's `backingScaleFactor`, and follows it when
the window moves to a display of another density. Positions stay in points,
which are logical pixels.

> Not yet seen on a Retina display: CI runners are 1x. Reports welcome.

## Presenting frames

Each frame is copied into the window's buffer and only what changed is marked
for redisplay (`setNeedsDisplayInRect:`), so the view's `drawRect:` repaints
just that area. The buffer is kept in Core Graphics' native layout (32-bit
little-endian, alpha skipped first) and tagged sRGB, and the window's backing
store is sRGB too (`NSWindow.colorSpace`), so drawing it is a plain copy, not
a per-pixel format and color conversion; the window server matches the
colors to the display. Before this, every frame redrew the whole window from
a straight-alpha RGBA image in the device color space.

Animation frames are paced by a `CVDisplayLink`, which stops after about
200 ms with nothing to animate. If it doesn't tick (as can happen on a
virtual display), the frame clock stops waiting for it after three missed
frames and paces frames with a timer at the refresh interval, instead of
every other refresh.

> Not yet measured on CI after these changes: the macOS runner used to get
> 10–12 frames during `asyncdemo`'s 600 ms load. `asyncdemo --selftest` now
> prints where its frames came from (the display link or the timer) and what
> presenting and `drawRect:` cost (see
> [animation.md](../animation.md#where-frames-come-from)); the macOS job
> fails below 10 frames and warns below 24.

## HDR output

A window that asks for HDR output (`App::hdr(true)`,
`WindowAttributes::hdr`) and draws with Metal shows HDR video past SDR
white on a display with extended dynamic range (EDR): a MacBook Pro's
XDR display, a Pro Display XDR, an HDR monitor with *High Dynamic Range*
on. Its `CAMetalLayer` is then `RGBA16Float`, extended
sRGB, wanting EDR, and a PQ or HLG picture is tone mapped to the screen's
headroom now (`NSScreen.maximumExtendedDynamicRangeColorComponentValue`,
which rises with the brightness once the window asks for EDR); the rest
of the window, and every frame on a screen whose
`maximumPotentialExtendedDynamicRangeColorComponentValue` is 1, are drawn
as without it. The window redraws when it moves to another screen and
when the screens' parameters change. See
[video.md](../video.md#hdr-output) and [gpu.md](../gpu.md#hdr-output);
it hasn't been seen on an EDR display yet.

## Appearance

`Theme::native()` reads dark mode from the `AppleInterfaceStyle` user default and
the accent from `NSColor.controlAccentColor`. The window's appearance follows the
theme's background, so a dark theme gets a dark title bar. While the app runs,
the distributed `AppleInterfaceThemeChangedNotification` and
`AppleColorPreferencesChangedNotification`, and AppKit's
`NSSystemColorsDidChangeNotification`, have it read them again and restyle.

CI checks the live switch (`.github/scripts/appearance-macos.sh`): while
`textinput` runs under `Theme::native()`, it switches the system through
System Events (`tell appearance preferences to set dark mode`, what System
Settings does) where TCC grants the Automation, and otherwise does by hand
what the app listens to: it writes `AppleInterfaceStyle` (or deletes it for
light), then posts `AppleInterfaceThemeChangedNotification`. Its log says
which way it went. Dark, then light again, must each show in the app's log
and in a screenshot of its window. The check is on trial: it reports a
failure but doesn't fail the job until it has passed on the runner.

## OS-drawn controls

Under `Theme::native()` buttons, checkboxes, radio buttons, switches, sliders
and progress bars are real AppKit controls in the window's view (`NSButton`,
`NSSwitch`, `NSSlider`, `NSProgressIndicator`; see
[Real controls](../native-theme.md#real-controls)), live, with the look and
effects of whichever macOS version runs the app (Liquid Glass on macOS 26).
The primary button is tinted with the accent color (`bezelColor`) rather than
made the window's default button, so Return stays the app's. The controls
refuse first responder, so the keyboard stays with the app's view. The event
loop leaves a mouse press that lands on one to AppKit, whose click tracking
sends the control's action, which the app gets as the element's tap (or drag,
for a slider). The view's accessibility children vend the control itself where
it stands for a node.

A scroll wheel or trackpad scroll over a live slider is the list's when it
is mostly vertical (the app scrolls; AppKit doesn't get it, so the slider
doesn't move) and the slider's when it is sideways (AppKit's alone), a
trackpad gesture keeping the way its first move went through its momentum;
everywhere else it goes to the app and on to AppKit, whose controls pass
it up. `nativegallery`'s self-test posts a mouse wheel through the window
server (`CGEventPost`) over the slider in a list and checks the list
scrolled and the slider stayed (the sideways one is only logged).

A `select` is an `NSPopUpButton`: a click pops its menu up over it (the
chosen item under the pointer), and a pick sends its action, which runs the
element's handler for that option; a pick the app refuses is set back. Its
items go into its menu directly, so options with the same text stay apart.

The controls in a scroll area are subviews of a clipping container, a
flipped `StippleClipView` (an `NSView` clipping its subviews, layer-backed
with `masksToBounds`) at the area's viewport, nested with nested areas: one
half scrolled out stays live, cut at the area's edge. The container's
`hitTest:` finds only its controls, so a click elsewhere on it is the app's.
While controls are live, a Metal layer presents with Core Animation's
transaction, so a scrolled frame and the controls' new places show together.

Where a control can't be live (under an overlay, a transform, a fade, cut by
a clip that isn't a scroll area's; off screen) the same AppKit view draws it offscreen
into a picture with `cacheDisplayInRect:toBitmapImageRep:`. Switch sizes come
from AppKit, since they differ between versions.

Text fields are `NSTextField`s (`NSSecureTextField` for a password), and a
`text_area` an `NSTextView` in a bordered `NSScrollView` (see
[Text fields](../native-theme.md#text-fields)). Unlike the other controls they
take first responder: while one has it, the event loop hands key events
straight to AppKit (its field editor, the input methods, the Edit menu, undo),
and what the field holds (the field editor's text, `selectedRange`,
`markedRange`) is read back after every event AppKit handled and on the
delegate's change notifications, and sent to the app as edits. The delegate's
`control:textView:doCommandBySelector:` gives the app Return (`insertNewline:`),
Tab, Shift-Tab, Escape (`cancelOperation:`) and Up and Down in a one-line
field. The app focusing another element makes the window's view first
responder again. An invalid number being edited gets a red ring (its layer's
border).

AppKit only draws a focus ring for a window's first responder, so Stipple draws
its own around the focused control.

## Fonts

`Font::system_default()` loads the file Core Text draws the interface with
(San Francisco, `SFNS.ttf`), with Apple Symbols for symbols. Text in another
script (Arabic, Hebrew, Thai, Devanagari …) falls back to the family Core
Text picks for it (`CTFontCreateForString`), read from the file Core Text
names, and otherwise to an installed family made for the script (see
[a script's family](../fonts.md#a-scripts-family)). The `cjk` family follows
the user's language: Hiragino Sans, PingFang SC, TC or HK (which macOS 26
keeps in a mobile asset under `/System/Library/AssetsV2`, found through
Core Text), Apple SD Gothic Neo.

Run on macOS 26 (Apple silicon): every script of
`fontdemo --scripts --scripts-require all` draws from Core Text's pick
(`.SF Arabic`, `.ThonburiUI`, the SF India faces, Khmer, Lao and Sinhala
Sangam MN, Noto Sans Myanmar …), full-width punctuation takes its em and
Japanese wraps (#108, #109), and the picked fonts are shaped as HarfBuzz
shapes them but for the differences [Ligatures and color
glyphs](../fonts.md#ligatures-and-color-glyphs) lists. The SF fonts are
spaced by their `trak` table, and Helvetica, Helvetica Neue, Times and
Apple's other fonts with a `kerx` table or a `kern` table in Apple's
format are kerned, as Core Text spaces and kerns them. A font with a
`morx` table (Geeza Pro and Apple's other Arabic fonts, Raanana and its
other Hebrew fonts, Thonburi, the Indic MN and Sangam MN faces) is shaped
with it, as Core Text and HarfBuzz shape it. Emoji, flags and ZWJ
sequences draw from Apple Color Emoji, as its `sbix` table places them:
native text draws the system's Apple Color Emoji 1/8 em lower, and below
24 points bigger too, which isn't done here (see
[Limits](../fonts.md#limits)). Older macOS releases have not been run.

## Debugging

`STIPPLE_COCOA_A11Y=1` prints the accessibility tree as an assistive client would
see it, and the window number, which `screencapture -l` takes.

## URLs that open the app

A bundle whose `Info.plist` claims a scheme (`CFBundleURLTypes`) gets its
URLs in `App::on_open_url`: Launch Services sends the `kAEGetURL` Apple
event, and AppKit hands its URLs to the application delegate's
`application:openURLs:`, at launch and while the app runs (file URLs left
out). cargo-stipple doesn't build macOS bundles, so the app's own bundle
carries the key; see
[os-integration.md](../os-integration.md#urls-that-open-the-app).

## Game Center and the review prompt

`platform::game_services` is Game Center, as on iOS (GameKit loaded on
first use); its sign-in sheet shows through `GKDialogController` over the
key window. The app must be signed with the
`com.apple.developer.game-center` entitlement and known to App Store
Connect, which cargo-stipple doesn't set up for macOS; an unsigned build
answers "not recognized" (`GameServicesError::Unavailable`).
`platform::request_review` calls `SKStoreReviewController requestReview`,
which shows only in an app from the Mac App Store. Build-checked only. See
[game-services.md](../game-services.md).

## File dialogs

`open_file`, `save_file` and `pick_folder` run `NSOpenPanel` / `NSSavePanel`
modally (`runModal`), and block until the panel closes; call them from the
main thread (the event handler runs there). `open_files` allows multiple
selection. The panels use `FileDialog::accept` to set allowed content types
on macOS 11 and later. Use `open_file_then` or `open_files_then` to present
a sheet on the key window and receive the paths later on the main thread.

CI drives the open and save panels from another process
(`os-integration-macos`, *File dialogs*,
`.github/scripts/filedialog-macos.sh`): `filedialog <open|save> --window`
opens one from its window's event loop, and a Swift helper finds the panel
through the AX API, among the app's windows or those of the open and save
panel service (where the panel may run, out of the app's process). It opens
the Go To sheet with Cmd+Shift+G, types the path as key events and presses
Return, types the name into the save panel's name field, and presses Open,
Save or Cancel with `AXPress`. The app must print the path, write the file
for Save (the script reads it back) and print `NONE` for Cancel. The helper
logs each stage, dumps the panel's tree and takes a screenshot when one
fails. The step passes on the runner and is required.

The folder picker is driven the same way in a step of its own:
`filedialog folder --window` picks through `pick_folder_then`, the helper
goes to the folder through the Go To sheet and presses Open (or Cancel),
and the app must print the folder and list the file the script put in it
(or print `NONE`). That step is on trial: non-blocking until it has passed
on the runner.

## Keys

While the focused element takes the input method (a text field, or an
element with `ime_input`), each key-down goes through the input context
(`interpretKeyEvents:`) first. A key that types its text with nothing
composing still reaches an element's `on_raw_key` first, with its text, and
the text follows only if the handler passes the key on; Tab, Return and the
arrows come back as commands and are keys, raw first. A key a dead key or the
IME composes with comes as a preedit or a commit instead. See
[keyboard.md](../keyboard.md#who-gets-a-key-first).

Text editing follows Cocoa's key bindings (AppKit's
`StandardKeyBinding.dict`): Cmd+A selects all; Option+Left/Right move by
word, Option+Up/Down to a paragraph's start and end (then the previous and
next one's); Cmd+Left/Right go to the line's ends, Cmd+Up/Down to the
text's; Cmd+Backspace deletes to the line's start; and Control and a letter
is Cocoa's binding for it: Ctrl+A and E to the line's ends, F and B a
character, N and P a line, V a page down (Cmd+V pastes), D deletes forward,
H back and K to the line's end (with Shift, the motions select);
PageUp/PageDown scroll a page and leave the caret (`scrollPageUp:`): a
text area's own lines, else the scroll container around the field;
Option+PageUp/PageDown move the caret a page (`pageUp:`) and
Shift+PageUp/PageDown select one; Home/End scroll to the text's start and
end and leave the caret (`scrollToBeginningOfDocument:`), Shift+Home/End
select to there (`moveToBeginningOfDocumentAndModifySelection:`) and
Ctrl+Home/End move the caret there. See
[text-editing.md](../text-editing.md#keyboard-shortcuts). Control and
Command keys skip `interpretKeyEvents:` (they are shortcuts, unless a
composition is under way), and the view's own `keyDown:` does nothing, so
Stipple's table is the only one that runs. With the menus drawn in the
window, Option alone doesn't reach for the menu bar as Alt does elsewhere:
Option types characters.

The media keys (Play/Pause, Next, Previous, and the ⏪ and ⏩ keys Apple's
keyboards send as Rewind and Fast) aren't key events on macOS: AppKit hands
the active app `NSEventTypeSystemDefined` events of subtype 8, the key in
`data1`. While the app has no [media session](../media-session.md) the
event loop reads them as keys, `KeyCode::MediaPlayPause`,
`MediaTrackNext` and `MediaTrackPrevious`, raw first, then `Event::Key`;
with one it leaves them to macOS, which hands them to the session through
Now Playing as commands. An app in the background doesn't get them, and
macOS's own media-key routing still sees them: a key the app gets may also
act on whatever app is Now Playing (or start Music when none is). See
[keyboard.md](../keyboard.md#media-keys).

CI posts real `CGEvent`s (required): a wheel's lines, a trackpad's pixels and
gesture phases, and keys with Command, Control, Shift and Option held, into
the X11 jobs' examples with their checks. See
[keyboard.md](../keyboard.md#testing) and
[pointer-events.md](../pointer-events.md#testing). The media keys are
checked on trial with system-defined events the app posts into its own
queue (`STIPPLE_COCOA_MEDIA_KEYS`), not a real keyboard's.

## Known gaps

- Without `App::menu`, the menu bar shows the executable's name and no menus.
- The folder picker's CI step is on trial (see
  [File dialogs](#file-dialogs)).
