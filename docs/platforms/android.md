# Android

Apps run in a `NativeActivity`, so no Java code is needed. The app is a
`cdylib` that Android loads from the APK, and the backend talks to the NDK's C
API (`libandroid`) directly, with a few hand-written JNI calls for what the NDK
lacks. There is no dependency on the `ndk` or `android-activity` crates. The
few Java classes a `NativeActivity` lacks (see [Run-time classes](#run-time-classes))
are written by the backend itself, as a dex file, when the app starts.

The oldest release it's run on is Android 7.0 (API 24), `cargo-stipple`'s
default `min-sdk` (see [Android 7](#android-7) for what was checked there).
What needs a newer release says so where it's described. `min-sdk` can be
set as low as 21, but no run below API 24 is recorded here.
`stipple::platform::backend::android::api_level()` returns the running
device's API level while there is a current activity. It can be read
from any thread and returns `None` outside that lifetime.

## The entry point

Android calls the library's `ANativeActivity_onCreate` on its main thread.
Hand it to `android::start` with your `main`, which then runs on a thread of
its own, the UI thread, and builds and runs an `App` as on any other platform:

```rust
use std::ffi::c_void;
use stipple::platform::backend::android::{self, ANativeActivity};
use stipple::prelude::*;

fn main() {
    App::new(State::default(), view).theme(Theme::native()).run();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ANativeActivity_onCreate(
    activity: *mut ANativeActivity,
    saved_state: *mut c_void,
    saved_state_size: usize,
) {
    unsafe { android::start(activity, saved_state, saved_state_size, main) };
}
```

`println!` and Stipple's own messages go to logcat under the `stipple` tag
(`adb logcat -s stipple`). See [`examples/androiddemo`](../../examples/androiddemo).

## How it works

- **Lifecycle.** Each activity callback (window created, resized and destroyed,
  input queue, focus, pause and resume, configuration change, destroy) is
  queued for the UI thread, which waits on an `ALooper`. The callbacks the
  framework needs finished before it goes on (a window or input queue going
  away, a redraw, the activity being destroyed) wait until the UI thread has
  handled them. When the activity is destroyed, the app gets `CloseRequested`
  and `App::run` returns; when the app exits on its own, the activity finishes.
- **Wakeups and timers.** `AppHandle::update`, timers and other threads wake
  the looper with `ALooper_wake`; the poll's timeout is the next timer.
- **Frames.** Animations are paced by `AChoreographer` (looked up at run time,
  as it's newer than API 21), with the frame clock's timer as the fallback.
- **The window.** Frames are rendered in software and copied into the
  `ANativeWindow`'s buffer, only the damaged part when the buffer allows it. The
  app gets the content rectangle the system bars leave free, also on
  Android 15 and later, which lay every
  app targeting them out under the bars: the window's insets
  (`getRootWindowInsets`: `getInsets(systemBars() | displayCutout())` on
  Android 11 and later, the system window and display cutout insets
  before) come off it. The rest of the window, and the status and
  navigation bars, take the app's background color (the frame's top-left
  pixel), with dark or light bar icons to match. A GPU renderer
  (`Renderer::Gpu` with the `vk` or `gl` feature) presents to the same
  window, a swapchain or EGL surface of its whole size with the frame at
  the content rectangle; its frames aren't read back, so the pixels the
  bars and the rest of the window are colored from are drawn on the CPU,
  each alone, when a frame changes a left corner (`Window::gpu_frame`;
  about 0.02 ms for a widget window and 0.15 ms for Lampwick's canvas on
  the emulator's host, per frame that does). Checked on the emulator
  (API 34, December 2026): `gamedemo_android` and `androiddemo` built for
  the CPU, GLES and Vulkan show the same pixels under the status and
  navigation bars. The backend logs what it tells the bars
  (`Stipple Android: bars #rrggbb`, or edge to edge
  `Stipple Android: bars over light content: status true navigation
  true`); `test-renderer.sh` waits for it on the GPU builds.
- **Edge to edge.** With `App::edge_to_edge(true)` the app draws the whole
  window, under the bars (`setDecorFitsSystemWindows(false)` on Android 11
  and later, the `SYSTEM_UI_FLAG_LAYOUT_*` flags before) and into the display
  cutout (`LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS`, `SHORT_EDGES` on Android 9
  and 10), and reads the bars' insets as `cx.safe_area()`. The bars go
  transparent, without Android 10's scrim, their icons dark over light
  content and light over dark (the status bar from the frame's top-left
  pixel, the navigation bar from its bottom-left one). The insets are read
  again whenever the host view is given new ones (`onApplyWindowInsets`)
  and the window's size or content rectangle changes; a change that keeps
  the size (a half turn, the bars showing) is `Event::WindowChanged`. See
  [layout.md](../layout.md#the-safe-area-phones).
- **Orientation and keeping awake.** `App::orientations` and
  `AppHandle::set_orientations` call `Activity.setRequestedOrientation`
  (portrait alone is `SCREEN_ORIENTATION_PORTRAIT`, both landscapes
  `USER_LANDSCAPE`, every way `FULL_USER`, honoring the user's rotation
  lock); keep `orientation|screenSize` in the activity's `configChanges`, so
  a turn resizes the app rather than recreating the activity.
  `AppHandle::set_keep_awake` sets `FLAG_KEEP_SCREEN_ON` on the window
  (`ANativeActivity_setWindowFlags`). See
  [windows-and-cursors.md](../windows-and-cursors.md#phones-orientation-and-keeping-awake).
- **Touch and mouse.** Every finger arrives as an `Event::Touch` (its id,
  phase and position). The first finger down is also the pointer, until it
  lifts; a tap is a press and release, and lifting a finger leaves no hover
  behind. A mouse adds its right and middle buttons, hover and the wheel.
- **Touch gestures.** A finger dragged in a scroll container scrolls it
  (sideways in a horizontal one), and keeps it going (a fling that slows down,
  and stops at the end of the content) if it lifts while moving. A press only
  becomes a scroll once the finger has moved 8 logical pixels, so taps still
  click; once it scrolls, the pressed button lets go and doesn't click. A
  finger on a slider drags the slider, and a finger that lands on a fling
  stops it. A finger held still for half a second on an element with a context
  menu opens the menu (a long press), and two fingers (`POINTER_DOWN`) pinch,
  pan and turn an element with `on_pinch`. This lives in the toolkit, so it
  works the same on iOS and the web; see
  [pointer-events.md](../pointer-events.md#touch-gestures). Desktop mice keep
  the wheel.
- **Drops from other apps.** In split screen, a freeform window or on a
  desktop, a drag from another app reaches the host view's `onDragEvent` and
  the app's drop targets: text as `DropData::Text`, `file:` URIs as paths,
  `content:` URIs (an image from the gallery, a document from Files) copied
  through the `ContentResolver` into the app's temporary directory and
  delivered as `DropData::Files`. See
  [drag-and-drop.md](../drag-and-drop.md#ios-and-android).
- **Dragging out to other apps.** A long press on a
  [`drag_source`](../drag-and-drop.md#dragging-out-of-the-app) whose payload
  is text or files starts a system drag (`View.startDragAndDrop` with
  `DRAG_FLAG_GLOBAL | DRAG_FLAG_GLOBAL_URI_READ`) with a picture of the
  element as its shadow: text as `ClipData` text, files as `content:` URIs of
  the app's own read-only `FileProvider` (`org.stipple.android.Files`), which
  the manifest must declare (see [Packaging](#packaging)).
- **Menus.** Context menus are drawn by Stipple, not a `PopupMenu`, and open
  on a long press (or a mouse's right button); a tap picks an item, a tap
  outside or Back closes the menu. An `App::menu` bar is drawn across the top
  of the window, as on Linux, with its menus opening on a tap; leave
  `App::menu` out on Android if a phone shouldn't show one.
- **Keys.** Named keys (arrows, Enter, Backspace, Delete, Home/End, PageUp/Down,
  Tab, Escape, F1–F12) become `Event::Key`, with Shift, Ctrl, Alt and Meta.
  Other keys go through the keyboard's own `KeyCharacterMap` (over JNI), so any
  layout types the right characters; with Ctrl or Meta held they're shortcuts
  (Ctrl+C, Ctrl+V, ...). Back, volume and other system keys stay with the system.
- **The soft keyboard** shows when a text input has focus and hides when it
  loses it (through `InputMethodManager`, for the host view), and types through
  an `InputConnection`: see [Input methods](#input-methods).
- **Back.** The Back key (and gesture) is `Event::BackRequested`, handled by
  `App::on_back`; unhandled, the activity does the system's default
  (`onBackPressed`). See [window-lifecycle.md](../window-lifecycle.md#going-back-android).
- **Predictive back.** With `android:enableOnBackInvokedCallback="true"` in
  the manifest, on Android 13 and later, Back goes to an
  `OnBackInvokedCallback` the backend registers on the activity's
  `OnBackInvokedDispatcher` only while the app would go back
  (`App::back_enabled`, or an open menu); otherwise the system goes back
  itself, with its preview animation. On Android 14 and later the callback is
  an `OnBackAnimationCallback`, and the gesture's progress reaches
  `App::on_back_progress`. See
  [window-lifecycle.md](../window-lifecycle.md#predictive-back-android-13-and-later).
- **Saved state.** `onSaveInstanceState` asks the app for its state
  (`App::save_state`); `NativeActivity` keeps the bytes in the saved `Bundle`
  and hands them to `ANativeActivity_onCreate` when the activity is recreated
  (after Android ended the process in the background), where `android::start`
  takes them for `App::restore_state`. See
  [window-lifecycle.md](../window-lifecycle.md#keeping-the-state-across-process-death).
- **Background and foreground.** `onPause` / `onResume` are
  `Event::Lifecycle(Background / Foreground)`, `onLowMemory` and
  `onTrimMemory` (running low and worse) `LowMemory`, heard by
  `App::on_lifecycle`; frames stop in the background. `onPause` waits for the
  app to handle it.
- **High-DPI.** The scale factor is the screen density over 160 dpi (2.625 on a
  420 dpi phone); a density change resizes the content.
- **System look.** `Theme::native()` follows night mode and, on Android 12 and
  later, the wallpaper's accent color (`system_accent1_*`), and switches live
  when night mode changes: with `uiMode` in the manifest's `configChanges`,
  the switch reaches the running activity as `onConfigurationChanged`, the
  backend reads the configuration again and the App gets
  `Event::ThemeChanged` (CI switches it, see
  [Running on an emulator](#running-on-an-emulator)). Its surfaces are
  Material 3's baseline colors.
- **Clipboard.** `ClipboardManager` over JNI, so copy and paste reach other
  apps (checked both ways with another app by `test-services.sh`, below).
  Stipple initializes the service on the Android main thread when the
  activity starts, without reading the clipboard. On Android 7 the service
  needs a Java looper when it creates its message handler.
- **Fullscreen.** `WindowAttributes::fullscreen` and `AppHandle::window`
  hide the status bar.

## Run-time classes

An input method talks to a `View` (`onCreateInputConnection`), and
accessibility services to a view's `AccessibilityNodeProvider`; a
`NativeActivity` has neither. Rather than ship Java, the backend assembles
a few tiny classes into a dex file at start-up (`stipple::platform::dex`, a
hand-written writer) and loads them with `InMemoryDexClassLoader` (Android 8
and later; before, `DexClassLoader` from a file in the app's code cache, see
[Android 7](#android-7)):

- `org.stipple.android.HostView`, a `View` added on top of the activity's
  content. It draws nothing and takes no input of its own (the native input
  queue gets events first); it has the keyboard focus, so the input method
  connects to it, and it serves the accessibility tree.
- `org.stipple.android.Input`, a `BaseInputConnection`.
- `org.stipple.android.Nodes`, an `AccessibilityNodeProvider`.
- `org.stipple.android.Callbacks`, a `ComponentCallbacks2`, for
  `onTrimMemory`.
- `org.stipple.android.Results`, a headless `android.app.Fragment`, added to
  the activity the first time it's needed: activities started for a result
  (the document picker) and permission requests are started from it, so
  their answers reach its `onActivityResult` / `onRequestPermissionsResult`,
  which `NativeActivity` doesn't pass on.
- `org.stipple.android.Lifecycle`, the application's
  `ActivityLifecycleCallbacks`: its `onActivitySaveInstanceState` drops the
  fragment from the activity's saved state (`android:fragments`), since after
  process death Android would restore it through the app's class loader,
  which doesn't have the class, and crash.

On Android 13 and later one more, from a dex of its own (its interface doesn't
exist before): `org.stipple.android.Back`, an `OnBackInvokedCallback` (API
33), or `org.stipple.android.BackAnimation`, an `OnBackAnimationCallback`
(API 34 and later), for predictive back. `adb logcat -s stipple` shows `back
callback registered` / `unregistered` as the app's answer changes.

And `org.stipple.android.Invoke`, a `java.lang.reflect.InvocationHandler`
whose `invoke` is native: behind `java.lang.reflect.Proxy` objects it
implements the Play Billing Library's listener interfaces, which only the
app's class loader has (see [In-app purchases](#in-app-purchases)).

An app that plays sound gets its audio focus listener the same way: a
`java.lang.reflect.Proxy` for `AudioManager.OnAudioFocusChangeListener`
answered by `Invoke`, and a `Receiver` registered for
`ACTION_AUDIO_BECOMING_NOISY` (headphones unplugged). See
[Audio focus](#audio-focus).

An app that watches the network (`platform::network`, `App::on_network`)
gets `org.stipple.android.NetworkWatch` and `NetworkPolicy` (a receiver for
Data Saver changes) as well, from a dex of their own: the first a
`ConnectivityManager.NetworkCallback` registered with
`registerDefaultNetworkCallback` on the application context (Android 7 and
later). It needs `android.permission.ACCESS_NETWORK_STATE` in the manifest
(`network = true` in `cargo-stipple`'s `[android]` table); `adb logcat -s
stipple` shows `network callback registered`, or why it couldn't be. See
[network.md](../network.md).

Every method is `native`, bound to Rust with `RegisterNatives`; the only
bytecode is each constructor's call to its superclass's. It runs on the main
(Java) thread, and talks to the UI thread through the backend's command
queue. If loading fails (logged as `stipple: no host view`), the app runs as
before: keys only, no accessibility. `adb logcat -s stipple` shows
`stipple: host view installed` when it works.

### Android 7

Android 7.0 and 7.1 (API 24 and 25) have no `InMemoryDexClassLoader`. There
each dex is written under `Context.getCodeCacheDir()`, as
`code_cache/stipple/classes.dex` (and `network.dex`), and loaded with
`DexClassLoader`, whose `optimizedDirectory` is `code_cache/stipple/opt/`.
The first start compiles each (`dex2oat`, 25 to 50 ms each on the emulator);
later starts load what it wrote, and a file that's missing, stale or damaged
is made again. Android empties the code cache when the app or the system is
updated, and backups leave it out.

The two directories must differ. Android 7's runtime names its compiled
output after the dex file (`opt/classes.dex`), and up to Stipple 0.0.11 both
were the app's `files` directory: the runtime created its output over the
dex, `dex2oat` read an empty file (`Failed to read magic number from dex
file`, then `Failed execv(/system/bin/dex2oat ...`), the runtime removed the
output it couldn't make, and no class loaded (`can't load
Lorg/stipple/android/HostView;`). So there was no host view (input
connection, accessibility), no network watch, and no results fragment: a
permission request or an activity started for a result was answered at once,
without asking.

Android 7's original Noto Color Emoji predates several sequences in the
demo, including England's flag and the technologist. On older systems
the demo reports the appearance of known newer sequences when
`Font::has_emoji` finds no joined form. It still checks that the sequence
draws within its bounds and takes one caret step. API 30 and newer keep
the strict appearance checks for the entire sample set.

Checked on local API 24 and API 25 emulators (`default`, x86_64, December
2026), where the old build fails as above and the new one logs `host view
installed` and `network callback registered`:

- `test-on-device.sh` with `STIPPLE_ANDROID_QUICK=1` passes (the tap, the
  accessibility nodes, Back, the lifecycle and the memory trim, scheduled
  notifications). Its orientation and keep-awake checks don't find their
  lines in Android 7's `dumpsys`, which prints the window's flags as a
  number (`fl=#81810180`, `FLAG_KEEP_SCREEN_ON` among them); they aren't
  fatal there (no `STIPPLE_ANDROID_SCREEN_STRICT`).
- Typing, by the full script's steps run by hand: the input connection is
  created, its self-test leaves `Stipple日本!` in the field, and the barcode
  field's Done key submits it.
- `examples/intentresult/test-on-device.sh` passes every part: the VPN
  consent dialog comes up, Cancel is 0, and OK after the activity was
  recreated under it is -1.
- A permission prompt: `cameraview`'s *Allow the camera* brings up the
  system's dialog, and its Allow reaches the callback as `Granted`.
- The network, by `test-network.sh`'s steps run by hand, since `svc wifi` and
  `svc data` need root on Android 7 (`adb shell su 0 svc wifi disable` on
  the emulator): Wi-Fi off is cellular, metered, a new generation; mobile
  data off too is offline; Wi-Fi on again is Wi-Fi. Android 7's Data Saver
  only exempts the app in front if it holds `android.permission.INTERNET`,
  which androiddemo doesn't: over mobile data it's cut off, and reported
  offline. With the permission added (tried on API 25) it stays online with
  `constrained=true`, as on later releases.

Run again later that month, one launch on a local API 24 emulator
(`default`, arm64): `host view installed` and `network callback
registered` in the log, both dex files compiled by `dex2oat` into
`code_cache/stipple/opt/`, no `can't load`; the scripts self-test (see
[Fonts](#fonts)) passed there too.

Not run on Android 7: `test-input.sh` (its drags use `adb shell input
motionevent`, which Android 7 doesn't have; one slow `input swipe` from the
greeting gave the same `lifted drag started` and `drop read` lines as on API
34), the rest of the full `test-on-device.sh` (the pickers, process death),
`test-services.sh`, `test-drag-apps.sh`, the camera itself (the emulator
lists no lens there), and a real device.

## The app's own Java classes

Android instantiates some classes by the name the manifest gives: a
`Service` (a `VpnService`, a foreground service), a `TileService`, a
`BroadcastReceiver`, an app widget provider. Those can't come from a dex
written at run time, so an app ships them in the APK: `cargo-stipple`
compiles its Java sources (`android.java`) or adds prebuilt dex files
(`android.dex`), and merges a manifest fragment (`android.manifest-fragment`)
declaring them into the manifest it writes, with the resources they use
(`android.res`: an app widget's layout, compiled with `aapt2`, with an `R`
class) and the Android libraries they're written against
(`android.libraries`: AARs and jars, their manifests, resources and classes
merged in as Gradle would); see
[packaging.md](../packaging.md#the-apps-own-java-classes-and-components).
[`examples/androidservice`](../../examples/androidservice) has a `Service`,
a `BroadcastReceiver` and an app widget calling into Rust, and
`examples/androidservice/test-on-device.sh` checks them on an emulator
(CI packages it and runs it on API 34 and API 30, required);
`package-libraries.sh` packages it with androidx.startup's AAR, whose
provider runs an initializer of the app's (CI packages it so and runs it on
API 34, required). Since Android 12 the system lists an app widget's
provider as the package is installed but parses its provider info only when
a host first asks for it (the launcher, a moment later), so the script
waits for the parsed info in `dumpsys appwidget` rather than reading it
once.

**Reaching the Rust code.** The classes call into the app's library, the
same `.so` the `NativeActivity` runs: a static initializer loads it with
`System.loadLibrary("<lib-name>")` (the `[lib]` name, without `lib` and
`.so`), and `native` methods are bound either way JNI allows:

- **By name**: `static native String ping(String text)` in
  `com.example.app.PingReceiver` is the library's exported
  `Java_com_example_app_PingReceiver_ping(env, class, text)` (an
  `#[unsafe(no_mangle)] pub unsafe extern "C" fn`; `_` in names is `_1`,
  see the JNI specification).
- **With `RegisterNatives`** from the library's `JNI_OnLoad`, which the VM
  calls when a Java class loads the library with `System.loadLibrary`, once
  per class loader; `FindClass` there uses the class loader of the class
  that loaded it, so it finds the app's classes. `JNI_OnLoad` must return
  the JNI version it needs (`JNI_VERSION_1_6`).

**Stipple doesn't define `JNI_OnLoad`**, so the app's own is the only one in
the library and the linker has nothing to clash with. Stipple's own
classes find their natives by name (`Java_org_stipple_android_*`), or bind
them with `RegisterNatives` when the backend loads its run-time dex; it keeps
the `JavaVM` from its own entry points (see
[Calling Android APIs yourself](#calling-android-apis-yourself)). Note that
`JNI_OnLoad` doesn't run when the `NativeActivity` loads the library (it does
that with `dlopen`): only when a Java class calls `System.loadLibrary`, which
Stipple's own `Alarm` receiver, `Files` provider and `Link` activity also do.
Code that must run once whatever starts the process belongs in a
`std::sync::Once` called from each entry point.

**There may be no activity.** Android starts the app's process for whichever
component it needs: a service started at boot, a broadcast, a tile, a
provider queried by another app. Then `ANativeActivity_onCreate` hasn't
run, and perhaps never will in that process:
`android::start` hasn't been called, there is no `App`, window or UI thread,
and `println!` doesn't reach logcat yet (Stipple sends stdout there when its
activity starts; log through liblog's `__android_log_write` instead, as the
example does). The app's `JNI_OnLoad` and native methods must work without
any of it, and keep what they share with the UI (the VPN's state, say) in
their own statics or files. Stipple's own JNI (`platform::secure_store()`,
`platform::android::application_context()`, `run_on_ui_thread`) needs the
`JavaVM` there, which it only finds by itself from Android 12: hand it over
from `JNI_OnLoad` with `platform::android::set_java_vm(vm)` (see
[Without an activity](#calling-android-apis-yourself)). If the activity
starts later, it runs in the same process. Native methods run on the thread Java calls them on (a component's
callbacks are on the process's main thread, the activity's too); the
`JNIEnv` they get is only good on that thread and for that call.

## Input methods

The host view's `InputConnection` gives the keyboard a document to read and
edit, so composing keyboards (Japanese, Chinese, Korean), emoji, Gboard's
suggestions and autocorrect work as in any Android app:

- `setComposingText` is the preedit (`Ime::Preedit`), `commitText` and
  `finishComposingText` commit (`Ime::Commit`), `deleteSurroundingText` (and
  its code-point variant) is `Ime::DeleteSurrounding`. `setComposingRegion`,
  which keyboards send to compose an existing word again, records a range
  without changing the field or moving its caret. The keyboard can finish
  without editing, or replace the range with its next preedit or commit.
  The connection declines regions that split a grapheme or reach past
  the document. Gboard can mark a word after Backspace removes an adjacent
  emoji, then send a second range using the old caret. Rejecting that
  range keeps the original word marked for the next edit.
  `setSelection` inside the preedit moves its caret or selection. Moving
  outside it commits the displayed text and keeps its range marked for
  replacement, so the next commit still replaces the marked word. The
  keyboard can query either end of a reversed selection. Both endpoints
  snap to grapheme boundaries. `commitText` and `setComposingText` honor
  `newCursorPosition` in UTF-16 units, including zero (the start of the
  replacement) and negative positions before it.
- **Dead keys.** A hardware keyboard's dead key (a
  `KeyCharacterMap` value with `COMBINING_ACCENT`, as Alt+E is in the
  Generic layout) shows its accent as the preedit, and the next key commits
  what `KeyCharacterMap.getDeadChar` composes (`é`), as Android's own text
  fields do; see
  [ime.md](../ime.md#dead-keys-on-mobile-hardware-keyboards).
- Keys typed on a hardware keyboard (or with `adb shell input`) arrive as keys
  whether or not an input method is connected. A key typed while the input
  method composes commits the composition first. Until the field handles
  the key, the backend ignores caret positions computed from old text.
- `getTextBeforeCursor`, `getTextAfterCursor`, `getSelectedText` and
  `getCursorCapsMode` read the field's text (`ImeState`, with the composition
  inserted at the caret), in UTF-16 units as Java counts them. The backend
  updates its copy as soon as the keyboard edits it, before the field has
  run, and takes the field's word for it once the edits are in. Android
  gets the updated selection and composing span after a keyboard edit.
  Nested `beginBatchEdit` calls defer this until the last `endBatchEdit`.
- `getExtractedText` returns a plain-text window around the selection.
  `startOffset` locates the window in the document, with both selection
  endpoints relative to it. A keyboard requesting monitoring gets
  `updateExtractedText` after edits and selection changes. The window
  includes the marked text, honors `hintMaxChars` where possible and is
  capped at 65,536 UTF-16 units. Requests in a password field or for a
  selection larger than that cap return no text. Stipple still requests
  inline editing in landscape.
- `requestCursorUpdates` supplies the insertion marker for candidate
  placement. The keyboard can request one update, monitor changes or do
  both. The marker follows the shaped line, including its baseline and
  direction, as the selection moves or the field scrolls. The anchor
  includes the UTF-16 selection and composing text (up to 64 KiB). Both
  Android method signatures accept the insertion marker filter. Other
  filters and updates for password fields are declined.
- `EditorInfo.inputType` and `imeOptions` come from the focused field's
  [keyboard hints](../text-editing.md#keyboard-hints) (`InputKind::Number`
  is `TYPE_CLASS_NUMBER`, `EnterAction::Go` is `IME_ACTION_GO`, ...); a
  field with other hints restarts the input method.
- The keyboard's action key presses Enter (Done, Go, Search, Send, and Next
  on a field that asked for Next, which then moves focus on), Tab (Next on
  one that didn't) or Shift+Tab (Previous); its Select all / Cut / Copy /
  Paste are the usual shortcuts. Keys it sends as key events (Backspace, Enter on most
  keyboards) arrive as keys; a key typed while it composes commits the
  composition first.
- The field's focus restarts the input method (`restartInput`); caret and
  text changes it didn't make are reported with `updateSelection`.
- A password field gets a password `inputType` (a number password with
  `InputKind::Number`) and `IME_FLAG_NO_PERSONALIZED_LEARNING`, so the
  keyboard shows no suggestions and learns nothing; its text isn't shared.
- **The soft keyboard's height** (`getInsets(ime())`, the system window
  insets before Android 11) is `cx.keyboard_inset()`, edge to edge or not:
  the App lays the view out above it and scrolls the focused field into view
  (see [text-editing.md](../text-editing.md#the-on-screen-keyboard)). The
  content rectangle itself doesn't shrink for it. Logged as
  `Stipple Android: keyboard inset N`.
- **The edit menu**, over a field's selection after a long press or a double
  tap (see [text-editing.md](../text-editing.md#editing-with-a-finger)), is
  the system's floating toolbar on Android 6 and later. Stipple calls
  `startActionMode(callback, TYPE_FLOATING)` on the host view. It assembles
  an `ActionMode.Callback2` at run time and loads it from the code cache
  on Android 6 and 7 or from memory on newer systems. `onPrepareActionMode`
  adds the items the App's menu offers, titled with `android.R.string.cut`,
  `copy`, `paste` and `selectAll`; `onGetContentRect` points it at the
  selection; `onActionItemClicked` hands the pick to the App
  (`Event::EditAction`). Logged as `stipple: edit menu shown: ...`,
  `picked ...` and `closed`. Before Android 6 the App draws its own menu.
  CI's emulator script long-presses the name field and clicks the menu's
  Copy, and another app then reads the selected word from the clipboard
  ("Stipple": a Latin word ends where the Han text after it begins), on
  API 34, 33 and 30. The same check passed on an API 24 emulator locally.
  The toolbar is a window of its own, which
  `uiautomator dump` doesn't read (it reads the active window only), so the
  click comes from an accessibility service of the probe's APK
  (`.github/a11y/android/src/org/stipple/a11yprobe/Menu.java`): it asks for
  every interactive window (`flagRetrieveInteractiveWindows`), and on
  `am broadcast -a org.stipple.a11yprobe.CLICK --es text Copy` finds the
  item among their node trees (`getWindows()`) and clicks it, looking again
  for up to five seconds while none has it (right after the service
  connects, the list of windows can come empty).

`stipple::platform::backend::android::input_connection_self_test()` drives
the focused field's connection as a keyboard would and logs what it reads
back; `androiddemo` runs it in CI, which has no composing keyboard to type
with.

## Accessibility

The node provider gives TalkBack (and `uiautomator`, and other services) a
virtual view per node of the accessibility tree, whose id is the node's while
it lives (by its [identity](../accessibility.md#identity): a row inserted
above it leaves it the id TalkBack's focus is on): the role as the closest
Android widget's class (a button reads as `android.widget.Button`, a field as
`EditText`, text as `TextView`, a checkbox as `CheckBox`...), the name as its
text (or a container's content description), its state (focused, selected,
checked, editable, password) and its bounds on screen. Actions: accessibility
focus, click (a press of the pointer at the node's middle, then the pointer
let go, as a finger's tap ends), focus and select (the same press), scroll
forward and backward on any scroll container whose content overflows
(a page, as a wheel over it, sideways for a horizontal strip; each offered
only while it can go that way), scroll up, down, left and right (the
directional actions, API 23 and later, as `ScrollView` and
`HorizontalScrollView` offer them: a table scrolling both ways takes left
and right for its columns), show on screen (`ACTION_SHOW_ON_SCREEN`,
API 23 and later, on a node inside a container that scrolls: it is scrolled
into view), set text (a press, select all, then type). A scroll bar has its
`RangeInfo` (its container's offset, 0 to the largest) and its state
description (the percentage, API 30 and later), and is set with
`ACTION_SET_PROGRESS` (API 24 and later) or stepped a page with scroll
forward and backward, each scrolling its container there. A click, focus or
select on a node scrolled out of view scrolls it into view first and
presses it there (`platform::access::reveal`). A press, not a finger: a list
gliding from a fling takes it as a press of its row, where a finger would
only stop the list. The provider's `performAction` runs on Android's main
thread, which only decides whether the action applies; the node's identity
goes to the UI thread, which works out where to press (or scroll, or set a
slider) as it takes the action, from the tree of the frame it drew last, so
a list that glided on in between is pressed where the row is now, and a
node gone by then is pressed nowhere. Changes to
the tree send `TYPE_WINDOW_CONTENT_CHANGED`, a moved focus
`TYPE_VIEW_FOCUSED`, a container that scrolled `TYPE_VIEW_SCROLLED` (with
its scroll x and y and their largest, in pixels, and how far it moved, API
28 and later, as a `ScrollView`'s), and a scroll bar that moved what a
`SeekBar` sends as its progress moves: `TYPE_WINDOW_CONTENT_CHANGED` with
`CONTENT_CHANGE_TYPE_STATE_DESCRIPTION` (API 30 and later),
`TYPE_VIEW_SELECTED` before. A hovering finger (TalkBack's explore by
touch) goes to the host view, which announces the node under it. The host
view's own node (the window) isn't focusable to accessibility, though the
view takes input focus: TalkBack folds the text of a focusable node's
children that can't act into that node, so its labels would get no stops.

```sh
adb shell uiautomator dump /sdcard/ui.xml && adb shell cat /sdcard/ui.xml
```

CI also drives the app through an accessibility service standing in for
TalkBack (`.github/a11y/android`); see
[accessibility.md](../accessibility.md#android).

lists the nodes; it is what CI checks.

## File pickers

`dialog::open_file_contents` and `dialog::save_file_contents` (or
`save_file_contents_then`, to hear whether the bytes were written) use the
Storage Access Framework, as Android apps are meant to: there are no paths,
only documents an app may read or write.

- **Open** starts `ACTION_OPEN_DOCUMENT` (`CATEGORY_OPENABLE`), filtered by
  `FileDialog::accept` turned into MIME types (`".txt,image/*"` offers
  `text/plain` and `image/*`; an extension Stipple doesn't know stands for
  `application/octet-stream`). The picked document's `content:` URI is opened
  with `ContentResolver.openFileDescriptor` on a thread of its own (a cloud
  provider may download it first), read, and passed to the callback with its
  display name.
- **Save** starts `ACTION_CREATE_DOCUMENT` with `FileDialog::file_name` as
  the suggested name (`Untitled` if empty) and its extension's MIME type; the
  bytes are written to the created document.

Both answer later, from the event loop, as on the web: the call returns at
once, and the callback runs once the picker closes (with `None` / `false` if
it was cancelled). The picker is started from the `Results` fragment (see
[run-time classes](#run-time-classes)). If the process is killed while the
picker is up, the activity comes back without the request; the callback is
gone with the old process. `open_file`, `save_file` and `pick_folder` return
`None`.

`dialog::pick_folder_then` starts `ACTION_OPEN_DOCUMENT_TREE` the same way;
once the user has chosen a folder and allowed access, the callback gets a
`Folder` with no path but a `content:` `uri()`: a document tree, whose
documents it lists (`entries`: `DocumentsContract`'s child documents,
queried through the `ContentResolver`), reads and writes by name
(`openFileDescriptor`, `"r"` and `"wt"`; a new file through
`DocumentsContract.createDocument`, typed from its extension), and whose
subfolders it opens and makes. Its calls block and work from any thread
(the tree keeps global references and attaches the thread). The grant lasts
while the app runs; it isn't made persistable
(`takePersistableUriPermission`) for the next launch yet. Android 11 and
later don't let the user pick the storage's root or `Download` itself.

CI drives DocumentsUI through `uiautomator` on its emulator: it picks a file
pushed to Downloads and checks the app read it, backs out of another (the
callback hears `None`), saves one and reads it back with `adb shell cat`, and
kills the process under the picker to check the activity comes back.

## Notifications

`platform::notify` posts through `NotificationManager`, on a channel of the
app's (`stipple`, made on Android 8 and later). On Android 13 and later it
needs the `POST_NOTIFICATIONS` runtime permission, which the manifest must
declare:

```xml
<uses-permission android:name="android.permission.POST_NOTIFICATIONS"/>
```

The first `notify` without it shows the system's prompt; the notification
waits for the answer, and later calls fail once it's refused. See
[os-integration.md](../os-integration.md#notifications). CI refuses the prompt
on its emulator, checks the next `notify` fails, grants the permission with
`adb shell pm grant` and finds the notification in `dumpsys notification`.

### Scheduled notifications

`platform::schedule_notification` sets an `AlarmManager` alarm (exact where
the app may: Android 6 to 11, or with `SCHEDULE_EXACT_ALARM` granted on 12, or
`USE_EXACT_ALARM` on 13 and later; otherwise inexact, which the system may
delay by some minutes). When it goes off, a broadcast receiver posts the
notification. Which receiver depends on the APK:

- **With nothing added**, the backend registers a receiver at run time (a
  class of its run-time dex). It hears the alarm while the app's process
  lives, including in the background, but not once the system ended it.
- **With the `Alarm` receiver**, the notification shows whatever became of the
  process: the system starts it for the receiver, whose class (in the APK's
  `classes.dex`) loads the app's library and calls into Stipple. It also sets
  the alarms again after a reboot, which loses them. Write the dex with
  `stipple::platform::android_receiver_dex(lib_name)` (from a build script
  or any host program; `build-apk.sh` writes it through a test), add it to the
  APK as `classes.dex` (`aapt add base.apk classes.dex`), and declare it:

```xml
<uses-permission android:name="android.permission.RECEIVE_BOOT_COMPLETED"/>
<!-- optional: exact alarms -->
<uses-permission android:name="android.permission.SCHEDULE_EXACT_ALARM" android:maxSdkVersion="32"/>
<uses-permission android:name="android.permission.USE_EXACT_ALARM"/>
<application ... android:hasCode="true">
  ...
  <receiver android:name="org.stipple.android.Alarm" android:exported="false">
    <intent-filter>
      <action android:name="android.intent.action.BOOT_COMPLETED"/>
      <action android:name="android.intent.action.MY_PACKAGE_REPLACED"/>
    </intent-filter>
  </receiver>
</application>
```

(`USE_EXACT_ALARM` is meant for alarm and calendar apps; Google Play reviews
it. Leave both out for inexact alarms.)

The backend keeps what's scheduled in `stipple-notifications.txt` in the app's
files directory, since `AlarmManager` can't list its alarms: for
`pending_notifications`, and to set the alarms again when the app starts.
Force-stopping the app (Settings, `am force-stop`) cancels its alarms, as
Android does for every app.

Tapping a scheduled notification is reported with its id
(`App::on_notification_tapped`). How it gets there depends on the manifest
too:

- **With nothing added**, the tap opens the app's launch intent with the id in
  it, which Stipple reads when the tap *starts* the activity. While the
  activity is alive, the tap only brings it to the front: `NativeActivity`
  doesn't pass `onNewIntent` on, so which notification it was isn't known.
- **With the `Tapped` activity** (a class of the same `classes.dex`), every
  tap is reported, the activity alive or not: the tap opens `Tapped`, which has
  no window, reports the id, brings the app's activity forward with its launch
  intent (or starts it, the event loop finding the tap queued) and finishes at
  once. The app's own activity stays a plain `NativeActivity`; declare `Tapped`
  next to the receiver:

```xml
<activity android:name="org.stipple.android.Tapped" android:exported="false"
    android:taskAffinity="" android:excludeFromRecents="true" android:noHistory="true"
    android:theme="@android:style/Theme.NoDisplay"/>
```

(`taskAffinity=""` gives it a task of its own, out of Recents, so it never
becomes the root of the app's task.)

Each scheduled notification is in an app group of its own, so Android doesn't
bundle it with the app's other notifications under a summary of the system's,
whose tap would open the app without saying which notification it was.

## URLs that open the app

`App::on_open_url` hears the app's custom schemes and verified App Links
(`url-schemes` and `associated-domains` in cargo-stipple's manifest). They
arrive as `ACTION_VIEW` intents, which a `NativeActivity` only sees when one
starts it (no `onNewIntent`), so the intent filters go on
`org.stipple.android.Link`, a windowless activity in the same `classes.dex`
as `Alarm` and `Tapped`: it hands its intent's URL to the app, whatever
runs, brings the app's activity forward (or starts it: the event loop finds
the URL queued, and delivers it after the restored state) and finishes. The
app's own activity stays a plain `NativeActivity` with its standard launch
mode, so nothing else changes. `adb logcat -s stipple` shows `stipple: opened
with "..."`. The manifest entry and the server's `assetlinks.json` are in
[os-integration.md](../os-integration.md#urls-that-open-the-app). Check one
with:

```sh
adb shell am start -a android.intent.action.VIEW -d 'myapp://callback?code=1'
adb shell pm get-app-links com.example.app      # App Links: verified or not
```

`examples/androiddemo/test-open-url.sh` does it cold, warm and from the
background (its manifest claims `stipple-demo`).

## Permissions and the camera

`platform::permission` maps each permission to the manifest's
(`CAMERA`, `RECORD_AUDIO`, `POST_NOTIFICATIONS`, `READ_MEDIA_IMAGES` or
`READ_EXTERNAL_STORAGE`, `ACCESS_FINE_LOCATION` / `ACCESS_COARSE_LOCATION`),
checks it with `checkSelfPermission` and asks with `requestPermissions` from
the same headless fragment the pickers use, whose
`onRequestPermissionsResult` brings the answer back (a `NativeActivity` has
none), so `request`'s callback hears it: the place to do what waited for the
permission (post a foreground service's notification again, which stays
hidden if it was posted before `POST_NOTIFICATIONS` was granted). Declare
each one asked for:

```xml
<uses-permission android:name="android.permission.CAMERA"/>
```

A permission that isn't granted is `NotDetermined` until the user has
answered a prompt for it and `Denied` after (Stipple writes the answered ones
down, in `stipple-permissions-asked` in the app's files directory, since
Android doesn't tell the two apart); a request that was interrupted without
an answer leaves it `NotDetermined`. `Permission::Notifications` is
`POST_NOTIFICATIONS` from Android 13, and also follows the app's notification
switch in the settings (`areNotificationsEnabled()`): granted but switched
off is `Denied`. The switch is only read once the permission is granted,
since Android 13 reports it off on an app that never asked; before Android
13, where there is nothing to ask, it alone decides. `androiddemo`'s *Notify*
logs the status and asks through `permission::request`;
`test-on-device.sh` requires `NotDetermined` on a fresh install and `Denied`
from the callback once the prompt is refused.

`stipple::camera` uses Camera2 through the NDK (`libcamera2ndk.so`, with
`libmediandk.so`'s `AImageReader` for the frames, both loaded at run time):
no Java, Android 7 (API 24) and later. `examples/cameraview` builds as an APK
with `STIPPLE_APK_EXAMPLE=cameraview_android
STIPPLE_APK_MANIFEST=examples/cameraview/AndroidManifest.xml
examples/androiddemo/build-apk.sh`. See [camera.md](../camera.md).

## Audio focus

Sound plays through AAudio ([audio.md](../audio.md)). While an output is
open and the app is in the foreground, the backend holds the audio focus for
it: `AudioManager.requestAudioFocus` with an `AudioFocusRequest` (Android 8
and later; the stream form with `STREAM_MUSIC` before), with the usage and
gain of the app's [session kind](../audio.md#the-audio-session)
(`audio::session::set_kind`; `SessionKind::Ambient` asks for none). It is
given back (`abandonAudioFocusRequest`) when the app goes to the background
or closes its outputs.

| The listener hears | The session |
|---|---|
| `AUDIOFOCUS_LOSS_TRANSIENT` (a call, an alarm) | `Interruption::Began`; the stream is paused |
| `AUDIOFOCUS_LOSS` (another app plays) | `Began`; paused, and the focus given back. It is asked for again when the app returns to the foreground or calls `session::resume()` |
| `AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK` | `Ducked`; the mix turned down to the policy's `duck` |
| `AUDIOFOCUS_GAIN` | `Unducked` and `Ended { should_resume: true }`; the stream started again |
| a refused request | as `AUDIOFOCUS_LOSS` |
| `ACTION_AUDIO_BECOMING_NOISY` | `OutputRemoved`; a `Media` session's mixers pause |

Nothing is needed in the manifest. `adb logcat -s stipple` shows each step
(`audio focus granted (Game)`, `audio focus change -2 (transient loss)`,
`audio session: output stopped`), and `adb shell dumpsys audio` the focus
stack and the AAudio player's state.
Lampwick (`gamedemo_android`) was played for a minute on the emulator
(API 34, December 2026; started with `-audio none`, which leaves the guest
its output device and sends nothing to the host, so nothing was heard): the
stream opened and started (`AAudioStream_requestStart` returned 0, the
focus granted as `Game`), and `adb shell dumpsys media.audio_flinger`
showed its track active at 48 kHz stereo with no underrun (the track's
count and the mixer's both 0). Not yet listened to on a phone.
`examples/audiodemo/test-on-device.sh audiodemo.apk` checks them on an
emulator with an incoming call (`adb emu gsm call`); build the APK with
`STIPPLE_APK_EXAMPLE=audiodemo_android
STIPPLE_APK_MANIFEST=examples/audiodemo/AndroidManifest.xml
examples/androiddemo/build-apk.sh x86_64 audiodemo.apk`. It passed on an API
34 emulator; the request form below Android 8 wasn't run.

## Media session

`platform::MediaSession` is an `android.media.session.MediaSession` (made
with the application context, active while it lives), its callback
`org.stipple.android.MediaCallback`, a `MediaSession.Callback` from a dex of
its own whose `onPlay`, `onPause`, `onSkipToNext` and the rest are native
and run on the main looper. The media keys and Bluetooth's commands reach
it, focused or not. See [media-session.md](../media-session.md).

It also posts a `Notification.MediaStyle` with the session's token, which
shows it in the notification shade and on the lock screen: the title,
artist, album and artwork, and a button for each command offered. It's on
a channel of its own (`stipple-media`, "Media playback", low importance),
public on the lock screen, ongoing while it plays, and cancelled when the
session is dropped. From Android 13 the system draws the controls from the
session (its metadata, `PlaybackState` and actions) and calls its callback;
before, the notification's buttons broadcast `org.stipple.media.PLAY`,
`.PAUSE`, `.NEXT` and the rest to the run-time `Receiver`, registered (not
exported) for them. A media session's notification needs no
`POST_NOTIFICATIONS`.

While it plays, the session can keep the app in the foreground with
Stipple's `org.stipple.android.MediaPlayback` service, of type
`mediaPlayback`, when the manifest declares it:

```xml
<uses-permission android:name="android.permission.FOREGROUND_SERVICE"/>
<uses-permission android:name="android.permission.FOREGROUND_SERVICE_MEDIA_PLAYBACK"/>
  ...
    <service android:name="org.stipple.android.MediaPlayback" android:exported="false"
        android:foregroundServiceType="mediaPlayback"/>
```

The class is in the APK's `classes.dex` (below; `android:hasCode="true"`),
and `cargo-stipple` writes all of it with `media-playback = true`. Without
it, Android may freeze or end the app once it's in the background, and its
session with it; see
[media-session.md](../media-session.md#android-in-the-background).

`adb logcat -s stipple` shows `media session active`, `media playback
service: declared` (or why not), `media playback service in the
foreground` and `stopping`, `media command Next`, and `media notification
removed` / `media session released` at the end; `adb shell dumpsys
media_session`, `dumpsys notification --noredact` and `dumpsys activity
services <package>` show the rest. `examples/mediasession` builds for
Android as `mediasession_android`:

```sh
STIPPLE_APK_EXAMPLE=mediasession_android \
  STIPPLE_APK_MANIFEST=examples/mediasession/AndroidManifest.xml \
  bash examples/androiddemo/build-apk.sh x86_64 mediasession.apk
adb shell setprop debug.stipple.mediasession play   # its flags: --play
```

CI runs `.github/scripts/media-session-android.sh` on it, on trial, on API
34 and 30 emulators: the session and the notification read back, the media
keys dispatched to it (`cmd media_session dispatch play-pause`) in the
foreground and the background, the service in and out of the foreground.

## Video

`stipple::video` decodes H.264 and HEVC with `MediaCodec` through the NDK
(`libmediandk.so`, loaded at run time; no Java, no permission) and plays a
file's sound through AAudio: see [video.md](../video.md).
`examples/videoplayer` builds as an APK with
`STIPPLE_APK_EXAMPLE=videoplayer_android STIPPLE_APK_FEATURES=video,audio
STIPPLE_APK_MANIFEST=examples/videoplayer/AndroidManifest.xml
examples/androiddemo/build-apk.sh x86_64 videoplayer.apk` (add `gl` or
`vk` to the features for a GPU renderer). Its bundled clip starts with the
app, looping, and `adb logcat -s stipple` shows what plays it and a line
per second played:

```
videoplayer: MediaCodec decodes it, PhysicalSize { width: 320, height: 180 }, 4s long, sound: Plays { codec: "opus" }
videoplayer: frame 2.000 s, playing volume 1.00, run 2.420 s, output asked for 2.400 s (0 underrun frames, 1 voices)
```

Run on the emulator (API 34 `google_apis` x86_64, December 2026, headless
with SwiftShader and `-audio none`), on the CPU renderer and with GLES:
the clip decoded by `MediaCodec` (the emulator's own
`c2.goldfish.h264.decoder`) and drawn, its Opus track an active AAudio track at 48 kHz stereo with no
underrun (`dumpsys media.audio_flinger`; `dumpsys audio` lists the
player as `AAudio`, started, `USAGE_GAME`), the audio focus granted (as
`Game`, the default session kind), the picture a second further on for
each second of sound the output asked for, and pause, mute, volume and
seeks through `adb shell input tap`. `videoplayer --selftest`, the
example built for `x86_64-linux-android` and run from `adb shell`, passed
(MPEG-2 in software, H.264 through `MediaCodec`). Not run: a phone, a
hardware decoder, HEVC, Vulkan, and what an interruption (a call) does to
a playing video; nothing was listened to.

## HDR output

`App::hdr(true)` (with `gl` or `vk`, the GPU renderer) shows HDR video as
HDR on a display that says it is HDR (`Display.isHdr()`, Android 8 and
later): the main thread sets the window's color mode to HDR
(`Window.setColorMode(ActivityInfo.COLOR_MODE_HDR)`) and the renderer
presents half floats in extended sRGB, a PQ or HLG picture's highlights
past SDR white at the display's headroom, everything else as in SDR.
Vulkan makes the swapchain `R16G16B16A16_SFLOAT` in
`EXTENDED_SRGB_NONLINEAR` (or `EXTENDED_SRGB_LINEAR`, decoded by a last
pass), through `VK_EXT_swapchain_colorspace`; OpenGL ES makes the window
surface with a half-float config in scRGB (`EGL_EXT_gl_colorspace_scrgb`,
else `_scrgb_linear`), its context made without a config
(`EGL_KHR_no_config_context`). The headroom is, on Android 14 and later,
the display's HDR/SDR ratio (`Display.getHdrSdrRatio()`), followed with
`registerHdrSdrRatioChangedListener` (a `java.util.function.Consumer`
proxy on the run-time `Invoke` handler) so a change redraws the frame;
before, the display's desired peak (`HdrCapabilities`) over 203 cd/m²,
or twice SDR white. The display is read when a window comes and when the
configuration changes. Where a piece is missing (an extension, a format
the surface takes), or the window is translucent, the frames stay SDR.
None of it has run on an HDR phone (the emulator's display is SDR, so
CI's runs draw SDR): the choices are tested as plain functions on every
host, the rest compile-checked. See [video.md](../video.md#hdr-output).

## Translucent windows

`App::transparent(true)` makes the activity's window translucent at run
time (`Window.setFormat(PixelFormat.TRANSLUCENT)`; `NativeActivity` asks for
an opaque one) and shows the wallpaper behind it (`FLAG_SHOW_WALLPAPER`):
wherever the app paints with less than full alpha, the wallpaper shows. The
window's buffers are `RGBA_8888`, premultiplied; a Vulkan swapchain keeps
the alpha (`compositeAlpha` `INHERIT`), as does an EGL config with alpha.
Under a translucent theme in the manifest (`android:windowIsTranslucent`)
the activity below shows instead of the wallpaper. `App::blur(true)` blurs
it on Android 12 and later (`Window.setBackgroundBlurRadius`) where the
device blurs across windows. `examples/glass/android.rs` (`glass_android`)
is the glass example as an APK; `examples/glass/test-android.sh` compares
its CPU and GPU frames on a device. Run by hand on the emulator (API 34):
the same background over the wallpaper on the CPU, with Vulkan and with
OpenGL ES; CI's run of it is required. The blur wasn't checked (the
emulator has no cross-window blur).

## Share sheet and haptics

`platform::share` sends an `ACTION_SEND` (`ACTION_SEND_MULTIPLE` for several
files) through `Intent.createChooser`, started from the results fragment; the
chooser's `IntentSender` tells the run-time receiver which target was picked
(`ShareOutcome::Shared`), and its closing without one is `Cancelled`. Files
need `content:` URIs another app may read: without a `FileProvider` (a Java
class), Stipple puts them in `MediaStore`'s Downloads (Android 10 and later,
no permission needed), where they stay; before Android 10 only text and URLs
are shared. `platform::haptic` calls `View.performHapticFeedback` on the host
view, which needs no permission and follows the user's touch-feedback
setting.

CI's emulator opens the chooser with a file and backs out of it, plays a
haptic, then schedules a notification, sends the app to the background and
ends its process: the `Alarm` receiver must post it (`dumpsys notification`),
and tapping it must start the app with its id. Then it schedules another and
leaves the app in front: tapping that one, with the activity alive, must
report its id too (through `Tapped`).

## In-app purchases

`platform::store` drives the Google Play Billing Library over JNI: its
classes are looked up in the activity's class loader, its builders called by
name, and its listeners are proxies over the `Invoke` class above, so Stipple
adds no Java, and any library version from 6 to 9 works. The library itself
must be in the APK: a Gradle build adds the dependency (with a `-keep` rule,
as nothing in Java references it); `build-apk.sh` adds it with
`STIPPLE_BILLING=1`, through `tools/android/billing.py`, which dexes the
library and its dependencies into `classes2.dex` and adds what the library
puts in the manifest. Without it, the store answers `Unavailable`. CI checks
that answer in `test-on-device.sh`, then runs the purchase path against a
stand-in for the library (`.github/billing/android/test-billing.sh`). See
[purchases.md](../purchases.md) for the Play Console side and testing.

## Play Games and In-App Review

`platform::game_services` drives Play Games Services v2 and
`platform::request_review` Google Play's In-App Review the same way: their
classes from the activity's class loader, called by name, their `Task`s
heard through an `OnCompleteListener` proxy over the `Invoke` class (the
handler passes `onComplete` on). Both libraries are AARs with resources of
their own, so the APK gets them as libraries: cargo-stipple's
`play-games = true` (with `play-games-app-id`, the
`com.google.android.gms.games.APP_ID` meta-data) and `play-review = true`
fetch them with their dependencies; a Gradle build adds the dependencies
and `-keep` rules. Without In-App Review, `request_review` opens the app's
Play Store page (`market://details?id=…`, or the web page) and answers
`StorePage`; without Play Games, `game_services()` is `Unavailable`.
Build-checked only: neither has run on a device or an emulator. See
[game-services.md](../game-services.md).

## Fonts

`Font::system_default()` is Roboto, from `/system/fonts`. Text in another
script falls back to the family Android's own text would use: the one
`/system/etc/fonts.xml` lists for the script, read by hand
(`src/render/font/fontsxml.rs`), its `compact` design before its `elegant`
one (Noto Naskh Arabic UI, Noto Sans Thai UI, Noto Sans Devanagari UI), and
for Han characters the Noto Sans CJK face of the user's language (`ja`, `ko`,
`zh-Hans`, `zh-Hant`; Simplified Chinese otherwise). A family joins the first
time text needs it; nothing but the directory's file headers is read before
(the 208 files of an emulator: 4 to 12 ms, 128 ms the first time after a
boot). Flags come from
`NotoColorEmojiFlags.ttf` on Android 13 and later. See
[fonts](../fonts.md#a-scripts-family).

`androiddemo` checks this as it starts, on a thread of its own
([`scripts.rs`](../../examples/androiddemo/scripts.rs)), through the
default font: every letter of a line of Thai, Arabic, Hebrew, Devanagari,
Bengali, Tamil and Japanese is a glyph; Thai vowels and tone marks take no
room and are drawn over their consonant, after other marked letters too, a
tone mark over an upper vowel above it and over SARA AM's ring; `。、「」：（）`
are an em wide and `「` is drawn in its own em; Arabic letters join, and a
right-to-left line with a Latin word inside runs the right way; a flag is
one color glyph; Japanese wraps between characters in a narrow box, no
line starting with `。`, `、` or `」`. It logs `androiddemo: scripts
self-test ok`, or `FAILED:` and what failed, with the family each script
found. Its *Scripts* chip shows the same text. `test-on-device.sh`
requires the line, so CI's emulator job does on API 30, 33 and 34, and
saves the page's screenshot as `android-scripts.png`.

Run locally (December 2026, arm64 emulators): `test-on-device.sh`
passed, these two parts with it, in quick mode on API 30 (`google_apis`),
33 and 35 (Pixel 7 Pro, `google_apis_playstore`) and in full mode on API
33, and the self-test passed in one launch on API 24. Each found Noto Sans Thai UI, Noto Naskh
Arabic UI, Noto Sans Hebrew, Noto Sans Devanagari UI, Noto Sans Bengali
UI, Noto Sans Tamil UI, Noto Sans CJK SC (for English, the emulators'
language) and Noto Color Emoji, and for flags Noto Color Emoji Flags on 33
and 35. The screenshots, looked at, show what the self-test checks. On API
33 they first showed some Thai marks stacked on the marks of the letter
before (ที่นี่, เข้าสู่ระบบ, ชื่อผู้ใช้), which is fixed (see
[fonts](../fonts.md#ligatures-and-color-glyphs)). Before that, a screen of
Arabic, Hebrew, Thai, Hindi, Bengali, Tamil, Georgian, Armenian, Amharic,
Khmer, Japanese, Korean, Chinese, Cherokee, Inuktitut, Tifinagh, Syriac,
Javanese, Burmese, Lao, Sinhala and Tibetan text, and a flag, drew letters
in every row on the API 30, 33, 34 and 36 emulators, where Arabic and Thai
were boxes before: a throwaway app looked at by hand. No phone has run
either.

`fonts.xml` is not an API: its header warns against reading it, and on
Android 16 calls it deprecated in favour of `ASystemFontIterator` and
`AFontMatcher` (Android 10 and later), which Stipple doesn't call yet. The
file is still there on Android 16. Where it is missing, or names a file the
device doesn't have (Javanese on the API 30 emulator), the script's family
is searched for among the installed fonts instead. Fonts a system update
put under `/data/fonts`, and a vendor's `fonts_customization.xml`, aren't
read.

## Calling Android APIs yourself

For the Android APIs Stipple doesn't wrap, `stipple::platform::android`
(Android only) hands out what JNI code needs. Stipple has no JNI crate in its
API: the references are raw `jni.h` pointers, to wrap with your own bindings
(the `jni` crate's `JavaVM::from_raw` and `JObject::from_raw`, or calls by
hand as in [`examples/intentresult`](../../examples/intentresult)). Each
function is callable from any thread.

| | What it gives | Who deletes it |
|---|---|---|
| `java_vm()` | The process's `JavaVM*` (`*mut JavaVM`). Attach your threads to it as you need. | Nobody: it lives as long as the process. |
| `set_java_vm(vm)` | Hands Stipple the `JavaVM*` the app's `JNI_OnLoad` got, for a process started without the activity. | — |
| `activity()` | `Option<jobject>`: the current activity, the `NativeActivity`. It changes when Android recreates the activity, and is `None` while there is none (before `onCreate`, after `onDestroy`, in a process started for a receiver or a service). | **The caller**: it's a new global reference each time (`DeleteGlobalRef`). |
| `application_context()` | `Option<jobject>`: the application `Context`, for code that runs without an activity. | Nobody: it's Stipple's global reference, kept for the life of the process. |
| `start_activity_for_result(intent, callback)` | Starts `intent` and calls `callback(result_code, data)` with what `onActivityResult` gets. | The caller keeps its `intent`; `data` is a local reference valid during the callback. |
| `run_on_ui_thread(f)` | Runs `f` on Android's main thread. | — |

`RESULT_OK` (-1) and `RESULT_CANCELED` (0) are `Activity`'s result codes.

**Starting an activity for a result.** Many APIs hand back an `Intent` to be
started for a result: `VpnService.prepare(context)` (the VPN consent dialog;
`null` once the user agreed), `Settings.ACTION_*` screens,
`KeyguardManager.createConfirmDeviceCredentialIntent`,
`MediaProjectionManager.createScreenCaptureIntent`, sign-in flows. A
`NativeActivity` doesn't pass `onActivityResult` on, so
`start_activity_for_result` starts the intent from Stipple's `Results` fragment
(see [run-time classes](#run-time-classes)) with a request code of its own
(bit 30 set, apart from Stipple's own requests), and keeps the callback under
that code. It's `unsafe`: `intent` must be a valid local reference of the
calling thread, or a global reference.

```rust
use stipple::platform::android;

// From any thread, with an `intent` made with your JNI bindings.
unsafe {
    android::start_activity_for_result(intent, |code, data| {
        // On Android's main thread. `data` (the result Intent, if any) is a
        // local reference valid only here.
        if code == android::RESULT_OK {
            // e.g. start the VpnService.
        }
    });
}
```

The callback runs once, on the main thread, attached to the VM. It survives
the activity being recreated meanwhile (a configuration change the manifest
doesn't declare in `android:configChanges`, "Don't keep activities"): the new
activity adds its own `Results` fragment at once in `onCreate` while a request
waits, before the framework delivers results (`onResume`), and the answer
reaches the callback through it. It doesn't survive the process ending
(Android may kill a backgrounded app while the other activity is up): the
callback goes with the old process. When the intent can't be started (no
activity, `ActivityNotFoundException`, a null intent) the callback gets
`RESULT_CANCELED` and `None`. A panic in it is caught and logged.

**The main thread.** `NativeActivity` calls the native callbacks on the Java
main thread, but the `App` runs on Stipple's UI thread, a thread of its own
(the one `main` runs on). Java APIs that must be called on the main thread
(`View`s, `Toast`, `BiometricPrompt`, `new Handler()`) go through
`run_on_ui_thread(f)`, which, as `Activity.runOnUiThread`, runs `f` at once
when called there and otherwise queues it for the main thread's looper (a pipe
it watches). It works without an activity once Stipple has run on the main
thread in the process (the activity's `onCreate`, or the `Alarm` receiver, the
`Tapped` activity or the `Files` provider being created), and returns `false`
before that. To get back to the `App` from there, use an `AppHandle`
(`handle.update(..)`), which is `Send`.

**Without an activity.** A process Android starts for a receiver or a service
(an always-on VPN's `VpnService`, after a reboot) has no activity:
`activity()` is `None`, but `java_vm()` and `application_context()` still
answer, and so does what Stipple does over JNI without a window
(`platform::secure_store()`). The VM is kept from the first of Stipple's entry
points that runs in the process, and from Android 12 asked of
`libnativehelper` (`JNI_GetCreatedJavaVMs`) otherwise; the context is then
`ActivityThread.currentApplication()`.

Before Android 12, when the process starts for one of the app's *own*
components, none of Stipple's entry points has run and it can't find the VM:
`java_vm()` is null, `application_context()` is `None`, the secure store
answers `Unavailable`. The app has the VM, though, from its `JNI_OnLoad` (and
from `GetJavaVM` on any native method's `JNIEnv`), so it hands it over with
`set_java_vm`, once, before using any of that:

```rust
use std::ffi::c_void;
use stipple::platform::android;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn JNI_OnLoad(vm: *mut c_void, _reserved: *mut c_void) -> i32 {
    // The VM this process runs in; null and repeated calls are ignored.
    unsafe { android::set_java_vm(vm) };
    0x0001_0006 // JNI_VERSION_1_6
}
```

`JNI_OnLoad` runs when a Java class loads the library (`System.loadLibrary`
in the service's static initializer), on the thread that loads it: for a
component Android creates, the main thread. Called there, `set_java_vm` also
starts watching the main thread's looper, so `run_on_ui_thread` works from
any thread afterwards (called elsewhere, it only keeps the VM). Do it on
every Android version: it costs nothing where Stipple would have found the VM
anyway. It's `unsafe` because Stipple calls through the pointer: it must be
the process's `JavaVM*`. [`examples/androidservice`](../../examples/androidservice)
does it, and its service, started with no activity, writes and reads the
secure store on a worker thread and runs a closure on the main thread
(`test-on-device.sh`; passed on a local API 30 emulator, where `java_vm()`
was null before the call).

`examples/intentresult` asks for VPN consent this way, and
`examples/intentresult/test-on-device.sh` drives it on an emulator: an intent
nothing handles is answered `RESULT_CANCELED`; the consent dialog backed out
of is 0; the dialog agreed to after the font scale changed under it (which
recreates the activity, as its manifest leaves `fontScale` out of
`configChanges`) is -1, heard by the callback through the new activity; and
`prepare` returns `null` afterwards. CI requires it on the API 34, 33 and
30 emulators; it also passed on local API 24 and 25 emulators
(see [Android 7](#android-7)).

## Building

The app's crate builds as a `cdylib`, under the name the manifest gives:

```toml
[lib]
name = "stipple_android"
crate-type = ["cdylib"]
```

Point Cargo at the NDK's linker for each target:

```sh
rustup target add aarch64-linux-android x86_64-linux-android
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android21-clang"
cargo build --release --target aarch64-linux-android
```

Building only the `stipple` library needs no NDK: nothing links until the cdylib.

## Packaging

For Google Play, [`cargo-stipple android`](../packaging.md) builds every
ABI and writes a signed Android App Bundle (`.aab`) and a universal APK from
a manifest in the app's `Cargo.toml`: launcher icons from one image, the
label in each language, target SDK 35, 16 KB pages, and the upload key from
environment variables. See [packaging.md](../packaging.md). What follows is
what it does underneath, by hand, for one ABI.

The APK needs no Gradle. [`examples/androiddemo/build-apk.sh`](../../examples/androiddemo/build-apk.sh)
does all of this for the demo (`build-apk.sh x86_64 stipple.apk`, or
`arm64-v8a` for a phone). By hand, with the SDK's build tools:

```xml
<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.example.yourapp">
  <uses-sdk android:minSdkVersion="24" android:targetSdkVersion="34"/>
  <application android:label="Your App" android:hasCode="false"
      android:enableOnBackInvokedCallback="true"
      android:theme="@android:style/Theme.DeviceDefault.Light.NoActionBar">
    <activity android:name="android.app.NativeActivity" android:exported="true"
        android:configChanges="orientation|screenSize|screenLayout|smallestScreenSize|keyboard|keyboardHidden|navigation|uiMode|density|locale|layoutDirection">
      <meta-data android:name="android.app.lib_name" android:value="stipple_android"/>
      <intent-filter>
        <action android:name="android.intent.action.MAIN"/>
        <category android:name="android.intent.category.LAUNCHER"/>
      </intent-filter>
    </activity>
  </application>
</manifest>
```

For files dragged out of the app, the manifest also declares the provider
(and `android:hasCode="true"`, with the `classes.dex` below, which holds its
class):

```xml
    <provider android:name="org.stipple.android.Files"
        android:authorities="com.example.yourapp.stipple.files"
        android:exported="false" android:grantUriPermissions="true"/>
```

The authority is the package name and `.stipple.files`. The provider only
reads: a URI names the file's absolute path, and other apps can open only
the URIs a drag granted them. Without it, a long press on a drag source of
files does what it would without one (a context menu), and the log says why.
`cargo-stipple` writes it with `drag-files = true` under
`[package.metadata.stipple.android]`.

```sh
mkdir -p lib/arm64-v8a
cp target/aarch64-linux-android/release/libstipple_android.so lib/arm64-v8a/
aapt package -f -M AndroidManifest.xml -I "$ANDROID_HOME/platforms/android-34/android.jar" -F base.apk
aapt add base.apk lib/arm64-v8a/libstipple_android.so
# optional, for scheduled notifications and their taps (see above), for
# files dragged out of the app and for the media playback service:
# classes.dex from stipple::platform::android_receiver_dex("stipple_android")
aapt add base.apk classes.dex
zipalign -f -p 4 base.apk aligned.apk
apksigner sign --ks your.keystore --out yourapp.apk aligned.apk
```

`lib_name` must match the library's name, without its `lib` prefix and `.so`
suffix. The ABI directory is `arm64-v8a` for `aarch64` and `x86_64` for the
emulator.

The app's packaged files ([`platform::assets`](../os-integration.md#packaged-assets))
go in the APK's `assets/`: add `-A assets` to `aapt package`, and `-0 png
-0 ogg …` to store already-compressed formats as they are (reading a
compressed entry inflates it first). `build-apk.sh` packs
`examples/androiddemo/assets/` (or `$STIPPLE_APK_ASSETS`). Stipple reads them
through the activity's `AAssetManager` (`AAssetManager_open`, `AAsset_read`,
`AAssetDir` for listings), with no JNI; a read before the activity exists
fails with `AssetError::Unavailable`. `assets().open_fd(path)` hands an
uncompressed asset over as the APK's descriptor with the asset's offset and
length (`AAsset_openFileDescriptor64`), for `MediaPlayer`, `AMediaExtractor`
or `mmap`. Play's base module is limited in size,
and Play Asset Delivery (asset packs downloaded after install) isn't
supported yet.

Three manifest settings matter:

- **`configChanges`** keeps the activity across rotation, resizing, keyboard,
  dark-mode and language switches, which Stipple handles itself (a new
  language arrives as `Event::LocaleChanged`; see
  [localization.md](../localization.md)). Without it, Android
  destroys the activity and starts a new one: `App::run` returns and `main` runs
  again on a new thread, losing the app's state.
- **A `NoActionBar` theme.** The default theme reserves room for a title bar
  that a `NativeActivity` never draws, which would show as a blank band.
- **`enableOnBackInvokedCallback`** opts into predictive back on Android 13
  and later (see above). Without it, Back stays a key event and every Back
  reaches the app.

## Running on an emulator

[`examples/androiddemo/test-on-device.sh`](../../examples/androiddemo/test-on-device.sh)
installs the APK on whatever device `adb` talks to (`ANDROID_SERIAL` picks
one), checks a frame is presented and the timer ticks, taps the button,
pinches it with two fingers (it must hear the pinch's start, scale and end,
and not tap), reads the accessibility nodes with `uiautomator dump`, presses
Back (handled), swipes from the left edge (it goes back) and takes another
swipe back to the edge (it doesn't), sends the app to the background and back
and trims its memory, swipes the list (it must scroll, without tapping a
row), long-presses a row (`input swipe` that stays put for 800 ms: its
context menu must open without tapping the row, and a tap on the item found
in `uiautomator dump` picks it), swipes the strip of chips sideways (it must
scroll), types into the field and runs the input connection self-test (the
field must end up as `Stipple日本!`), presses Back until the app no longer
handles it, and saves screenshots. On Android 13 and later it also checks
predictive back (Back and the edge swipe through the callback while the app
takes it, with the swipe's progress and a cancelled one on Android 14, the
system going back by itself when the app declines); before, the declined Back
reaches the app and `onBackPressed` sends the activity away. Then process
death: two taps, Home (the state is saved), `am kill`, relaunch, and the
count must come back.

- **The keyboard and bottom sheet.** On the API 34 Google APIs emulator,
  `python3 examples/androiddemo/test-sheet.py` opens a sheet and taps the
  field. It checks the sheet against WindowManager's keyboard frame, taps
  Gboard's Backspace twice and dismisses the keyboard. The text must go
  from `Café👩‍🚒` to `Café` to `Caf` and the sheet must return to its
  original bounds. The taps assume Gboard's default English portrait layout.
- **The pinch.** `adb shell input` has one finger, so the script makes a
  virtual touch screen with the shell's `uinput` command (it reads the
  device and its events as JSON on stdin: a direct touch screen with
  multi-touch slots the size of the display) and puts two fingers on the
  button, spreading them from 60 to 180 px apart, then closing them again.
  Its events go through the kernel and the system's input pipeline as a real
  screen's do. Android 13 and 14 have `uinput`; Android 11 doesn't, and the
  pinch is skipped there.
- **The edge swipe needs a navigation bar.** SystemUI's back gesture runs in
  the navigation bar's edge handler, and a device with hardware navigation
  keys has no bar. An AVD made without a device profile (as CI's emulator
  action makes them, 320x640) says `hw.mainKeys=yes` in its `config.ini`, so
  the swipe never goes back there; set `hw.mainKeys=no` (or use a device
  profile such as `pixel_6`). The script turns gesture navigation on if it's
  off (`cmd overlay enable ...navbar.gestural`) and skips the swipe, with the
  reason, when SystemUI's edge handler is still off;
  `STIPPLE_ANDROID_STRICT=1` fails instead, and also when the keyboard's
  inset doesn't reach the app or `dumpsys input_method` doesn't show the
  number field's `inputType=0x2` (warnings without it). On Android 13 and
  14 the virtual touch screen schedules each swipe as one sequence, with
  moves 60 ms apart and a pause before the finger lifts. This gives
  Android 14 time to report progress even on a busy emulator. Android 11
  uses `input motionevent` for each step.
- **The screen checks** (a non-zero safe area, the requested orientation
  and `FLAG_KEEP_SCREEN_ON` in `dumpsys`) are reported;
  `STIPPLE_ANDROID_SCREEN_STRICT=1` makes them fatal. CI sets both.
- **`STIPPLE_ANDROID_QUICK=1`** runs only what differs between releases:
  the tap and the pinch, the accessibility nodes, Back (handled, the edge
  swipe, a cancelled one, declined), the lifecycle, and the floating edit
  menu (over "Stipple", typed into the name field first).

`examples/androiddemo/test-input.sh` then checks mobile input depth on the
same device: a finger long-presses the greeting (a drag source of a text),
which lifts it out of the app (`View.startDragAndDrop`), carries it over the
button and lets go: the drop must reach the app through `onDragEvent`. The
same with the heading, a drag source of a file, which leaves as a
`content:` URI of the app's `FileProvider` and must come back as a copy
holding its bytes; then a file another app's way, a `MediaStore` `content:`
URI (`android::drag_file_self_test`, Android 10 and later). Then a `uinput`
keyboard types Alt+E, E, Alt+U, U into the field, which must end in `éü`.
The drops passed on local API 34 and 30 emulators and in CI on API 34, 33
and 30, and the dead keys on API 34 (Android 11 has no `uinput`, so they are skipped there); CI
requires it.

`examples/androiddemo/test-drag-apps.sh clipprobe.apk` drags between two
apps: androiddemo and the probe's drop target (`org.stipple.clip.Drop`, an
ordinary Java view with an `OnDragListener`) in freeform windows one above
the other (`settings put global enable_freeform_support 1`, `am start
--windowingMode 5`, `am task resize`; it says so and stops where the windows
don't come up in freeform mode). On API 33 it uses split screen instead:
there `am task resize` moves a freeform task's bounds in the window manager
but the shell leaves its surface where it opened, so the windows overlap on
screen and the drop lands back in androiddemo. Split screen is set up with
the shell's own command (`dumpsys activity service SystemUIService WMShell
splitscreen moveToSideStage <task> 0`, androiddemo in the top stage, the
probe below), on a display made twice as tall for the test (`wm size`,
reset afterwards) so androiddemo's half shows all of it; a split left over
from an earlier run is ended first (`removeFromSideStage`), and the split
must show just the two apps (the shell sometimes pairs androiddemo with an
app it showed before, such as Chrome; then it is set up again, up to three
times). `STIPPLE_DRAG_LAYOUT=freeform`
or `split` picks one on any release.
A long press lifts androiddemo's greeting into the probe, which must log the
text; then its heading, whose file the probe must read through its own
`ContentResolver` (display name, type and bytes) with the drag's URI
permission. It passed on local API 34, 33 and 30 emulators (several runs
each) and in CI on API 34, 33 and 30, where it is required.

`examples/androiddemo/test-services.sh clipprobe.apk` then drives the
system's services with `adb shell input` touches: the one-second
`AppHandle::every` timer must change the "Running for N s" label between
two `uiautomator` dumps; swipes bring the strip's last chips into view, and
a tap on *Set clip* writes the clipboard, which another app reads back (the
clipboard probe, `.github/clip/android`, built by its `build-clip.sh`: an
activity brought to the front, as Android 10 and later only let the focused
app read); the probe's receiver copies a text (`am broadcast`, as another
app copying) and a tap on *Get clip* reads it in the app; a tap on *Open
link* (`AppHandle::open_url`) must start an `ACTION_VIEW` intent for the URL
from the app's uid, resolved to another app (the activity manager's `START
u0 {act=android.intent.action.VIEW dat=https://example.com/... cmp=...} from
uid N` in logcat), and that app must come to the front. The check doesn't
depend on what the browser shows: Chrome's first run (on the `google_apis`
images its welcome screen replaced the page, and the VIEW intent with it
in `dumpsys activity`, which the check used to read) is also switched off
for the part (`/data/local/tmp/chrome-command-line` with `--disable-fre
--no-first-run`, Chrome made the debug app with `am set-debug-app
--persistent`; both undone afterwards), so the page loads. It passed on
local API 34, 33 and 30 emulators (several runs each); CI runs it after
`test-input.sh` on each emulator and requires it.

`.github/scripts/appearance-android.sh stipple.apk` switches night mode
while androiddemo runs, from light (`adb shell cmd uimode night yes`, then
`no`). Each switch must show in the app's log (`androiddemo: theme dark`,
then `light` again) and in a screenshot: its left edge, the app's
background, below 100 luma in the dark and above 150 in the light
(`android-appearance-*.png`). The process must stay the same one: the
switch is followed live, not by restarting the activity. It passed three
runs in a row on a local arm64 API 34 emulator; CI runs it last on API 34
and requires it.

CI runs it on x86_64 emulators (the `visual-android` job): everything on
API 34, and the quick checks on API 33 (`OnBackInvokedCallback` without
progress) and API 30 (the Back key and `onBackPressed`), each with
`hw.mainKeys=no`. CI has no Android 7 emulator: the quick checks passed on
local API 24 and 25 ones (`system-images;android-24;default;x86_64` and
`android-25`'s), see [Android 7](#android-7). By hand:

```sh
avdmanager create avd -n stipple -k "system-images;android-34;google_apis;x86_64" -d pixel_6
emulator -avd stipple -no-window -no-audio -no-snapshot &
adb wait-for-device
examples/androiddemo/build-apk.sh x86_64 stipple.apk
examples/androiddemo/test-on-device.sh stipple.apk shots
```

## Known gaps

- **A slow app loses quick swipes' moves.** On a busy UI thread (the emulator's
  software rendering takes a few hundred milliseconds a frame), Android can fold
  a quick swipe's moves into its release; the list then scrolls the whole way
  at once, without a fling. Fling speed is measured when events arrive, not
  from their timestamps.
- **CJK input on a phone remains unverified.** The demo drives Japanese
  composition through the Java connection. The Gboard test exercises English
  word recomposition. Placement of the candidate bar depends on the
  keyboard using the insertion marker. Hardware
  keyboards' dead keys compose (see [ime.md](../ime.md#dead-keys-on-mobile-hardware-keyboards)), checked with a
  `uinput` keyboard, not a person's.
- **Drags between apps run against a probe app.** The drag into another
  app (text, and a file through the `FileProvider`) is tested with a small
  Java drop target in freeform windows; drops into Stipple come from its own
  drag sources and a self-test drag, not another app's. The drag shadow is
  the element's picture with the finger at its center, not where it held it.
  A file's type comes from its extension (a small table; unknown ones are
  `application/octet-stream`).
- **Predictive back on Android 13 itself is untried** (CI runs API 34); its
  callback has no progress there. While the app takes Back, the system shows
  no preview: drawing one (from `App::on_back_progress`) is the app's job.
- **No OS-drawn controls.** Android's widgets live in its Java framework, so
  `Theme::native()` stays self-drawn there, in the system's colors.
- **TalkBack itself hasn't been seen working in CI yet**: the node provider
  is checked with `uiautomator` and an accessibility service, and CI turns
  TalkBack on, on the API 34 emulator, and moves its focus and clicks with
  it (see [accessibility.md](../accessibility.md#android); this passes on a
  local emulator). The document picker answers with contents only:
  `open_file` and friends (paths) return `None`. The folder picker's grant
  isn't kept for the next launch.
- Rendering is software only: a full-HD screen is a lot of pixels, so heavy
  animation runs below the display's rate on slower devices and emulators.
