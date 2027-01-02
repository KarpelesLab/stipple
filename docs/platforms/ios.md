# iOS

The UIKit backend boots through `UIApplicationMain` with its own app delegate,
so the app is a normal Rust binary inside a `.app` bundle.

## Building

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
cargo build --release -p your-app --target aarch64-apple-ios-sim   # simulator
cargo build --release -p your-app --target aarch64-apple-ios       # device
```

On an Intel Mac the simulator runs x86_64 apps: build for
`x86_64-apple-ios`. There, as on an Intel Mac itself, a method returning a
struct over 16 bytes (`CGRect`, `UIEdgeInsets`) is sent through
`objc_msgSend_stret` (see [macOS](macos.md#apple-silicon-and-intel)).

CI's `intel-mac` job runs the window example and `nativegallery`'s
self-test in an x86_64 simulator, on GitHub's Intel runner
(`macos-15-intel`).

## Packaging

For the App Store, [`cargo-stipple ios`](../packaging.md) writes the bundle
below from a manifest in the app's `Cargo.toml` (with the icon catalog,
localized names and permission prompts, the privacy manifest and the
assets), signs it with your identity and provisioning profile (or has
Xcode sign it with the team's cloud-managed certificate), and zips the
`.ipa`; `--simulator` makes a simulator `.app`. See
[packaging.md](../packaging.md). What follows is the bundle by hand.

iOS only runs bundled apps. The smallest bundle is a directory holding the
binary and an `Info.plist`:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>your-app</string>
  <key>CFBundleIdentifier</key><string>com.example.your-app</string>
  <key>CFBundleName</key><string>Your App</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSRequiresIPhoneOS</key><true/>
  <key>UIDeviceFamily</key><array><integer>1</integer></array>
  <key>MinimumOSVersion</key><string>15.0</string>
  <key>UILaunchScreen</key><dict/>
  <key>UIApplicationSceneManifest</key><dict>
    <key>UIApplicationSupportsMultipleScenes</key><false/>
  </dict>
</dict></plist>
```

- **`UILaunchScreen` is required.** Without a launch screen, iOS runs the app in
  its legacy compatibility mode: letterboxed, with black bands above and below.
- **`UIApplicationSceneManifest` opts into scenes**, which iOS asks of new
  apps: the window lives in a `UIWindowScene` (the app delegate names
  Stipple's scene delegate, so the manifest needs no configurations), and the
  saved state can tell the user closing the app from the system ending it
  (see [Keeping the state across process death](#keeping-the-state-across-process-death)).
  Without it the app runs without scenes, as before iOS 13.
  `UIApplicationSupportsMultipleScenes` can be `<true/>` for an iPad app
  (CI runs one that way); Stipple keeps one window, which moves to the scene
  that connected last.
- **`MinimumOSVersion` must be at least 15.0**: `Theme::native()` uses
  `UIButtonConfiguration`, which arrived in iOS 15.
- **`CFBundleLocalizations`** lists the languages the app is translated into
  (`<array><string>en</string><string>fr</string></array>`). iOS offers a
  per-app language in the Settings app only when the bundle declares more than
  one, and `platform::preferred_languages()` then starts with the one picked
  there. See [localization.md](../localization.md).

The app's packaged files ([`platform::assets`](../os-integration.md#packaged-assets))
go in an `assets` directory inside the bundle, next to the binary
(`YourApp.app/assets/`): Stipple reads them under the main bundle's
`resourcePath`. CI copies `examples/touchdemo/assets` there for `touchdemo`'s
self-test. (On macOS the directory is `Contents/Resources/assets`.) On-demand
resources aren't supported yet.

To run it in the simulator:

```sh
xcrun simctl install booted YourApp.app
xcrun simctl launch booted com.example.your-app
```

A device build must also be signed with your Apple developer identity and a
provisioning profile: `cargo-stipple ios` does it (see
[packaging.md](../packaging.md#ios)), or Xcode, or `codesign`.

### App extensions

A widget, share extension, notification service or Network Extension
provider is a separate executable in the app's `PlugIns/<Name>.appex`.
`cargo-stipple ios` builds and signs them from
`[[package.metadata.stipple.ios.extension]]` entries, and adds app groups
(`ios.app-groups`) to the app's and the extensions' entitlements; see
[App extensions](../packaging.md#app-extensions). The extension's Rust
`main` registers its principal class at run time and calls
`platform::extension_main()` (Foundation's `NSExtensionMain`);
`examples/extensiondemo` is a notification service extension written so.
Inside an extension there is no `UIApplication` and no `App::run`, but
`platform::dirs()`, `app_info()`, `shared_dir(group)` (the container the
app and its extensions share), `preferred_languages()` and `locale()` work.
CI packages it and runs the extension's executable in its bundle on the
simulator (required). A Network Extension provider runs on devices
only, and none has been tried yet.

## Layout

The app fills the screen's safe area at `UIScreen.scale`, so it stays clear of
the notch, the status bar and the home indicator. Around the safe area the
window shows the theme's background. The size passed to `App::logical_size`
doesn't apply: the screen decides. With `App::edge_to_edge(true)` the app
fills the whole screen instead and reads the safe area with
`cx.safe_area()` (the root view's `safeAreaInsets`; see
[layout.md](../layout.md#the-safe-area-phones)).

The window's root view controller is Stipple's own (built at run time). UIKit
lays its view out again whenever its bounds or safe area change (a rotation,
iPad split view and Stage Manager, the status bar coming and going), and
`viewDidLayoutSubviews` / `viewSafeAreaInsetsDidChange` then place the app's
view and tell the app: a new size (`Event::Resized`, drawn at once, inside
the rotation's animation) or, when only the safe area moved,
`Event::WindowChanged`. Its `supportedInterfaceOrientations` answers
`App::orientations` (UIKit's default until the app sets some; the
`Info.plist`'s `UISupportedInterfaceOrientations` must allow them too), and
its `preferredStatusBarStyle` has dark icons over a light top edge, light
ones over a dark one. `AppHandle::set_keep_awake` sets the application's
`idleTimerDisabled`. See
[windows-and-cursors.md](../windows-and-cursors.md#phones-orientation-and-keeping-awake).

## Input

Every finger arrives as an `Event::Touch` (its id, phase and position; the
view takes multiple touches). The first finger down is also the pointer: a
left-button press, moves and a release at its position, then `PointerLeft`, so
a lifted finger leaves no hover behind.

The toolkit recognizes the gestures, the same way on every platform (see
[pointer-events.md](../pointer-events.md#touch-gestures)): a finger dragged in
a scroll container scrolls it (sideways in a horizontal one) and flings it on
if it lifts while moving; taps still click, since a press only becomes a
scroll past 8 logical pixels; a finger held still for half a second on an
element with a context menu opens it; and two fingers pinch, pan and turn an
element with `on_pinch`.

**Menus.** Context menus are drawn by Stipple and open on a long press (or a
right-click with a pointer); they aren't `UIMenu` /
`UIContextMenuInteraction` popups, so they look like the app's theme and work
like everywhere else (a tap picks an item, a tap outside closes it). An app's
`App::menu` bar is drawn across the top of the window, as on Linux, and its
menus open on a tap; an app that doesn't want a menu bar on a phone leaves
`App::menu` out on iOS (with `cfg!(target_os = "ios")`).

**The keyboard.** The view adopts `UITextInput` (and so `UIKeyInput`): while a
text input has focus it becomes first responder, which brings up the on-screen
keyboard, and it resigns when focus leaves. `insertText:` types (a newline is
Enter) and `deleteBackward` is Backspace. A hardware keyboard types the same
way; its arrows, Home/End, Page Up/Down, Escape, Tab, Delete, F-keys,
Ctrl/Cmd shortcuts and Option+Backspace arrive as key events through
`pressesBegan:withEvent:`, with their modifiers, and follow Apple's
conventions as on macOS: `Shortcut::cmd` is Command (menus label it ⌘),
Cmd+A selects all, Option+arrows move by word, Cmd+arrows go to the line's
and the text's ends, Page Up/Down scroll a page past the caret (Option
with them moves it), Home/End scroll to the text's start and end and leave
the caret (Shift with them selects to there), as UIKit's text views don't
take them as the line's ends either, and Control and a letter is Cocoa's
text binding
(Ctrl+A and E to the line's ends, K deletes to its end…; see
[text-editing.md](../text-editing.md#keyboard-shortcuts)). A key Stipple
takes doesn't go on to UIKit, so UIKit's own bindings don't run as well.
The view's `UITextInputTraits` (keyboard type,
capitalization, corrections, the Return key's label, secure entry, content
type for autofill) follow the focused field's
[keyboard hints](../text-editing.md#keyboard-hints).

**Keyboard avoidance.** The keyboard's frame
(`UIKeyboardWillChangeFrameNotification`, `UIKeyboardWillHideNotification`)
gives how far it reaches over the view: `cx.keyboard_inset()`. The App lays
the view out above it and scrolls the focused field into view (see
[text-editing.md](../text-editing.md#the-on-screen-keyboard)). The view
itself keeps its size, so nothing is redrawn at another resolution.

**Editing with a finger.** Taps, double taps, long presses and the
selection handles in text fields are the shared core's (see
[text-editing.md](../text-editing.md#editing-with-a-finger)). The edit menu
is the system's on iOS 16 and later: a `UIEditMenuInteraction` added to the
view and presented at the selection (`presentEditMenuWithConfiguration:`,
with a delegate whose `editMenuInteraction:targetRectForConfiguration:`
gives the selection's rectangle). Its items are UIKit's suggested standard
actions: the view says yes to `cut:`, `copy:`, `paste:` and `selectAll:` in
`canPerformAction:withSender:` as the menu offers them (only while it
shows, so a hardware keyboard's Cmd+C still arrives as a key), and its
implementations of them reach the App as `Event::EditAction`. Before iOS 16
the App draws its own menu. `simulate::edit_menu_status()` and
`simulate::edit_menu_action(..)` read and drive it in `touchdemo`'s
self-test. Copy, Cut and Paste passed in the simulator on
[master](https://github.com/KarpelesLab/stipple/actions/runs/50516228066).
This part of the self-test reports failures as warnings. XCUITest also
tapped Paste in the system menu and read the text back from the field.

**Composing.** The Japanese, Chinese and Korean keyboards compose through
`UITextInput`: `setMarkedText:selectedRange:` is the composition, shown
underlined at the caret (`Event::Ime(Ime::Preedit)`), and `insertText:` or
`unmarkText` commits it. The keyboard reads the field's text around the caret
(`textInRange:`, `selectedTextRange`), from what the app reports with
`Window::set_ime`, so autocorrect, QuickType and dictation have a document;
their `replaceRange:withText:` becomes a delete around the caret
(`Ime::DeleteSurrounding`) and a commit. Outside a composition, a caret
move or selection from the keyboard (`setSelectedTextRange:`) reaches the
field as `Ime::SetSelection`. The backend converts the UTF-16 offsets to
byte indices and snaps both ends to grapheme boundaries. UIKit can read
the new selection back immediately. Within marked text a selection
moves the preedit caret or highlight. Moving outside accepts the mark
and applies the requested selection to that document.

Standard text fields answer `firstRectForRange:`, `caretRectForPosition:`
and `selectionRectsForRange:` using the focused field's font, wrapping,
alignment and window transform. A selection crossing a direction change
has a separate rectangle per run. `closestPositionToPoint:` finds an
insertion point, while `characterRangeAtPoint:` identifies a grapheme
cluster. A custom IME client that supplies only a caret rectangle still
uses that rectangle as its fallback.
Positions are UTF-16 offsets held by `UITextPosition` and `UITextRange`
subclasses the backend builds at run time. See [ime.md](../ime.md).

**Dead keys.** A hardware keyboard's dead keys (Option+E, or the `´` key of a
layout with dead keys) go through UIKit's text system, as presses the view
passes on: the accent arrives as marked text (the preedit) and the next key
as the composed letter (`insertText:`, or marked and then `unmarkText`), so
`´` then `e` types `é`, as in a `UITextField`. See
[ime.md](../ime.md#dead-keys-on-mobile-hardware-keyboards).

### Trackpad and mouse

On an iPad with a trackpad or a mouse (iPadOS 13.4 and later):

- **Scrolling.** A `UIPanGestureRecognizer` on the view takes only indirect
  scrolling (`allowedScrollTypesMask`: continuous, a trackpad's two fingers,
  and discrete, a mouse's wheel; `allowedTouchTypes` empty, so fingers on the
  screen stay the app's). Its translation becomes `Event::Scroll` in pixels
  (points), following the fingers as UIKit's scroll views do (natural
  scrolling: fingers moving up scroll towards the end), with the gesture's
  phases (`ScrollPhase::Started`, `Moved`, `Ended`), after a `PointerMoved`
  to where the pointer is, so the scroll container under it scrolls.
- **Momentum.** Fingers that lift while moving (the recognizer's
  `velocityInView:` at its end, from 50 points a second) leave the scroll
  coasting: `ScrollPhase::Momentum` steps about every 16 ms (timers on the
  main queue), slowing down as a `UIScrollView` does
  at its normal deceleration rate (0.998 of the speed kept per
  millisecond), until it's slower than 10 points a second, the fingers
  scroll again, or a finger touches the screen. As on macOS, the app sees
  the coast as scroll events.
- **Hover.** A `UIHoverGestureRecognizer` reports the pointer's moves while
  nothing is pressed as `PointerMoved`, and its leaving as `PointerLeft`, so
  hover styles and tooltips work. A click is a touch, as before.
- **Secondary click.** A trackpad's two-finger click or a mouse's right
  button arrives as a touch of type `UITouchTypeIndirectPointer` whose
  event's `buttonMask` has the secondary button: the view turns it into
  `PointerButton::Right` pressed and released, so it opens the context menu
  under the pointer, as a right-click does on a desktop, instead of tapping.
  UIKit only says so with `UIApplicationSupportsIndirectInputEvents` in the
  Info.plist, which `cargo-stipple ios` writes.
- **The pointer's shape.** A `UIPointerInteraction` on the view gives the
  app's cursor (`Element::cursor`, `Window::set_cursor`) as the pointer's
  style: the I-beam over text (`CursorIcon::Text`), hidden for
  `CursorIcon::Hidden`, and the system's round pointer for the rest (iPadOS
  has no arrows, hands or resize cursors of its own). The interaction is
  invalidated when the cursor changes, so UIKit asks again.

### Drag and drop

A `UIDropInteraction` on the view takes drops from other apps (iPad split
view and Slide Over; iPhone apps since iOS 15): text and web links arrive as
`DropData::Text`, images and files as `DropData::Files` (copies in the app's
tmp directory). A `UIDragInteraction` (enabled on iPhone too) drags out of
it: its long press lifts a `drag_source` whose payload is text (an
`NSString` item) or files (an item per file, a file representation of the
file's type, named after it), with the element's picture as the lift's
preview; a source with nothing that can leave the app lets the lift go. See
[drag-and-drop.md](../drag-and-drop.md#ios-and-android).

## Accessibility

The view is a `UIAccessibilityContainer`: VoiceOver sees one
`UIAccessibilityElement` per node of the app's accessibility tree, in reading
order, with its label (a text field's text is its value), value (on/off,
checked, expanded), traits (button, static text, header, selected) and frame
in screen coordinates (`accessibilityFrame`, converted through the window;
`accessibilityFrameInContainerSpace` only works while UIKit's accessibility
runtime is loaded, so it isn't used). Containers (groups, lists,
toolbars) are elements VoiceOver doesn't stop on; their children are. A
double tap (`accessibilityActivate`) presses the middle of the node, so
buttons click and fields take focus, with the pointer events a tap gives
rather than as a finger: a finger landing on a list still gliding from a
fling only stops it, where an activation presses the node in it (as every
platform's bridge does). Where the node is is read when the press is
delivered, so a list that glided on in between is pressed where the node is
then. A node scrolled out of view is scrolled into it first, and VoiceOver's
cursor landing on one scrolls it into view too. A
table's element is a data table (`UIAccessibilityContainerDataTable`)
holding its cells, and a control labelled by a caption reads the caption in
its label. Elements are updated in place as the tree
changes, each node keeping its element while it lives (by its
[identity](../accessibility.md#identity), so VoiceOver's cursor stays on its
node when rows come in above it, and its double tap presses that node or,
once it is gone, nothing), and an update VoiceOver should hear posts
`UIAccessibilityLayoutChangedNotification` (or
`UIAccessibilityScreenChangedNotification` when a dialog opens or closes).
A text field's element adds the traits a `UITextField` reports (UIKit has
no public text-entry trait), so VoiceOver says "text field" and XCUITest
finds it among `textFields`. The values ("on", "checked", "expanded"…) are
in the user's language (eighteen languages; English otherwise); a slider is
adjustable (swipe up and down) and VoiceOver's three-finger swipe scrolls. CI drives the app from an XCUITest
runner, outside its process; see [accessibility.md](../accessibility.md#ios).

## Appearance

With `Theme::native()` the app follows light and dark mode while it runs:
`traitCollectionDidChange:` on the view reports a change of the screen's
`userInterfaceStyle`, which arrives as `Event::ThemeChanged`, and the App
rebuilds the theme and repaints (the area around the safe area takes the new
background too). The screen's traits decide rather than the view's, since
UIKit switches a backgrounded app's traits back and forth to take its
snapshots.

## Background, foreground and memory warnings

The app hears `UIApplicationDidEnterBackgroundNotification`,
`WillEnterForegroundNotification` and `DidReceiveMemoryWarningNotification`
(posted with or without scenes) as `Event::Lifecycle` with
`Lifecycle::Background`, `Foreground` and `LowMemory`, which reach
`App::on_lifecycle`. In the background the App asks for no frames (the display
link pauses) and doesn't repaint; it rebuilds and repaints on coming back. Save
what must survive on `Background`: iOS may end a backgrounded app without
warning. A memory warning also drops the cached OS-drawn controls. See
[window-lifecycle.md](../window-lifecycle.md#going-to-the-background-mobile).

## Audio interruptions

The app's `AVAudioSession` gets the category of its
[session kind](../audio.md#the-audio-session) (`audio::session::set_kind`:
ambient for a game, playback for media) when the first `Audio` opens, and
an observer object (`StippleAudioSessionObserver`, a class made at run time)
hears its notifications:

- `AVAudioSessionInterruptionNotification`: "began" stops the RemoteIO unit
  (`Interruption::Began`); "ended" reports `Ended { should_resume }` from
  `AVAudioSessionInterruptionOptionShouldResume` and, when it says to
  resume, activates the session and starts the unit again.
- `AVAudioSessionRouteChangeNotification` with reason "old device
  unavailable" (headphones unplugged): `Interruption::OutputRemoved`; a
  `Media` session's mixers pause, as the guidelines ask of players.
- `AVAudioSessionMediaServicesWereResetNotification`: the category is set
  again and the unit made anew.

Coming back to the foreground ends an interruption no "ended" came for, as
Apple's documentation says may happen.

The [simulator test](../audio.md#ios-interruptions) posts synthetic
notifications through `NSNotificationCenter` to the session observer.
It checks the app callbacks and pause and resume decisions with a silent
output. An incoming call and audible RemoteIO recovery still need an
iPhone. The linked instructions cover signing and running `audiodemo`
for that check.

## Keeping the state across process death

With `App::save_state`, going to the background also asks the app for its
state (`Event::SaveState`) and writes the bytes to a file in the app's
`Library/Caches` (`UIApplicationWillTerminateNotification` writes it too, for
an app still running in the background), along with the scene session's
`persistentIdentifier`. The next launch reads the file, deletes it and, if the
scene connects in that same session, hands the bytes to `App::restore_state`
before the first frame; coming back to the foreground deletes it, since what
it holds is stale from then on.

As with UIKit's own state restoration, only the system ending the app brings
the state back. iOS keeps the scene session when it ends a suspended app to
free memory, so the state comes back; when the user swipes the app away in
the app switcher, UIKit destroys the session, calls
`application:didDiscardSceneSessions:` (at the next launch if the app was
gone), which deletes the file, and connects a new session, so the app starts
afresh. That takes the `UIApplicationSceneManifest` above: an app without
scenes isn't told about a swipe-away, and its state comes back after one too.
The new session may carry the old one's identifier, though (an iPad
simulator's does), with the discard only reported after the scene connected:
a discard naming the connected session takes back the state restored on
connecting, if the app hasn't had it yet. An app closing its own session
(`requestSceneSessionDestruction:`, where UIKit allows it) loses the state
right away: the backend deletes the file and saves nothing more under that
session (until UIKit refuses, or the app comes back to the foreground),
rather than wait for a discard UIKit may never report.
See
[window-lifecycle.md](../window-lifecycle.md#keeping-the-state-across-process-death).

## The back swipe

While `App::back_enabled` says yes (or, without it, the app has an `on_back`
hook), a swipe from the left edge (the right one under a right-to-left theme)
is the back gesture of a `UINavigationController`: `on_back_progress` hears
`BackGesture::Started`, the progress and `Cancelled`, and a swipe that goes
far enough or is flicked calls `on_back`. The backend recognizes it from the
view's touches (24 points from the edge, then 10 inward, mostly sideways) and
cancels the finger in the app once it does; until then, and whenever back is
off, the edge's touches are the app's. See
[window-lifecycle.md](../window-lifecycle.md#the-back-swipe-ios).

## Notifications

`platform::notify` goes through `UNUserNotificationCenter`. The first call
asks the user's permission (alert, sound, badge), and the notification waits
for the answer; later calls are shown at once, or fail once permission is
refused. A notification shows while the app is on screen too (the center's
delegate answers `willPresentNotification:` with a banner). The bundle needs
nothing extra in its `Info.plist`.

`platform::schedule_notification` adds a request under the app's id with a
`UNTimeIntervalNotificationTrigger` (a `UNCalendarNotificationTrigger` for a
daily or weekly repeat, at the first time's time of day), which iOS delivers
whether or not the app runs; `cancel_notification` removes the pending and
delivered ones, and `pending_notifications` asks the center. Scheduling
doesn't ask for permission: call
`platform::permission::request(Permission::Notifications, …)` first. The center's delegate is set while the app finishes launching, so the
tap that launched it reaches `App::on_notification_tapped` too.

## URLs that open the app

`App::on_open_url` hears the custom schemes of the bundle's
`CFBundleURLTypes` and universal links (the
`com.apple.developer.associated-domains` entitlement); cargo-stipple writes
both from `url-schemes` and `associated-domains`. Under the scene lifecycle
(cargo-stipple's `Info.plist`) the scene delegate hears them:
`scene:openURLContexts:` and `scene:continueUserActivity:`
(`NSUserActivityTypeBrowsingWeb`) while the app runs, and the
`UISceneConnectionOptions` (`URLContexts`, `userActivities`) of
`scene:willConnectToSession:options:` when one launched it. Without scenes,
the app delegate's `application:openURL:options:` and
`application:continueUserActivity:restorationHandler:`, plus the launch
options' `UIApplicationLaunchOptionsURLKey` (delivered once, though UIKit
hands the same URL to `application:openURL:options:` next). On the
simulator, `xcrun simctl openurl booted 'myapp://callback?code=1'` opens one;
universal links need the domain's `apple-app-site-association` (see
[os-integration.md](../os-integration.md#urls-that-open-the-app)) and a
signed app.

## Permissions and the camera

`platform::permission` asks for and reports the camera and the microphone
(`AVCaptureDevice`), notifications (`UNUserNotificationCenter`), the photo
library (`PHPhotoLibrary`, read and write) and the location while in use
(`CLLocationManager`); `open_settings` opens the app's page in Settings.
**Each needs its usage string in the `Info.plist`, or iOS kills the app when
it asks:**

```xml
<key>NSCameraUsageDescription</key>
<string>Scans barcodes.</string>
<key>NSMicrophoneUsageDescription</key>
<string>…</string>
<key>NSPhotoLibraryUsageDescription</key>
<string>…</string>
<key>NSLocationWhenInUseUsageDescription</key>
<string>…</string>
```

`stipple::camera` captures through `AVCaptureSession` and an
`AVCaptureVideoDataOutput` whose delegate (a class built at run time) gets
NV12 frames on a dispatch queue; the back lens prefers the virtual
triple/dual-wide camera (macro focus close up). The frameworks are loaded the
first time they're used. The simulator has no camera: `Camera::lenses()` is
empty and `Camera::open` returns `CameraError::NoCamera`, which CI checks.
See [camera.md](../camera.md).

## Share sheet and haptics

`platform::share` presents a `UIActivityViewController` from the top view
controller, with the text, the URL and the files (written to the app's tmp
directory first); on an iPad it's a popover from `Share::anchor` (the middle
of the app's view without one). The subject goes to Mail through key-value
coding. `platform::haptic` plays a `UISelectionFeedbackGenerator`,
`UIImpactFeedbackGenerator` (light, medium, heavy) or
`UINotificationFeedbackGenerator`; the simulator has no haptic engine.
`touchdemo`'s simulator self-test schedules a notification and lists what's
pending; the share sheet is build-checked only.

## In-app purchases

`platform::store` uses StoreKit's original API (`SKProductsRequest`,
`SKPaymentQueue` and a transaction observer, a class built at run time),
since StoreKit 2 is Swift-only; Apple deprecated it in the iOS 18 SDK but it
still works and passes review. The binary links `StoreKit.framework`. The
observer is added as the app finishes launching when it has an
`App::on_transaction` hook, so unfinished transactions come back at once.
Build-checked only; testing needs a sandbox account or an Xcode StoreKit
configuration. See [purchases.md](../purchases.md).

## Game Center and the review prompt

`platform::game_services` is Game Center: `GKLocalPlayer`'s
`authenticateHandler` (a block built by hand; GameKit is loaded on first
use, so apps that don't ask don't link it), whose sign-in sheet is
presented from the app window's top view controller once the window is
up. The app needs the `com.apple.developer.game-center` entitlement
(cargo-stipple's `game-center = true`) and an App Store Connect record with
Game Center on; otherwise GameKit answers "not recognized", reported as
`GameServicesError::Unavailable`. `platform::request_review` calls
`SKStoreReviewController requestReviewInScene:` with the window's scene
(iOS 14; `requestReview` before), which always shows in a development
build and never in TestFlight. CI runs `gameservices`' self-test in the
simulator, on trial: the review is asked for and Game Center's first answer
arrives. See [game-services.md](../game-services.md).

## File pickers

`dialog::open_file_contents` and `dialog::save_file_contents` (or
`save_file_contents_then`, to hear how the save went) present a
`UIDocumentPickerViewController` from the key window's topmost view
controller, with a delegate built at run time:

- **Open** uses `initForOpeningContentTypes:asCopy:` with `asCopy`, so the
  app gets its own copy of the document, readable without security-scoped
  access. `FileDialog::accept` becomes `UTType`s (`.txt` through
  `typeWithFilenameExtension:`, `image/*` as `public.image`, a full MIME type
  through `typeWithMIMEType:`; nothing is `public.data`, any file). The copy
  is read, passed to the callback with its name, and deleted.
- **Save** writes the bytes to a file named `FileDialog::file_name`
  (`Untitled` if empty) in the app's tmp directory and presents
  `initForExportingURLs:asCopy:` for it, so the user copies it where they
  like; the file goes once the picker closes.

The call returns at once and the callback runs when the picker closes, from
the main thread (`None` / `false` if it was cancelled). `open_file`,
`save_file` and `pick_folder` return `None`.

`dialog::pick_folder_then` presents the same picker for `public.folder`,
without a copy: the picked folder lies outside the app's sandbox, so its
URL's security-scoped access is started
(`startAccessingSecurityScopedResource`) and the callback gets a `Folder`
with its `path()`, which lists (`entries`), reads, writes, opens subfolders
and makes them by name, or through `std::fs` under that path. The access is
stopped once the last clone of the `Folder` (or a subfolder) goes; it isn't
kept for the next launch (no bookmark yet).

## OS-drawn controls

Under `Theme::native()` buttons, switches, sliders and progress bars are real
`UIButton`s, `UISwitch`es, `UISlider`s and `UIProgressView`s in the app's view
(see [Real controls](../native-theme.md#real-controls)): subviews at the
controls' frames, above the frame (and its Metal layer), live. Buttons use
iOS 26's glass configurations (`prominentGlassButtonConfiguration` for the
primary one, `glassButtonConfiguration`) where UIKit has them, else the filled
and gray ones. A button's, a switch's, a slider's and a select's touches are
the app's view's (`userInteractionEnabled` off), so a finger on one is the
app's as on any element: a tap runs its handler, a drag scrolls the list it
is in, a long press opens its context menu, an edge swipe goes back; the
button shows its pressed look (`highlighted`) while the app holds it. On a
slider in a vertical list a drag up or down scrolls the list and a sideways
one moves the slider (the app's drag handler, which the `UISlider` then
shows), as the OS's own lists do; a switch the app sets slides with UIKit's
animation. The view's accessibility elements vend the
control itself where it stands for a node, so VoiceOver reads the `UISwitch`
once, with the row's label; a button carries the button trait and every
control its frame on screen whether or not UIKit's accessibility runtime is
loaded, and VoiceOver's double tap on a button (a select too) presses the
node it stands for, as an element's activation does (the button's
`accessibilityActivateBlock`, iOS 17 and later: UIKit's own activation of a
button is a tap at its middle, which the app's view would take as a finger,
only stopping a list still gliding). Before iOS 17, and on a switch or a
slider, UIKit's activation stands.

A `select` is a `UIButton` (the same configuration as the other buttons, glass
on iOS 26, with the pop-up indicator) whose `UIMenu` is its primary action,
with `changesSelectionAsPrimaryAction`: a tap (the app's view's: a drag on
it scrolls its list) opens UIKit's menu from the button
(`performPrimaryAction`, iOS 17.4 and later; on earlier versions the select
keeps its own touches), the chosen option checked, and a pick runs a
`UIAction` whose handler
(one shared block, finding the control and option by the action's identifier)
runs the element's handler for that option; a pick the app refuses is set
back. VoiceOver reads it once, as the button, with the select's label and the
choice as its value.

The controls in a scroll area are subviews of a clipping container, a
`StippleClipView` (a `UIView` with `clipsToBounds`) at the area's viewport,
nested with nested areas: one half scrolled out stays live, cut at the area's
edge. The container's `pointInside:withEvent:` is true only on its controls,
so a touch elsewhere on it is the app's. While controls are live, a Metal layer
presents with Core Animation's transaction (`presentsWithTransaction`), so a
scrolled frame and the controls' new places show together.

Where a control can't be live (under an overlay, a transform, a fade, cut by a
clip that isn't a scroll area's; off screen) UIKit draws it into a picture instead:
the same control, offscreen, snapshotted through the app's window (a plain
layer render misses parts of current controls, such as a switch's knob).
UIKit has no checkbox or radio button, so those stay self-drawn.

Text fields are `UITextField`s (rounded, `secureTextEntry` for a password), and
a `text_area` a bordered `UITextView` (see
[Text fields](../native-theme.md#text-fields)), with the field's keyboard: its
`keyboardType`, capitals, corrections, `returnKeyType` and `textContentType`
from the field's hints. While one is first responder the keyboard, its input
methods, the edit menu, the magnifier and the selection handles are UIKit's,
and the app's view isn't first responder. What it holds (`text`,
`selectedTextRange`, `markedTextRange`) is read back on
`UIControlEventEditingChanged` and the delegate's selection and change
callbacks, and sent to the app as edits; `textFieldShouldReturn:` is Return
for the app. The keyboard's dismiss key unfocuses the field. Unlike a
button's, a text field's touches are its own (a tap places its caret, a drag
selects). A hardware keyboard's Tab and Shift-Tab in a live field move the
app's focus on: while one is first responder the app's view, in its
responder chain, offers them as `UIKeyCommand`s with
`wantsPriorityOverSystemBehavior` (over the system's own Tab, which moves
between text fields, and a text view's tab character).

CI's `visual-ios` job runs `nativegallery`'s self-test on the simulator
(`NATIVEGALLERY_SELFTEST`): the controls are `UIButton`s, a `UISwitch`, a
`UISlider` and a `UIProgressView` where a tap at their middle lands, the app's
handlers run when they're acted on, the select picks through its `UIMenu`'s
`UIAction` (and a pick the app refuses goes back), a panel over them turns them
into pictures and back, a half-hidden row of a scrolled list is live, in its
clipping container and cut by it (and still once the list scrolls), the text
field is a `UITextField` that takes typing (`insertText:`) and composition
(`setMarkedText:selectedRange:`) into the app's state, follows the state the
app sets and submits on Return, and VoiceOver's elements name each control
once, as the UIKit control (the field by its hint).

The `nativegallery extra checks` (required) exercise a second list.
Dragging up from the slider or select scrolls the list. A sideways drag
moves the slider and a tap on the select opens a UIKit menu. The test
uses reduced motion during the drags so a fling from one gesture can't
move the next gesture's target. It reads the controls' positions again
after scrolling.

Shift-Tab and Tab both moved focus out of the field on the simulator.
The test sends the key commands from the first responder through
`sendAction:to:from:forEvent:` and checks the field has focus before
each command and loses it afterwards. It does this before opening the
menu to avoid racing UIKit's focus changes during dismissal. This
exercises the responder chain without a hardware keyboard.

## Fonts

`Font::system_default()` loads the file Core Text draws the interface with
(San Francisco, `/System/Library/Fonts/Core/SFUI.ttf`), and the system
fallbacks come from `/System/Library/Fonts`. The simulator runs on the Mac's
file system, so there the fonts are read from the simulator's own runtime
(`$SIMULATOR_ROOT/System/Library/Fonts`), the ones Core Text draws with
there, not the Mac's. Text in another script (Arabic, Hebrew, Thai,
Devanagari …) falls back to the family Core Text picks for it, read from the
file Core Text names (see [a script's family](../fonts.md#a-scripts-family)).
Japanese and Korean fall back to Hiragino Sans and Apple SD Gothic Neo.
Chinese falls back to Hiragino Sans too: iOS 26's PingFang is in Apple's
`hvgl` format alone, which isn't drawn here, so its Han characters are drawn
the Japanese way; bundle a Chinese font for a Chinese interface.

Emoji draw from Apple Color Emoji, which on iOS keeps every emoji as an
`sbix` bitmap in Apple's own `emjc` format (LZFSE-compressed; the iOS
17.5, 26.3 and 27.1 simulators' fonts have no other bitmap format, macOS
26's are PNGs), decoded here. In the iOS 26.3 simulator each of its 4,063 bitmap glyphs, at
each of its strikes (40, 64, 96 and 160 ppem), came out as Core Text draws
it, to the bit (see [color glyphs](../fonts.md#checked-on-each-systems-font)).
The iOS 27.1 simulator's font lacks 154 glyphs at 40 ppem and 20 at 96;
they are drawn from the smallest bigger strike that has them, scaled, as
Core Text draws them. Core Text draws the system's Apple Color Emoji
through a transform of its own, which isn't done here: from 24 points up
0.15 em lower than where they are drawn here (on the baseline, as the
font's `sbix` table says), from 29 points half a point to the right too,
and below 24 points bigger (see [Limits](../fonts.md#limits)).

Run in the iOS 26.3 simulator (iPhone 17 Pro), as a test binary under
`xcrun simctl spawn`: every script of #110's greetings and two dozen more
drawn through `Font::system_default()` from Core Text's pick, from the
simulator's files (`.SF Arabic`, `.ThonburiUI`, the SF India faces, Khmer,
Lao and Sinhala Sangam MN, Noto Sans Myanmar, Kailasa for Tibetan …);
full-width punctuation an em wide and nothing drawn over anything in
`の「常時」と、V。シ：9` through a text element, `接続しました。接続しました。`
wrapping at 60 px with no line starting with `。`, U+200B taking no width;
the font, shaping and text unit tests (`render::font`, `render::shaping`,
`render::text`), which pass there; `tests/apple_emoji.rs`, whose six emoji
(👍🏽 🇯🇵 👩🏽‍💻 ❤️ 1️⃣ 🚶‍➡️) drawn through a `Scene` at each strike's size are
Core Text's to the bit, and whose emoji after an H is Core Text's moved and
scaled by its transform, to a pixel; and, spawned likewise, `fontdemo
--emoji --emoji-strict`, whose skin tones, flags, keycaps and ZWJ sequences
each draw as one emoji, in color, and `fontdemo --check`.
`tests/apple_emoji.rs` and both `fontdemo` runs pass in the iOS 27.1
simulator (iPhone Duo) too, where the six emoji the test keeps that a
strike lacks cover what Core Text's cover to 0.3 px.
Not run on a device, where the app is sandboxed: whether it may read
`/System/Library/Fonts` there is unchecked, so an app that must draw text
bundles a font and loads it with `Font::from_bytes`.

## Known gaps

- The simulator self-test queries selection rectangles and character
  positions through `UITextInput`. The keyboard's space-bar trackpad
  gesture still needs testing on a device.
- Hardware keyboard keys only reach the app while a text input has focus (the
  view is first responder only then); they're build-checked, not run in CI.
  The self-test sends the view what UIKit sends for a dead key, not a real
  key press.
- The trackpad's scrolling, momentum, hover, secondary click and pointer
  shape, and drops from another app, are self-tested through the same code
  as the recognizers' actions, the touch handler's secondary-click mapping
  and the delegates (with stand-in sessions), not with a real trackpad or
  mouse: the simulator's XCUITest has no pointer. Dragging out is tested by
  asking the drag interaction's delegate for the items (then dropping them
  on the app) and by a real long-press lift within the app (XCUITest); a
  drag between two apps can't be scripted on the simulator and hasn't been
  run.
- File pickers answer with contents only (`open_file` and friends return
  `None`); the folder picker answers with a `Folder`, whose access isn't
  kept across launches (no security-scoped bookmark yet). The simulator
  self-test hands the folder picker's delegate a directory in the app's
  sandbox; listing, reading and writing it pass in CI and are required.
  Picking a folder outside the sandbox remains untested.
  The simulator can't script a file choice because the picker runs in
  another process. CI checks that the pickers appear and cancelling
  reaches the app. It passes the delegate a file URL through
  `documentPicker:didPickDocumentsAtURLs:` and checks that the open
  callback gets the bytes and the export reports success. The picker's
  own copy (`asCopy`) and export of the file remain untested.
- The clipboard (`UIPasteboard`) is checked both ways in CI on the simulator
  (see [Real touches from XCUITest](#real-touches-from-xcuitest)); Cmd+C/V
  from a hardware keyboard reach it, untested.
- HDR output (`App::hdr(true)`, [video.md](../video.md#hdr-output)): on
  iOS 16 and later, with Metal, the view's `CAMetalLayer` becomes
  `RGBA16Float`, extended sRGB and wanting EDR on a screen whose
  `UIScreen.potentialEDRHeadroom` is over 1, a PQ or HLG picture is tone
  mapped to `currentEDRHeadroom`, and a change of the screen's brightness
  redraws the frame. Compile-checked only: no iPhone has shown it yet.
- Nothing has been tried on a physical iPhone or iPad yet: everything above
  is the simulator's.

## Testing on the simulator

`simctl` can't script touches or typing, so `examples/touchdemo` drives
itself when launched with `TOUCHDEMO_SELFTEST` set (an XCUITest runner can,
from outside: see [below](#real-touches-from-xcuitest)):

```sh
SIMCTL_CHILD_TOUCHDEMO_SELFTEST=1 xcrun simctl launch booted com.example.your-app
```

It uses `stipple::platform::backend::ios::simulate` to send `insertText:`
and `deleteBackward` through Objective-C dispatch, compose through
`setMarkedText:selectedRange:`, replace text through `replaceRange:withText:`
and read the document back as the keyboard does. The selection check
inserts `HiJP👩‍🚒é` and requests UTF-16 offsets 6 to 9, starting inside the
joined emoji. UIKit and the field must agree on the whole emoji at offsets
4 to 9. Backspace deletes the selection. With the caret moved to the end,
the next two Backspaces remove the combining acute accent and then the
`e`. The test checks the field and keyboard document after each edit.

The self-test also feeds synthetic touches to
the backend's touch path (a drag, a long press that opens a row's context
menu, a sideways drag of a strip, a two-finger pinch and swipes from the left
edge, with and without something to go back from), reads the
accessibility elements as VoiceOver does (`accessibilityElementCount`,
`accessibilityElementAtIndex:`, each element's label, value, traits and frame)
and activates one (a row, then the context menu's item, then a row while the
list glides from a flick, which must be tapped), presents the
document pickers and cancels them (checking `presentedViewController` and the
callbacks), presents them again and answers them through their delegate with a
file it wrote (`simulate::pick_document`), posts a memory warning, and
reads the notification permission. A part of its own (`touchdemo: mobile
input passed`, required in CI) types a dead
key the way UIKit does (marked `´`, then `insertText:` of `é`; marked `ü`,
then `unmarkText`), drops a text and a file on the pinch box through the
view's drop delegate (`simulate::drop_item`: a stand-in session over real
`NSItemProvider`s and `UIDragItem`s, so the file is loaded and copied as a
real drop's is), reads the trackpad recognizers' settings back
(`simulate::pointer_status`) and scrolls the list through their action's
code (`simulate::trackpad_scroll`). Another (`touchdemo: drag out and
trackpad passed`, required too) lifts its two drag sources through
the drag interaction's delegate (`simulate::lift_and_drop`: the items it
answers, their providers' types and names, the lift's preview) and drops
those items on the pinch box, which must get the text and a copy of the
file; opens a row's context menu with a secondary click
(`simulate::secondary_click`); reads the pointer interaction's style over
the text field (`simulate::pointer_style`: the I-beam); and flicks the list
with the trackpad (`simulate::trackpad_fling`), which must coast on well
past where the fingers stopped. It logs to `touchdemo.log` in the app's tmp
directory. CI runs it, and drives the second half from outside: it switches
the simulator to dark mode (`xcrun simctl ui booted appearance dark`), sends
the app to the background by launching Settings and brings it back by
launching it again, and checks the app followed the look, heard the lifecycle
events and built no frames while away. Nobody answers the notification prompt
in CI, so the notification itself isn't seen. Last, CI sends the app to the
background once more, ends it with `xcrun simctl terminate` (as iOS ends a
suspended app) and launches it again, and checks the field's text came back
through `restore_state`, in the same scene session. Then it launches it with
`TOUCHDEMO_CLOSE_SCENE`: the app types into its field and, once CI sends it
to the background, asks UIKit to destroy its scene session
(`requestSceneSessionDestruction:`, which takes the path of a swipe-away)
before the save that comes as the app goes, and CI checks that save was
declined, the file was gone while the app still ran, and the next launch
restored nothing. It doesn't require a new session identifier or a discard:
the first CI run of this step saw neither after the request. UIKit took the request without
an error and never reported the session discarded, the next launch
connected a session of the same identifier, and (before the backend dropped
the state on the request) restored what was saved under it; the launch
before that reported a discard naming the session it had just connected.
Both are reported in the log. UIKit only
destroys a session where the app may have several scenes, so this part runs
on an iPad simulator, from a copy of the bundle with
`<integer>2</integer>` added to `UIDeviceFamily` and
`UIApplicationSupportsMultipleScenes` set to `<true/>` (the iPhone simulator
refuses: "The current device does not support multiple scenes"), after
checking the kill restores there too (`TOUCHDEMO_TYPE`).

### Real touches from XCUITest

The self-test's touches go through the backend's touch path directly. CI also
drives `touchdemo` from an XCUITest runner, a separate process whose taps,
swipes, long presses and `XCUICoordinate` drags the simulator delivers as HID
events, so the app gets real `UITouch`es through UIKit's hit testing and its
view (`.github/a11y/ios/UITests/StippleRealTouchTests.swift`, in the same
XcodeGen project as the accessibility test). It launches `touchdemo` with
`TOUCHDEMO_SERVICES` in the launch environment, which adds buttons for timers,
the clipboard and opening a URL, and labels saying what they did, read back
through the app's accessibility tree:

- **Timers**: the "Ticks: N" label an `AppHandle::every` timer counts up
  changes on its own; a tap on *Timer* arms an `AppHandle::after` timer
  ("Timer: fired") and starts a thread whose `AppHandle::update` wakes the
  loop ("Worker: done").
- **The list**: a swipe scrolls it without tapping a row, a slow drag scrolls
  it back, a tap at a row's coordinate taps it, and a long press opens its
  context menu, whose item a tap picks.
- **Clipboard in**: CI copies "Pasted from simctl" with `xcrun simctl
  pbcopy` first; the test taps the text field's caret twice, which brings up
  the system's edit menu (`UIEditMenuInteraction`), and its *Paste* puts the
  text in the field. (The app's *Get clip* button is the fallback, with the
  paste prompt answered.)
- **Clipboard out**: *Set clip* writes the pasteboard; after the test, CI
  reads it with `xcrun simctl pbpaste`.
- **Drag and drop** uses a long press to lift the "Rows tapped" text,
  drags it slowly to the pinch box and holds it there for one second
  before release. The app's drop count must increase by exactly one.
- **Opening a URL** with *Open URL* (`AppHandle::open_url`) brings Safari to
  the foreground (`XCUIApplication(bundleIdentifier: "com.apple.mobilesafari")`).
  The app comes back on `activate()` with `open_url`'s `Ok`.

All of these passed on master in the iPhone simulator, including the
pasteboard round trip. The system menu pasted "Pasted from simctl" and
`simctl pbpaste` read "Copied by touchdemo". The step is required, the
lift and drop check with it. `simctl` timing out, or reading nothing, in
each of three `pbpaste` attempts (an attempt reading the text from before is
tried again too) reports a warning; another text fails the step.

By hand, with `touchdemo` installed as `com.karpeleslab.stipple`:

```sh
brew install xcodegen
(cd .github/a11y/ios && xcodegen generate)
xcodebuild test -project .github/a11y/ios/StippleAX.xcodeproj -scheme StippleAXTests \
  -destination "platform=iOS Simulator,name=iPhone 16" \
  -only-testing:StippleAXTests/StippleRealTouchTests
```
