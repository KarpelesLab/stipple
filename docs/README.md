# Stipple docs

Guides for building, packaging and running Stipple apps. The [README](../README.md)
covers what Stipple is; the [roadmap](../ROADMAP.md) covers where it's going; API
docs are on [docs.rs](https://docs.rs/stipple).

New here? Start with [Getting started](getting-started.md): a todo list app,
step by step, from `cargo new` to a headless test. For a whole app, see
[the reference app](reference-app.md): a file and media browser, accessible
and localized.

## Platforms

How to build, package and run on each platform, and what works there today.

- [Linux](platforms/linux.md): Wayland and X11
- [Windows](platforms/windows.md)
- [macOS](platforms/macos.md): Apple silicon and Intel Macs
- [iOS](platforms/ios.md)
- [Android](platforms/android.md)
- [Web](platforms/web.md): `wasm32` and a `<canvas>`
- [Packaging for the App Store, Google Play and Linux](packaging.md): `cargo-stipple`, a signed `.ipa` and `.aab` from a manifest in `Cargo.toml`, and a Linux staging root with its `.desktop` and D-Bus `.service` files

### What works where

| | Linux | Windows | macOS | iOS | Android | Web |
|---|---|---|---|---|---|---|
| Window and rendering | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Pointer input | ✅ | ✅ | ✅ | ✅ touch, iPad pointer hover ⁸⁰ | ✅ touch, mouse ¹⁹ | ✅ ¹² |
| Keyboard input | ✅ | ✅ | ✅ | ✅ ²⁷ | ✅ ¹⁹ | ✅ ¹² |
| Scroll wheel and trackpad | ✅ ⁶ | ✅ ⁶ | ✅ ⁶ | ✅ iPad ⁸⁰ | mouse wheel ¹⁰ | ✅ ⁶ |
| Raw pointer events (every button, click counts, lines vs pixels, pointer leaving) | ✅ ³⁶ | ✅ ³⁶ | ✅ ³⁶ | touch | ✅ mouse ³⁶ | ✅ ³⁶ |
| Touch scrolling (drag, fling, sideways strips) and multi-touch events | — | — | — | ✅ ²⁷ | ✅ ¹⁹ | ✅ ⁶⁰ |
| Scroll bars (drag the thumb, page on the track, hold to repeat, arrows, two-way areas) | ✅ ⁷⁴ | ✅ ⁷⁴ | overlay ⁷⁴ | indicator ⁷⁴ | indicator ⁷⁴ | ✅ ⁷⁴ |
| Touch gestures: long press for the context menu, pinch and two-finger pan (`on_pinch`) | — | — | — | ✅ ⁶⁰ | ✅ ⁶⁰ | ✅ ⁶⁰ |
| Editing text with a finger: tap for the caret, word selection, selection handles, the edit menu | — | — | — | ✅ ⁷⁷ | ✅ ⁷⁷ | ✅ ⁷⁷ |
| Modifiers and shortcuts (Ctrl/Cmd, Shift-select) | ✅ ⁶ | ✅ ⁶ | ✅ ⁶ | hardware keyboard ¹⁰ | ✅ ¹⁰ | ✅ ¹² |
| Keyboard focus on buttons and toggles (Tab, Shift+Tab, Enter / Space) | ✅ ⁷⁰ | ✅ ⁷⁰ | ✅ ⁷⁰ | hardware keyboard ⁷⁰ | ✅ ⁷⁰ | ✅ ⁷⁰ |
| Timers and background updates | ✅ | ✅ | ✅ | ✅ ⁸¹ | ✅ ¹⁹ | ✅ ¹² |
| Display-paced animation (spinner, hover fades) | ✅ ¹¹ | ✅ ¹¹ | ✅ ¹¹ | ✅ ³ | ✅ ¹⁹ | ✅ ¹² |
| High-DPI | ✅ | ✅ ¹ | ✅ ¹ | ✅ | ✅ ¹⁹ | ✅ ¹² |
| OS-drawn controls (`Theme::native`) | — ² | ✅ ⁹³ | ✅ ⁹³ | ✅ ⁹³ | ❌ | ❌ |
| Text fields as the OS's own (`Theme::native`) | — ² | ✅ ⁹⁴ | ✅ ⁹⁴ | ✅ ⁹⁴ | ❌ | ❌ |
| System dark mode and accent | ✅ | ✅ | ✅ | ✅ | ✅ ²⁰ | ✅ ²¹ |
| Following appearance changes live | ✅ ⁷ | ✅ ⁷ | ✅ ⁷ | ✅ ⁵¹ | ✅ ²⁰ | ✅ ²¹ |
| Theme changes cross-fade | ✅ ³⁰ | ✅ ³⁰ | ✅ ³⁰ | ✅ ³⁰ | ✅ ³⁰ | ✅ ³¹ |
| Enter, exit and layout animations | ✅ ⁴⁶ | ✅ ⁴⁶ | ✅ ⁴⁶ | ✅ ⁴⁶ | ✅ ⁴⁶ | ✅ ⁴⁶ |
| Reduced motion (OS setting) | ✅ ³² | ✅ ³² | ✅ ³² | ✅ ³ | ✅ ³² | ✅ ³¹ |
| Built-in widgets animate by default (per-theme motion) | ✅ ⁵⁴ | ✅ ⁵⁴ | ✅ ⁵⁴ | ✅ ⁵⁴ | ✅ ⁵⁴ | ✅ ⁵⁴ |
| System clipboard | ✅ ⁸ | ✅ ⁴ | ✅ ⁴ | ✅ ⁸¹ | ✅ ⁸² | ✅ ¹³ |
| File dialogs | ✅ | ✅ ⁵ | ✅ ⁵ | ✅ ⁶² | ✅ ⁶² | ✅ ¹⁴ |
| Accessibility | AT-SPI ⁶⁶ | UI Automation ⁶⁷ | NSAccessibility ⁶⁸ | UIAccessibility ⁴⁹ | node provider ⁵⁶ | ARIA ²² |
| Screen readers: range values, tables, captions, text attributes | ✅ ¹⁰¹ | ✅ ¹⁰¹ | ✅ ¹⁰¹ | range values, tables, captions ¹⁰¹ | ✅ ¹⁰¹ | ✅ ¹⁰¹ |
| Screen readers: an item's position in its set ("3 of 12") | ✅ ¹⁰³ | ✅ ¹⁰³ | — ¹⁰³ | — ¹⁰³ | list items ¹⁰³ | ✅ ¹⁰³ |
| Screen readers: text attribute runs in rich text (bold, links, language, highlights) | ✅ ¹⁰⁴ | ✅ ¹⁰⁴ | ✅ ¹⁰⁴ | language ¹⁰⁴ | ✅ ¹⁰⁴ | ✅ ¹⁰⁴ |
| Window size limits, maximize, fullscreen | ✅ ⁹ | ✅ ¹⁰ | ✅ ¹⁰ | — | fullscreen ¹⁰ | ❌ |
| Window size limits from the content's layout | ✅ ⁹⁸ | ✅ ⁹⁸ | ✅ ⁹⁸ | — | — | — |
| Windows reopen where they were left (`App::remember_window`) | X11, Wayland: size and state ¹⁰⁰ | ✅ ¹⁰⁰ | ✅ ¹⁰⁰ | — | — | — |
| Packaged assets as a file range for media players and `mmap` (`Assets::open_fd`) | ✅ ¹⁰² | ✅ ¹⁰² | ✅ ¹⁰² | ✅ ¹⁰² | `AAsset_openFileDescriptor64` ¹⁰² | — ¹⁰² |
| Window icon | ✅ ⁹ | ✅ ¹⁰ | Dock icon ¹⁰ | — | — | ❌ |
| Translucent windows, blur behind (`App::transparent`, `App::blur`) | ✅ ¹⁰⁶ | ✅ ¹⁰⁶ | ✅ ¹⁰⁶ | — | ✅ ¹⁰⁶ | — |
| Several windows, opened and closed at run time | ✅ ⁴⁵ | ✅ ⁴⁵ | ✅ ⁴⁵ | — | — | — |
| Window titles at run time | ✅ ⁴⁵ | ✅ ⁴⁵ | ✅ ⁴⁵ | — | — | ❌ |
| Window position, size, resize increments, state | X11 ⁴⁵, Wayland: size and state | ✅ ⁴⁵ | ✅ ⁴⁵ | — | — | ❌ |
| Mouse cursor shapes | ✅ ⁹ | ✅ ¹⁰ | ✅ ¹⁰ | — | — | ✅ ¹² |
| Right-to-left and bidi text | ✅ ¹⁵ | ✅ ¹⁵ | ✅ ¹⁵ | ✅ ¹⁵ | ✅ ¹⁵ | ✅ ¹⁵ |
| Mirrored right-to-left layouts | ✅ ²⁵ | ✅ ²⁵ | ✅ ²⁵ | ✅ ²⁵ | ✅ ²⁵ | ✅ ²⁵ |
| System fonts by family name | ✅ ³⁴ | ✅ ³⁴ | ✅ ³⁴ | ✅ ¹⁰ | ✅ ¹⁰ | — ³⁴ |
| Bold, italic, per-element fonts, fallbacks, text decorations | ✅ ³⁵ | ✅ ³⁵ | ✅ ³⁵ | ✅ ³⁵ | ✅ ³⁵ | ✅ ³⁵ |
| Color emoji, sequences as one glyph (skin tones, flags, keycaps, ZWJ) | ✅ ⁹⁷ | ✅ ⁹⁷ | ✅ ⁹⁷ | ✅ ⁹⁷ | ✅ ⁹⁷ | ✅ ⁹⁷ |
| Text flowing around floats, shapes and images' opaque pixels | ✅ ⁷⁵ | ✅ ⁷⁵ | ✅ ⁷⁵ | ✅ ⁷⁵ | ✅ ⁷⁵ | ✅ ⁷⁵ |
| Custom-paint canvases, repainting only what changed | ✅ ⁴¹ | ✅ ⁴¹ | ✅ ⁴¹ | ✅ ¹⁰ | ✅ ¹⁰ | ✅ ¹⁰ |
| Memoized subtrees, animation frames without a rebuild, painting only what shows | ✅ ⁶⁹ | ✅ ⁶⁹ | ✅ ⁶⁹ | ✅ ⁶⁹ | ✅ ⁶⁹ | ✅ ⁶⁹ |
| Rich text editor (`rich_editor`): marks, blocks, links, images placed, wrapped and sized by the pointer; Markdown and HTML | ✅ ⁷⁶ | ✅ ⁷⁶ | ✅ ⁷⁶ | ✅ ⁷⁶ | ✅ ⁷⁶ | ✅ ⁷⁶ |
| Input methods (CJK IME) | ✅ ¹⁶ | ✅ ⁴⁸ | ✅ ¹⁶ | ✅ ⁵⁰ | ✅ ⁵⁵ | ✅ ²³ |
| Dead keys and compose | ✅ ¹⁷ | ✅ | ✅ ¹⁶ | ✅ hardware keyboard ⁷⁸ | ✅ hardware keyboard ⁷⁸ | ✅ ²³ |
| Input methods in custom elements (`ime_input`) | ✅ ⁴³ | ✅ ⁴³ | ✅ ⁴³ | ✅ ¹⁰ | ✅ ¹⁰ | ✅ ⁴³ |
| Raw keys (`on_raw_key`): physical key, left/right modifiers, repeat flag | ✅ ⁴² | ✅ ¹⁰ | ✅ ¹⁰ | hardware keyboard ¹⁰ | ✅ ¹⁰ | ✅ ¹⁰ |
| Key repeat | ✅ ⁴² | ✅ | ✅ | ✅ | ✅ | ✅ |
| Menu bar | drawn ¹⁸ | native ²⁴ | native ²⁴ | drawn ⁶¹ | drawn ⁶¹ | drawn ⁶¹ |
| Context menus and shortcuts | ✅ ¹⁸ | native ²⁴ | native ²⁴ | drawn, long press ⁶⁰ | drawn, long press ⁶⁰ | drawn ⁶⁰ |
| Opening URLs and files | ✅ ²⁶ | ✅ ²⁶ | ✅ ²⁶ | ✅ ⁸¹ | ✅ ⁸² | ✅ ¹⁰ |
| URLs that open the app (`App::on_open_url`) | at launch ⁸⁸ | at launch ⁸⁸ | ✅ ⁸⁸ | ✅ ⁸⁸ | ✅ ⁸⁸ | — ⁸⁸ |
| Notifications | ✅ ²⁶ | ✅ ²⁶ | ✅ ²⁶ | ✅ ⁵² | ✅ ⁶³ | ✅ ¹⁰ |
| Tray icon with a menu | ✅ ²⁶ | ✅ ²⁶ | ✅ ²⁶ | — | — | — |
| One running instance, later launches forwarded (`App::single_instance`) | ✅ ¹⁰ | ✅ ¹⁰ | ✅ | — | — | — |
| D-Bus activation: `org.freedesktop.Application`, the bus starting the app (`App::dbus_activatable`) | ✅ ⁹⁶ | — | — | — | — | — |
| Dock menu, reopening, files opened with the app, Window/Services/Help menus | — | — | ✅ | — | — | — |
| Dropping files and text from other apps | ✅ ²⁸ | ✅ ²⁸ | ✅ ²⁸ | ✅ ⁷⁹ | ✅ ⁷⁹ | ❌ |
| Dragging inside the app | ✅ ²⁹ | ✅ ²⁹ | ✅ ²⁹ | ✅ ²⁹ | ✅ ²⁹ | ✅ ²⁹ |
| Dragging files and text out to other apps | ✅ ³³ | ✅ ³³ | ✅ ³³ | long press ⁸⁶ | long press ⁸⁶ | ❌ |
| Asking before closing and quitting | ✅ ³⁷ | ✅ ³⁷ | ✅ ³⁷ | — | — | — |
| Background, foreground and memory warnings (`App::on_lifecycle`) | — | — | — | ✅ ⁵³ | ✅ ⁵⁷ | — |
| Back navigation (`App::on_back`) | — | — | — | ✅ edge swipe ⁶⁴ | ✅ ⁵⁷ | — |
| Predictive back (`App::back_enabled`, `App::on_back_progress`) | — | — | — | ✅ ⁶⁴ | ✅ ⁵⁸ | — |
| State kept across process death (`App::save_state`) | — | — | — | ✅ ⁶⁵ | ✅ ⁵⁹ | ✅ reload ⁶⁵ |
| Window focus (`Cx::window_focused`) | ✅ ³⁷ | ✅ ³⁸ | ✅ ³⁸ | ✅ | ✅ | ✅ |
| Attention requests, beep, badge | ✅ ³⁹ | ✅ ³⁹ | ✅ Dock badge ³⁹ | — | — | — |
| Badge and progress on the app's icon (`set_badge`, `set_progress`) | launcher entry ⁹⁹ | taskbar button ⁹⁹ | Dock tile ⁹⁹ | — | — | — |
| Title bar on Wayland (xdg-decoration, or drawn) | ✅ ⁴⁰ | — | — | — | — | — |
| Scenes rendered on the GPU (`stipple::gpu`, experimental) | Vulkan, GLES2 ⁴⁷ | Direct3D 11 ⁴⁷ | Metal ⁴⁷ | Metal ⁴⁷ | Vulkan, GLES2 ⁴⁷ | WebGPU, WebGL2 ⁴⁷ |
| The GPU by default (`Renderer::Auto`), on a hardware GPU | Vulkan, on X11 ⁸³ | ❌ ⁸³ | Metal ⁸³ | ❌ ⁸³ | ❌ ⁸³ | WebGPU, WebGL2 ⁸³ |
| Hidden windows draw no frames (`Event::Occluded`) | ✅ ⁸⁴ | ✅ ⁸⁴ | ✅ ⁸⁴ | in the background ⁸⁴ | ✅ ⁸⁴ | ✅ ⁸⁴ |
| Message boxes | drawn ⁴⁴ | native ⁴⁴ | native ⁴⁴ | native ³ | drawn ⁴⁴ | native ¹⁰ |
| Secure password entry | IME off | IME off | `EnableSecureEventInput` ¹⁰ | IME off | IME off | IME off |
| Sound: effects, streamed music, volume groups, streams the app decodes itself (`stipple::audio`) | ALSA ⁷¹ | WASAPI ⁷¹ | Core Audio ⁷¹ | Core Audio ⁷¹ | AAudio ⁷¹ | Web Audio ⁷¹ |
| Camera: live preview, every frame, torch, zoom, focus, lenses (`stipple::camera`) | V4L2 ⁷² | ❌ | AVFoundation ⁷² | AVFoundation ⁷² | Camera2 NDK ⁷² | `getUserMedia` ⁷² |
| Runtime permissions (`platform::permission`) | — | — | camera, microphone ⁷² | ✅ ⁷² | ✅ ⁷² | ✅ ⁷² |
| Video playback, decoded in hardware or software (`stipple::video`) | VA-API ⁹⁵ | Media Foundation ⁹⁵ | VideoToolbox ⁹⁵ | VideoToolbox ⁹⁵ | MediaCodec ⁹⁵ | `<video>` ⁹⁵ |
| In-app purchases (`platform::store`) | mock ⁷³ | mock ⁷³ | mock ⁷³ | StoreKit ⁷³ | Play Billing ⁷³ | mock ⁷³ |
| The store's review prompt (`platform::request_review`) | — | Store page, packaged apps ¹⁰⁸ | StoreKit ¹⁰⁸ | StoreKit ¹⁰⁸ | In-App Review, else the Play Store page ¹⁰⁸ | — |
| Game sign-in, achievements, leaderboards (`platform::game_services`, `App::on_game_player`) | — | — | Game Center ¹⁰⁸ | Game Center ¹⁰⁸ | Play Games ¹⁰⁸ | — |
| Calling the platform's own APIs: JNI access, activities started for a result (`platform::android`) | — | — | — | — | ✅ ⁸⁷ | — |
| App extensions and app groups' shared containers (`platform::shared_dir`) | — | — | `shared_dir` ¹⁰ | ✅ ⁸⁹ | — | — |
| The app's own platform code and manifest entries (`cargo-stipple`) | — | — | — | — | Java, dex, AARs and jars, resources, manifest fragment ⁹⁰ | — |
| System media controls and media keys (`platform::MediaSession`, `App::on_media_command`) | MPRIS ¹⁰⁷ | System Media Transport Controls ¹⁰⁷ | Now Playing ¹⁰⁷ | Now Playing ¹⁰⁷ | `MediaSession` ¹⁰⁷ | Media Session API ¹⁰⁷ |
| Network status and changes (`platform::network`, `App::on_network`) | netlink, NetworkManager ⁹¹ | IP Helper ⁹¹ | Network.framework ⁹¹ | Network.framework ⁹¹ | `ConnectivityManager` ⁹¹ | `navigator.onLine` ⁹¹ |
| Secure storage for secrets (`platform::secure_store`) | Secret Service ⁹² | Credential Manager ⁹² | Keychain ⁹² | Keychain ⁹² | Keystore ⁹² | ❌ |
| Reference app (`examples/mediabrowser`): browse, sort, preview, play, accessible, four languages | ✅ ⁸⁵ | ✅ ⁸⁵ | ✅ ⁸⁵ | — | — | sample folder ⁸⁵ |
| Static binaries with no C library (fullrust), or a static C library (musl) | ✅ ¹⁰⁵ | — | — | — | — | — |

¹ Implemented, but CI only has 1x displays, so it hasn't been seen on a real high-DPI one.
² Linux has no native UI framework; controls stay self-drawn in the system's colors.
³ Implemented, but not yet run in CI on iOS.
⁴ CI round-trips text through the OS clipboard, and Ctrl/Cmd+C/X/V reach it now
that these backends report modifier keys. HTML and images too (`CF_HTML`,
`CF_DIBV5` and `PNG` on Windows; `public.html` and `public.png` on macOS),
cross-checked with .NET's `Clipboard` / `Set-Clipboard -AsHtml` and
`osascript`. No primary selection.
⁵ `IFileOpenDialog` / `IFileSaveDialog` on Windows (`FOS_PICKFOLDERS` for a
folder), `NSOpenPanel` / `NSSavePanel` on macOS. CI drives the open, save
and folder dialogs from another process: `filedialog <open|save|folder>
--window` opens one from its window's event loop, and the app must print
the path it got, write the file for Save, list the folder it got through
`pick_folder_then`, and report none for Cancel. On Windows the script
finds the "File name" (or "Folder") box and the buttons through UI
Automation by control id, sets the box with `WM_SETTEXT` and clicks Open,
Save, Select Folder or Cancel (`BM_CLICK`); on macOS a Swift helper goes to
the path through the Go To sheet (Cmd+Shift+G, the path typed as keys),
types the name and presses the button through the AX API. These pass on
the runner and are required, but for macOS's folder picker, which is on
trial (non-blocking) until it has passed there. See
[windows.md](platforms/windows.md#file-dialogs) and
[macos.md](platforms/macos.md#file-dialogs).
⁶ CI drives these with real input events and checks what the apps did with
them (frames that change under the wheel, the table's frozen column holding
still while it scrolls sideways, each key's modifiers, a selection typed over,
the clipboard). Required: X11 (`xdotool`: the wheel and its sideways buttons,
Ctrl and Shift), the web (headless Chrome's own wheel and keys through its
DevTools input domain, Ctrl, Shift, Alt and Meta, and Command, Option and
Ctrl with the browser saying it runs on a Mac), sway (a virtual
pointer, `zwlr_virtual_pointer_v1`: the wheel's lines, a finger's pixels and
phases, a pointer coming back to the seat; `wtype`'s Ctrl and Shift),
Mutter and KWin (their remote-desktop input: Mutter's
`org.gnome.Mutter.RemoteDesktop`, KWin's libei socket; the wheel's lines, a
finger's pixels, in phases on Mutter, devices coming back; Ctrl and Shift
with the physical keys), Windows (`SendInput`: wheel notches, sideways,
a touchpad's quarter notch; Ctrl and Shift) and macOS (posted `CGEvent`s: a
wheel's lines, a trackpad's pixels and gesture phases; Command, Control,
Shift and a dead key). Weston
isn't driven: a client injects input there only through its test suite's
module. What each platform's step checks:
[pointer-events.md](pointer-events.md#testing) (the wheel) and
[keyboard.md](keyboard.md#testing) (the keys).
⁷ CI switches the system's appearance while `textinput` runs under the native
theme, light to dark and back, and checks the app follows each switch (its
log line, and its window's background in a screenshot). Linux, on X11: the
real XDG desktop portal (`xdg-desktop-portal` with `xdg-desktop-portal-gtk`)
on a private session bus, the scheme flipped with `gsettings set
org.gnome.desktop.interface color-scheme`, which the app hears as the
portal's `SettingChanged`; without a portal the theme stays light. Windows:
`AppsUseLightTheme` written and `WM_SETTINGCHANGE` "ImmersiveColorSet"
broadcast, as Settings does. macOS: System Events' `set dark mode` where TCC
allows it, otherwise the `AppleInterfaceStyle` default and
`AppleInterfaceThemeChangedNotification` by hand. The Linux and Windows
checks pass on the runners and are required; the macOS one is on trial (it
doesn't fail its job yet) until it has passed on the runner.
⁸ Text, HTML and PNG images both ways, plus the primary selection (select,
middle-click). CI checks each against `xclip` on X11 (including `INCR`
transfers both ways and a middle-click paste) and `wl-copy`/`wl-paste` under
sway (without a pointer there, so the middle click itself is X11-only).
⁹ CI checks the size hints, icon and cursor changes on X11. On Wayland the icon
needs `xdg-toplevel-icon-v1` and cursor shapes `cursor-shape-v1`; without them
the compositor's defaults stay.
¹⁰ Implemented, but CI only builds it.
¹¹ CI checks that `asyncdemo`'s spinner animates and then stops. X11 paces
frames by Present's vblank notifies (a timer at the RandR refresh rate
without Present); Wayland, Windows and macOS use frame callbacks, `DwmFlush`
(a GPU window's DXGI waitable object) and `CVDisplayLink`. The `framepacing`
example checks an animation presents at roughly the display's rate and an
idle app presents nothing and never wakes: on Xvfb (CPU, Vulkan, GLES),
headless sway, Windows and macOS. The selftests print
where frames came from and what they cost; the macOS job also checks the
frame count loosely. See [gpu.md](gpu.md#frame-pacing).
¹² CI drives `webdemo` with scripted DOM events in headless Chrome, at a pixel
ratio of 2, and checks what the app saw: clicks, the cursor, typing and Ctrl
shortcuts, timers, the spinner animating and then stopping, and resizing.
¹³ Through the browser's `paste`, `copy` and `cut` events (and
`navigator.clipboard.writeText`): Ctrl/Cmd+V pastes, but the app can't read the
clipboard on its own. CI round-trips text with synthetic clipboard events. HTML
goes along both ways (build-checked); images aren't supported.
¹⁴ `open_file_contents` (an `<input type=file>`, answered asynchronously) and
`save_file_contents` (a download). `open_file` and friends return `None`, since
a page never sees paths. CI checks both with the picker and download stood in
for. See [the web page](platforms/web.md#file-dialogs).
¹⁵ Laid out by the shared CPU text path, so the same everywhere; CI screenshots
`bididemo` on X11. See [bidi.md](bidi.md).
¹⁶ Implemented (XIM on X11, `text-input-v3` on Wayland, TSF with IMM32 as
the fallback on Windows (see ⁴⁸), `NSTextInputClient`). X11's XIM client
runs against a real input method in CI (IBus with `--xim`: a dead key's preedit and commit, Japanese through Mozc,
and falling back when the server quits), and so does Wayland's
`text-input-v3` (fcitx5 under sway: Japanese through Mozc with a cancel,
Chinese pinyin, Korean Hangul). On Windows and macOS CI tries the
Microsoft Japanese IME and Kotoeri (both required). See [ime.md](ime.md).
¹⁷ From the locale's Compose file, on X11 and Wayland. CI types dead keys and a
compose sequence with `xdotool` (X11) and `wtype` (sway).
¹⁸ Linux has no system menu bar, so Stipple draws one in the window, with
mnemonics underlined while the keyboard drives it. CI opens it from the
keyboard and with a click, checks Alt underlines the mnemonics, uses a
shortcut, and picks from a context menu on X11.
¹⁹ CI runs `androiddemo` on an API 34 emulator (320×640 at 160 dpi) and
checks that a frame is presented, its timer ticks while the spinner turns, a tap
lands on the button, `adb shell input swipe` scrolls a list without tapping
its rows (a tap there still taps one), and Tab plus `adb shell input text`
type into the field.
The soft keyboard uses the field's `InputConnection` (⁵⁵).
²⁰ CI switches night mode while `androiddemo` runs on the API 34 emulator
(`adb shell cmd uimode night yes`, then `no`) and checks its native theme
turns dark and back in the same process (its log line, and its background in
a screenshot); the check is required. The accent color needs Android 12.
²¹ `prefers-color-scheme`, and its `change` event; the accent is the CSS
`AccentColor`, where the browser has one (Chrome reports its own default blue,
not the OS's). CI runs `webdemo`'s selftest with a dark and a light scheme and
checks the theme follows; a live switch is checked by handing the app a new
scheme the way the `change` listener does, since headless Chrome can't flip it.
²² An invisible overlay of ARIA elements mirrors the accessibility tree over the
canvas. CI checks the roles and names, that a click on an element (what a
screen reader's "activate" does) taps the node, and `aria-checked`; focus
moving to a control scrolled out of view scrolls it back. Not yet tried with
a real screen reader. See [the web page](platforms/web.md#accessibility).
²³ Through a hidden `<textarea>` at the caret: composition events and `input`
events. CI checks them with synthetic events in headless Chrome; no real input
method was run.
²⁴ The `HMENU` / `NSMenu` menu bar, and context menus as native popups
(`TrackPopupMenuEx`, `NSMenu`). On Windows, CI reads the menu bar back, picks
from it with `WM_COMMAND` and from the keyboard, uses a shortcut, and picks
from a native context menu; on macOS an in-process self-test prints the menu
bar, picks from it, posts shortcuts (checking each runs once, ⌘C in a text
field included) and picks from a native context menu. See [menus.md](menus.md).
²⁵ Done by the shared layout pass, so the same everywhere. CI checks the
mirrored `bididemo --mirror` rendering on X11, Windows and macOS, screenshots its
window on all three, and drags its slider on X11; on iOS, Android and the web it
is only unit-tested. See [bidi.md](bidi.md#mirrored-layouts).
²⁶ CI runs `traydemo --selftest`: on Linux against a mock desktop on D-Bus that
receives the notification and the portal's `OpenURI`, and plays the tray host,
clicking a `StatusNotifierItem` menu item and the icon; on Windows it checks
`Shell_NotifyIconW` accepted the icon and the balloon, `ShellExecuteW`
reached a URL protocol and a `.txt` opened in an editor; on macOS that the
`NSStatusItem` exists, its button in a window, `osascript`'s notification
ran and a `.txt` opened in TextEdit. Real tray hosts, and clicks on
the Windows and macOS icons, aren't exercised. macOS notifications go through
`osascript`, as the frameworks need an app bundle. See
[os-integration.md](os-integration.md).
²⁷ CI runs `touchdemo`'s self-test on the simulator, which can't script
touches or typing: it types through the view's `UIKeyInput` methods sent by
objc dispatch (the view takes the keyboard while the field has focus and
gives it back after), and drags the list with a synthetic finger fed to the
backend's touch path, past `UITouch`. Hardware keyboard keys (`pressesBegan:`)
are only build-checked. Composition goes through `UITextInput` (⁵⁰).
²⁸ XDND on X11 and `wl_data_device` on Wayland, OLE `IDropTarget` (and
`WM_DROPFILES`) on Windows, `NSDraggingDestination` on macOS. CI drops files and
text on `dropdemo` with an XDND source on X11, with a real OLE `DoDragDrop`
from another process on Windows, and drives the view's dragging methods with a
stand-in drag on macOS.
Wayland is unit-tested against a scripted compositor only. See
[drag-and-drop.md](drag-and-drop.md).
²⁹ Shared code, so the same everywhere; unit-tested, and CI drags a chip in
`dropdemo` with `xdotool` on X11.
³⁰ Shared code (the App blends the presented frames), unit-tested at fixed
frame times; on the desktops and mobile it's only seen when the system's
appearance or the app's `App::theme_with` theme changes, which CI doesn't do.
³¹ CI's headless Chrome runs `webdemo`'s selftest with and without
`--force-prefers-reduced-motion`, and checks that the app sees the setting and
that a theme change cross-fades (animation frames) or snaps (none).
³² Read from the OS (see [animation.md](animation.md#reduced-motion)), but CI
can't switch the setting, so only the shared part (highlights, drop fades,
flings and theme fades snapping) is unit-tested; the reading itself is
build-checked. Linux needs a desktop portal (GNOME or KDE) or GTK's
`settings.ini`.
³³ An XDND source on X11 and `wl_data_source` / `start_drag` on Wayland, OLE
`DoDragDrop` on Windows, an `NSDraggingSession` on macOS, started when an
in-app drag of files or text leaves the window. CI drags `dropdemo`'s chips
out onto an XDND target on X11 and checks the file's URI list and the text
arrive. Wayland is unit-tested against a scripted compositor only; Windows and
macOS are build-checked only. See [drag-and-drop.md](drag-and-drop.md).
³⁴ Found by reading the font directories by hand, no font library: on Linux
the directories and aliases in fontconfig's configuration, the Windows Fonts
folders, `/System/Library/Fonts` and `/Library/Fonts` on macOS and iOS,
`/system/fonts` on Android. CI lists the families and runs `fontdemo --check`
on X11, Windows and macOS. A web page has no system fonts: the app loads its
own with `Font::from_bytes`. See [fonts.md](fonts.md).
³⁵ Shared code (the CPU text path), so the same everywhere. CI screenshots
`fontdemo` on X11 and checks its rendering off screen on X11, Windows and
macOS; elsewhere it is unit-tested. See [fonts.md](fonts.md).
³⁶ `Element::on_pointer` and `on_wheel`: the App's routing (capture, leaves,
click counts, wheel targets) is unit-tested, and CI checks a middle click, a
double click, Shift+right-click, the horizontal wheel, the hidden cursor and
the pointer leaving the window (the hover ending) with `xdotool` on X11.
Wayland (`wl_pointer.leave`, side buttons, finger-scroll phases), Windows
(`WM_MOUSELEAVE`, `WM_XBUTTON*`, capture for every button, the double-click
settings), macOS (`otherMouse*`, right and other drags, a tracking area,
scroll phases, `doubleClickInterval`), Android (each mouse button from the
button state) and the web (chorded buttons) are unit-tested where pure and
otherwise build-checked only. See [pointer-events.md](pointer-events.md).
³⁷ `App::on_close_requested` / `on_quit_requested` and `AppHandle::close_window`.
CI cancels and then confirms a close on X11 (`WM_DELETE_WINDOW`), Wayland
(sway's `xdg_toplevel.close`) and Windows (`WM_CLOSE`, after refusing
`WM_QUERYENDSESSION`), and on macOS sends `performClose:` and `terminate:`
through AppKit. On X11 and Wayland CI also moves the focus away and back. See
[window-lifecycle.md](window-lifecycle.md).
³⁸ `WM_SETFOCUS` / `WM_KILLFOCUS` and `windowDidBecomeKey:` /
`windowDidResignKey:`; build-checked only.
³⁹ The urgency hint and `_NET_WM_STATE_DEMANDS_ATTENTION` and the `Bell` request
on X11, `xdg_activation_v1` and `xdg_system_bell_v1` (where offered) on
Wayland, `FlashWindowEx` and `MessageBeep` on Windows, `requestUserAttention:`,
`NSBeep` and the Dock badge on macOS. CI checks the X11 urgency hint and the
macOS badge; the rest is build-checked (Wayland's requests are unit-tested).
⁴⁰ Server-side where the compositor offers `zxdg_decoration_manager_v1`;
otherwise Stipple draws a title bar with move, maximize, minimize, close, the
window menu and edge resizing. CI checks sway's server-side decorations and
that Weston gets a decorated buffer; the pointer handling is unit-tested.
⁴¹ Shared code (painting, invalidation, area rasterizing), unit-tested at the
App level. CI runs `canvasdemo --selftest` on X11, Wayland, Windows and macOS:
a background thread changes rows of a glyph grid at the refresh rate, and the
app checks with `RasterStats` that only those rows were rasterized. Seen
passing locally on X11 (Xvfb, at 1x, 1.5x and 2x). See [canvas.md](canvas.md).
⁴² CI types F-keys, Ctrl+letters, Tab and a held key into `rawkeys` with
`xdotool` on X11 and `wtype` under sway, and checks each key's logical
identity, modifiers and repeat flag, and on X11 its physical key and sides and
that a menu shortcut beats the raw handler (`wtype`'s virtual keycodes aren't
positions, so Wayland's physical keys are only unit-tested). X11 repeats without fake releases (XKB detectable
auto-repeat); Wayland repeats on the client, from `wl_keyboard.repeat_info`.
The order keys go through the App is unit-tested. See
[keyboard.md](keyboard.md).
⁴³ The App part (which element the IME follows, and its caret rectangle) is
unit-tested; from there it is the text fields' IME path (see ¹⁶). See
[ime.md](ime.md#elements-that-arent-text-fields).
⁴⁴ `AppHandle::message` answers asynchronously everywhere: `TaskDialogIndirect`
(or `MessageBoxW`) on a thread of its own on Windows, an `NSAlert` sheet on
macOS, `UIAlertController` on iOS, `alert`/`confirm` on the web, and a modal
panel drawn in the window in the theme on Linux and Android. CI answers the
native one with an in-process self-test on Windows and macOS (screenshotting
it), and drives the drawn one with `xdotool` on X11. See
[os-integration.md](os-integration.md#message-boxes).
⁴⁵ CI's `multiwindow --selftest` retitles, moves and resizes windows and opens
and closes one while the app runs. X11 is checked from outside with `xprop`
and `xdotool` under Xvfb; Wayland with `swaymsg` under sway (titles and
windows: Wayland lets no app place its windows, and has no resize
increments); Windows and macOS through what the backend reads back from the
OS. See [windows-and-cursors.md](windows-and-cursors.md#several-windows).
⁴⁶ Shared code on the laid-out tree (`Element::enter` / `exit` /
`animate_layout`), unit-tested at fixed frame times; CI runs
`listmotion --selftest` off-screen, and on X11 under Xvfb screenshots
`listmotion --demo` mid-flight, then checks it comes to rest and stops using
the CPU. Elsewhere it runs on each platform's frame clock but isn't run in CI.
See [animation.md](animation.md#enter-exit-and-layout-animations).
⁴⁷ `App::renderer(Renderer::Gpu)` or `STIPPLE_RENDERER`, behind the `vk`
and `gl` features (Linux, Android), `mtl` (macOS, iOS), `d3d` (Windows)
and `gpu` (the web, through `web/gpu.js`): boxes, paths,
images (textures cached per image), text, clips, canvases and layers with
transforms and opacity, games' sprites and pixel-art frames, all on the GPU.
Presented straight to the window through a Vulkan swapchain or an EGL window surface on X11 and Android, a
`CAMetalLayer` on macOS and iOS, a DXGI swap chain on Windows, the canvas on
the web, and on Wayland as `dma-buf`s through `zwp_linux_dmabuf_v1` (with
explicit sync through `wp_linux_drm_syncobj_v1` where the compositor has it,
in a subsurface under a title bar Stipple draws; read back where the
compositor or driver can't take them). CI compares test
scenes and an app with the software renderer under Mesa's llvmpipe (GLES)
and lavapipe (Vulkan), on the macOS runner's Metal device, on WARP and in
headless Chrome, and screenshots an app presented with each; the X11 and
Android present paths have run in CI only (Wayland's also locally on
NVIDIA), iOS is compile-checked.
External images (`dma-buf`, `IOSurface`, DXGI shared handles,
`AHardwareBuffer`, and on the web a `<video>`, `VideoFrame` or canvas) are
imported without a copy, NV12 on every native GPU API and an Android
camera's YUV through an external texture (GLES) or a sampler YCbCr
conversion (Vulkan); the `dma-buf` import (NV12 included) has run on GLES
(llvmpipe, NVIDIA) and Vulkan (lavapipe, NVIDIA), the shared NV12 texture on WARP,
the camera's hardware buffers on the Android emulator (GLES; Vulkan too,
but its gfxstream misreads their chroma, so it's off there by default), the
others are compile-checked; the camera preview hands the GPU its own
buffers on macOS, iOS, Android and the web.
See
[gpu.md](gpu.md).
⁴⁸ Through the Text Services Framework (a hand-written `ITextStoreACP` text
store, composition sink and display attributes), with IMM32 when TSF can't
be activated or `STIPPLE_TSF=0`. The text store's logic is unit-tested; CI
activates TSF on the Windows runner and drives a composition through the real
TSF manager (the app playing the input method), checking the preedit and the
commit reach the field. A required job types Japanese through the real
Microsoft Japanese IME. See
[ime.md](ime.md#per-platform).
⁴⁹ The view is a `UIAccessibilityContainer` with one `UIAccessibilityElement`
per node (label, value, traits, frame in screen coordinates; a double tap
taps the node), and posts layout and screen-changed notifications on updates.
On the iPhone simulator, CI read the elements through Objective-C dispatch
and activated a row below the viewport. XCUITest tapped "Row 0", checked
the label changed, typed "Hi" on the software keyboard and read back the
field, table and caption. VoiceOver's three-finger swipe
(`accessibilityScroll:`) is unit-tested. VoiceOver itself still needs a
device check. See [accessibility.md](accessibility.md#ios).
⁵⁰ `UITextInput` supplies marked text, commits, surrounding text and the
candidate bar's caret rectangle. The simulator self-test composed Japanese,
replaced it through `replaceRange:withText:` and read the document back.
A new check selects a joined emoji through `setSelectedTextRange:` and
checks Backspace against both the field and UIKit. Real keyboard composition
remains untested. See [iOS](platforms/ios.md#testing-on-the-simulator).
⁵¹ `traitCollectionDidChange:`, by the screen's `userInterfaceStyle`. CI
switches the simulator to dark mode (`xcrun simctl ui ... appearance dark`)
while `touchdemo` runs and checks its native theme turned dark.
⁵² `UNUserNotificationCenter`, asking for permission first. CI checks the call
is handed over and the center reports the permission; nobody answers the
prompt on the simulator, so a shown notification isn't seen. See
[os-integration.md](os-integration.md#notifications).
⁵³ `Event::Lifecycle` / `App::on_lifecycle`, from UIKit's background,
foreground and memory-warning notifications. CI sends `touchdemo` to the
background on the simulator (launching another app) and back, and checks the
events arrived and no frame was built in between; the memory warning is
posted in-process. See
[window-lifecycle.md](window-lifecycle.md#going-to-the-background-mobile).
⁵⁴ Shared code: buttons, switches, checkboxes, radios, tabs, the tab bar,
selects, menus, tooltips, toasts, dialogs, tree disclosure triangles and the
app's drop-target highlight, with the theme's motion tokens
(`Theme::native()` picks Fluent, AppKit, UIKit, Material or libadwaita
timings); popups, menus, tooltips and dialogs animate out too, kept drawn
(and out of reach of input) while they leave. Unit-tested at fixed frame
times and through App-level tests; under Xvfb, `widgetsdemo`,
`sessionsdemo`, `tabsdemo`, `bididemo`, `material3demo` and `themegallery`
were checked to draw pixel-identical frames at rest (by hand, not in CI). A
modal's scrim fades in and out with its dialog (checked the same way with
`sessionsdemo` and `overlaydemo` dialogs open). Controls the OS draws under
`Theme::native()` (buttons, checkboxes, radios and switches on Windows, macOS
and iOS) cross-fade between the OS's pictures of their states; that is only
unit-tested. See [widgets.md](widgets.md#motion).

⁵⁵ The backend generates the Java classes for its `InputConnection` at run
time. The Android self-test composes, commits an emoji and deletes around
the caret. On a local API 34 emulator the bottom sheet lifted to the top
of Gboard and returned when it closed. Two taps on Gboard's Backspace
changed `Café👩‍🚒` to `Café` and then `Caf`. The new CI check runs the
same test. See [Android](platforms/android.md#input-methods).

⁵⁶ An `AccessibilityNodeProvider` with a virtual view per node (click, focus,
set text, and scroll forward and back on every scroll container that can go
that way, with `TYPE_VIEW_SCROLLED`); `uiautomator dump` on the CI emulator lists the nodes, and
an accessibility service standing in for TalkBack (enabled the way TalkBack
is) moves accessibility focus through every node, clicks a button and sets
the field's text from its own process. On API 34 it also scrolled the
list and verified the offset changed. TalkBack, which the API 34
Google APIs emulator image ships, is turned on in CI too: its focus must
stop on the labels, reach the button and its click the app (passing in CI;
required). See
[accessibility.md](accessibility.md#android).

⁵⁷ `onPause` / `onResume` / `onTrimMemory` and the Back key, checked on the
CI emulator (`input keyevent`, Home and `am start`, `am send-trim-memory`).
See [window-lifecycle.md](window-lifecycle.md#going-to-the-background-mobile).

⁵⁸ Android 13 and later, with `android:enableOnBackInvokedCallback` in the
manifest: an `OnBackInvokedCallback` (a class the backend writes as dex at run
time) registered only while the app would go back, and on Android 14 and later
the gesture's progress (`OnBackAnimationCallback`). Checked on CI emulators:
on API 34 the Back key through the callback, an edge swipe with its progress,
a cancelled swipe, and a Back the app declined going to the system; on API 33
the same through the callback without progress; on API 30 (no predictive
back) the Back key, the edge swipe and `onBackPressed`. iOS: see ⁶⁴. See
[window-lifecycle.md](window-lifecycle.md#predictive-back-android-13-and-later).

⁵⁹ Bytes from `App::save_state`, kept in the activity's saved `Bundle`
(`onSaveInstanceState`) and handed to `App::restore_state` when Android starts
the app again. Checked on the CI emulator: Home, `am kill`, relaunch. iOS
and the web: see ⁶⁵. See
[window-lifecycle.md](window-lifecycle.md#keeping-the-state-across-process-death).

⁶⁰ Recognized in the shared core from the platform's touches, so the same
everywhere, and unit-tested with synthetic touch sequences (scrolling on both
axes, long presses, pinches). On devices: `touchdemo`'s iOS simulator
self-test long-presses a row (its menu opens, its item is picked), drags a
strip sideways and pinches with two synthetic fingers through the backend's
touch path; the Android emulator long-presses a row and swipes a strip with
`adb shell input swipe`, and pinches a button with two fingers on a virtual
touch screen (the shell's `uinput`, through the system's input pipeline; API
34 and 33); headless Chrome taps and long-presses `webdemo` with synthetic
`TouchEvent`s. Not yet tried on a real phone. See [pointer-events.md](pointer-events.md#touch-gestures).

⁶¹ The in-window bar Stipple draws on Linux; its menus open on a tap. Phone
apps usually leave `App::menu` out on these targets. Not run in CI there. See
[menus.md](menus.md#context-menus).

⁶² `open_file_contents` and `save_file_contents` (contents, not paths, answered
asynchronously): `UIDocumentPickerViewController` on iOS, the Storage Access
Framework's `ACTION_OPEN_DOCUMENT` / `ACTION_CREATE_DOCUMENT` on Android.
CI's Android emulator picks a file in DocumentsUI (through uiautomator) and
reads it, cancels one, and saves one; the iOS simulator self-test checks both
pickers come up and that cancelling reaches the app, and, since choosing a
file there can't be scripted, hands each picker's delegate a file
(`documentPicker:didPickDocumentsAtURLs:`) and checks the app gets its bytes,
or the export's success. `open_file` and friends still return `None`.
`pick_folder_then` hands over a `Folder` read and written by name: a
document tree (`ACTION_OPEN_DOCUMENT_TREE`) on Android, which the emulator
picks in DocumentsUI and writes to in API 34 CI (required), and a security-scoped
directory on iOS. The iOS self-test lists, reads and writes files inside
the app sandbox (required). Scoped access outside it remains untested. See
[ios.md](platforms/ios.md#file-pickers) and [android.md](platforms/android.md#file-pickers).

⁶³ `NotificationManager` on a channel of the app's, asking for
`POST_NOTIFICATIONS` first on Android 13 and later. CI's API 34 emulator
refuses the prompt (then `notify` fails), grants it with `pm grant`, and finds
the notification in `dumpsys notification`. See
[os-integration.md](os-integration.md#notifications).

⁶⁴ iOS's interactive back: a swipe from the leading edge (the left, or the
right under a right-to-left theme), recognized by the backend from the view's
touches while `App::back_enabled` says yes, as `BackGesture` progress and then
`on_back`; once recognized, the finger is cancelled in the app. While back is
off the edge's touches are the app's. On the simulator, `touchdemo`'s
synthetic swipes scrolled the strip with back disabled, then completed
one back gesture and cancelled another with it enabled. A physical device
remains untested. See
[window-lifecycle.md](window-lifecycle.md#the-back-swipe-ios).

⁶⁵ On iOS the app saves a file in `Library/Caches` on backgrounding.
With a `UIApplicationSceneManifest`, the state belongs to the scene
session. On both iPhone and iPad simulators, `touchdemo` restored the text
in the same session after `simctl terminate`. In the optional iPad close
test, requesting session destruction prevented a later save. Nothing
was restored even when UIKit reused the identifier. A real swipe in the
app switcher remains untested. On the web, the app saves to the tab's
`sessionStorage` on `pagehide` and when hidden. In CI, headless Chrome
restored all three clicks after a reload. See
[window-lifecycle.md](window-lifecycle.md#keeping-the-state-across-process-death).

⁶⁶ X11 and Wayland windows serve the AT-SPI tree over D-Bus. The required
X11 and sway walks passed in CI, including hit testing, keyboard focus,
activation, text edits, caret and selection events, caption relations and
re-registration after the registry restarts. X11 also passed the scroll
bar, offscreen activation and toast checks. Orca announced the focused
entry, "Row 0" and the toast. Locally Orca read the joined emoji and the
accented letter as whole characters. See
[accessibility.md](accessibility.md#linux).

⁶⁷ Each node has a UI Automation provider. CI walks the window from a
.NET client and checks hit testing, focus, invocation, text ranges,
scrolling, toggles and change events. CI also checked `ControllerFor`
and tree items' `Level`. NVDA announced the field,
then identified "Row 0" as a button. NVDA+Enter, Space and Enter
all activated it. Shift+Tab returned to the field. NVDA spoke the toast
but stayed silent on mouse hover. The UIA client also read a joined
emoji and an accented letter as whole characters. See
[accessibility.md](accessibility.md#windows).

⁶⁸ Each node has an `NSAccessibilityElement` with role, label and screen
frame. The focused node is `AXFocused` and the application's
`AXFocusedUIElement`. In CI, VoiceOver announced "Row 0" as a button and
activated it. Tab, Space and Return passed too. The AX probe set a field's
value and selection, toggled a checkbox, moved a scroll bar and observed
change notifications. Its `--links` check (required too) reads the field's
title and the static text value and presses "Row 20" out of view. See
[accessibility.md](accessibility.md#macos).

⁶⁹ In the shared core, so the same everywhere: `Cx::memo` and `Cx::derive`,
transition-only frames drawn from the tree on screen, and scenes culled to the
window and clips. Unit- and App-tested (memo invalidation, handlers and ids
of reused subtrees, damage of a moving element, the same pixels culled or
not), with a benchmark of a 500-row list. On X11, CI checks that `hoverdemo`'s
hover fade is drawn without building the view; the other backends take the
same wake path, unchecked there. See [performance.md](performance.md).

⁷⁰ In the shared core: buttons and the other controls a tap activates
(checkboxes, switches, tabs, selects, list and tree items, rows, cells,
column headers; not menu items) join the Tab order, Shift+Tab goes back,
Enter or Space presses the focused one, the ring goes round it, and a click
doesn't focus it. App-tested; on X11, CI tabs from the field to a button in
`touchdemo` with `xdotool` and presses it with Space and Enter, and the
AT-SPI walk sees the button's focus events. The NVDA, VoiceOver and
Orca keyboard checks all passed in CI.
See [accessibility.md](accessibility.md#keyboard-focus).

⁷¹ The mixer (voices, pan, groups, fades, streamed music, rate conversion)
is in the shared core and unit-tested off line. The macOS output was run
(`audiodemo --selftest` sees the `AudioUnit`'s callback pull frames at the
device's rate); CI runs the null output on Linux, and the ALSA output
through PipeWire's ALSA plugin (a null sink driven in real time), in the
glibc and the static fullrust builds. The web glue was run against a
stand-in `AudioContext`. Windows is build-checked. An emulated call
paused and resumed Android's AAudio stream. The new iOS simulator test
posts synthetic interruptions with silent output. A call and audible
recovery still need an iPhone. See [audio.md](audio.md#ios-interruptions).
Streams the app writes (`Audio::play_stream`: back-pressure, the end,
flushes, the clock) are unit-tested on the offline mixer the same way, and
`audiostream --selftest` is in CI on the null output and through ALSA, on
trial; the web's latency (the page's `playbackTime`) hasn't been run. See
[audio.md](audio.md#sound-the-app-decodes).

⁷² Linux uses the optional system libv4l2 for capture and preview, with
synthetic frames tested. It has no torch, zoom or focus controls.
The macOS camera was run (`cameraview`'s self-test sees frames with a
picture from a MacBook's camera, and the permission prompt answers). On the
iOS simulator, which has no camera, CI checks that opening one says so. On
the Android emulator CI grants the permission and reads frames from its
virtual camera (required). The web glue and the iOS and
Android permission prompts are build-checked only. The preview goes through
the renderer, a conversion per frame shown; with the Metal renderer the
frame's `IOSurface` is drawn without a copy (compile-checked). See
[camera.md](camera.md).

⁷³ StoreKit's original API on iOS (build-checked), the Play Billing Library
driven over JNI on Android (the library must be in the APK). CI runs the
Android driver end to end on an emulator against a stand-in for the library;
the real library was run up to Google Play's answer (an emulator without a
signed-in Play Store). Desktops and the web have no store and answer
`Unavailable`; the mock store runs everywhere. See [purchases.md](purchases.md).
⁷⁴ In the shared core, drawn by Stipple: a classic bar in a gutter on Linux,
Windows and the web; on macOS an overlay bar shown while scrolling (classic
under `Theme::native()` when *Show scroll bars* is *Always*); on iOS and
Android a thin indicator shown while scrolling, which a finger doesn't drag.
Pressing and holding the track pages after the platform's delay until the
thumb reaches the pointer; arrow buttons (on by default on Windows) step and
repeat; `scroll_both` areas have two bars, a corner and both gutters, and a
scrolling grid keeps a gutter; all mirrored right to left. A theme's skin
dresses the parts; under `Theme::native()` Windows' visual styles and
macOS's legacy `NSScroller` draw them (build-checked only). Each bar is a
`Role::ScrollBar` node (orientation, value and range) on AT-SPI, UIA, AX,
Android and the web (AT-SPI and the web's data unit-tested, the others
build-checked). App-tested (dragging, paging, holding on the test clock,
arrows, hover, two-way areas left to right and mirrored, the virtualized
table's and tree's extents, skins, a wide table scrolling sideways under its
header with frozen columns, its cell cursor revealed, right to left);
on X11, CI drags `tabledemo`'s thumb with
`xdotool`, scrolls its table sideways and holds a press on
`scrolldemo`'s track. The other backends
deliver the same pointer events, unchecked there. See
[widgets.md](widgets.md#scroll-bars).
⁷⁵ Laid out by the shared CPU text path, so the same everywhere; unit- and
App-tested (no character box over a shape's opaque pixels, pieces of a line
on both sides of a shape, floats, wrap sides, bidi, selection across the
pieces). CI runs `textflow --check` and drags its ring with `xdotool` on
X11; elsewhere only built. See [text-flow.md](text-flow.md).
⁷⁶ In the shared core: the editor, its keys, undo, and the Markdown and HTML
export and import are the same everywhere. CI types into it on X11 (Ctrl+B,
Ctrl+I, toolbar clicks that keep the editor focused, the sample image
centered at a relative width, an HTML paste from xclip, and a drag of the
image's resize handle) and reads the HTML and Markdown back, and checks the
rendering (a floated and a centered image) and both exports off screen;
elsewhere it is unit- and App-tested only (selecting, resizing and moving
images by the pointer included). Pasting HTML and images
from other apps works where the clipboard carries them (X11, Wayland,
Windows, macOS; HTML on the web; text only on iOS and Android). Code is
shown in the system's monospaced font, which the web doesn't have. See
[rich-text-editing.md](rich-text-editing.md).
⁷⁷ In the shared core, from the platform's touches, for text fields, text
areas and the rich editor: the handles and the web's edit menu are drawn by
Stipple; iOS 16+ shows the system's menu (`UIEditMenuInteraction`) and
Android 6+ a floating `ActionMode` (the drawn menu before those). App-tested
with synthetic touches; the iOS simulator self-test checks the system menu,
and CI's Android 14 emulator clicks the floating toolbar's Copy through an
accessibility service and reads the word back from the clipboard in
another app (both required). See
[text-editing.md](text-editing.md#editing-with-a-finger).
⁷⁸ On a hardware keyboard. Android: a key whose `KeyCharacterMap` value is a
`COMBINING_ACCENT` shows its accent as a preedit and the next key commits the
letter `KeyCharacterMap.getDeadChar` composes (Space, or the same accent
again, types the accent; the state machine and a fallback table are
unit-tested); CI's emulator types Alt+E then E and Alt+U then U on a `uinput`
keyboard (the Generic key map's dead acute and diaeresis). Both API 34
and 33 typed `éü` in CI. API 30 lacks the `uinput` command. On iOS UIKit's
text system composes, handing the accent over as marked text and the letter
through `insertText:` (or marked, then `unmarkText`), which the backend's
`UITextInput` takes as a preedit and a commit; `touchdemo`'s simulator
self-test drives that sequence through objc dispatch (required in CI); no
real hardware keyboard types in CI. See [ime.md](ime.md#dead-keys-on-mobile-hardware-keyboards).
⁷⁹ iOS: a `UIDropInteraction` on the view (iPad split view and Slide Over,
and iPhone apps since iOS 15); text and links as text, images and files
(`NSItemProvider` file representations) copied into the app's tmp directory
as files. Android: `View.onDragEvent` on the host view (split screen,
freeform windows): `ClipData` text, `file:` URIs as paths, `content:` URIs
(images, documents) copied through the `ContentResolver`. CI's Android
emulator drops a text and a `MediaStore` `content:` URI the app drags
itself with `View.startDragAndDrop` (`DRAG_FLAG_GLOBAL`), through the
system's `DragEvent`s. On API 34, 33 and 30, both in-app and cross-app
drops passed. The iOS self-test drives the drop delegate with a stand-in
session over real item providers. The simulator also tested a lift and
drop within the app (⁸⁶). See
[drag-and-drop.md](drag-and-drop.md#ios-and-android).
⁸⁰ iPadOS 13.4 and later: a `UIPanGestureRecognizer` taking only indirect
scrolling (`allowedScrollTypesMask`: a trackpad's two fingers and a mouse's
wheel, in points, with the gesture's phases; no touches) and a
`UIHoverGestureRecognizer` for the pointer's moves while nothing is pressed;
momentum after the fingers lift (`UIScrollView`'s deceleration, as
`ScrollPhase::Momentum` steps), a secondary click as the right button (its
context menu), and the app's cursor as the pointer's shape
(`UIPointerInteraction`: the I-beam, hidden). The conversion and the
deceleration are unit-tested; `touchdemo`'s simulator self-test reads the
recognizers' settings back and feeds scroll steps, a flick, a secondary
click and hovers through the same code (required in CI); a real trackpad
or mouse isn't used in CI. See
[platforms/ios.md](platforms/ios.md#trackpad-and-mouse).
⁸¹ CI drives `touchdemo` on the iPhone simulator from an XCUITest runner
with real touches (required): a repeating timer
changes a label, a one-shot timer and a thread's `AppHandle::update` arrive
after a tap, the system edit menu's Paste brings in what `xcrun simctl
pbcopy` copied, the app writes the pasteboard (`simctl pbpaste` reads it
back as "Copied by touchdemo"), and `open_url` brings Safari to the
foreground. Not tried on a physical device. See
[platforms/ios.md](platforms/ios.md#real-touches-from-xcuitest).
⁸² `examples/androiddemo/test-services.sh` passed on API 34, 33 and 30
emulators locally, and CI requires it on each. The script checks the
clipboard both ways with another app and the `ACTION_VIEW` intent that
opens a URL in Chrome. See
[platforms/android.md](platforms/android.md#running-on-an-emulator).
⁸³ Where the GPU path has met Phase 6's exit criteria (presenting straight
to the window, matching the CPU on the corpus in CI, the benchmarks' targets
on a hardware GPU, falling back when the device is lost or missing), in a
build with that platform's feature, and only on a hardware GPU: on
llvmpipe, lavapipe, WARP, SwiftShader or a virtual machine's device the
CPU renderer is faster, so `Auto` stays there (as on every CI runner).
Never for frames read back (`render_once`, tests), nor on Wayland yet
(decorated windows are read back). X11's default rests on an NVIDIA GPU
run locally; Windows, iOS and Android haven't run their GPU paths on the
hardware `Auto` would pick. `STIPPLE_RENDERER` and `App::renderer` still
choose. See [gpu.md](gpu.md#the-default).
⁸⁴ Minimized, covered, on another desktop or Space, or (Wayland) suspended by
the compositor: the window's frames stop, CPU and GPU, and the frame clock
once every window is hidden; it's drawn afresh when it shows. X11 unmaps,
`_NET_WM_STATE_HIDDEN` and `VisibilityNotify`; Windows `IsIconic`,
`DWMWA_CLOAKED` and Direct3D 11's `DXGI_STATUS_OCCLUDED`; macOS
`occlusionState`; Wayland `xdg_toplevel`'s `suspended`, or a frame callback
left unanswered for 500 ms (sway hides a workspace that way); Android the window
destroyed; iOS the app in the background; the web the canvas out of view.
`framepacing --hidden` checks it on X11 (openbox), Windows and macOS in CI
(required), and on Wayland under sway switching workspaces (locally, and in
CI, required); Wayland's
`suspended` against a scripted compositor, Android's compile-checked. See
[gpu.md](gpu.md#occlusion).

⁸⁵ `mediabrowser --selftest` drives the app off screen against a generated
folder (navigation, sorting, type-to-select, multi-select, image and Markdown
previews, a sound played and seeked, the thumbnail grid loading on worker
threads, French and Arabic) and then in a real window. Passes locally on
X11/Xvfb, with an AT-SPI walk of its tree; CI requires it on X11 (plus the
AT-SPI walk), Windows (plus a UI Automation walk) and macOS (plus
`axprobe`). The web build browses the sample in memory
(checked in headless Chrome locally). See [reference-app.md](reference-app.md).
⁸⁶ A long press on a drag source of files or text lifts it out of the app:
iOS's `UIDragInteraction` (its own long press asks the app for the items:
an `NSString`, or a file representation per file) and Android's
`View.startDragAndDrop` (files as `content:` URIs of the app's
`FileProvider`, which the manifest declares). On Android a text and a file
dragged into another app (a probe app in a freeform window, or split
screen on API 33) passed on local API 34, 33 and 30 emulators, and onto the
app itself on local API 34 and 30 ones; CI requires both on API 34, 33
and 30.
On iOS the simulator self-test asks the drag delegate for the items and
drops them on the app, and an XCUITest lifts and drops with a real touch
inside the app. Both passed in CI. The XCUITest lift reports a warning
on failure. A drag between two apps can't be scripted on the simulator.
See [drag-and-drop.md](drag-and-drop.md#dragging-out-of-the-app).
⁸⁷ The `JavaVM`, the current activity, the application context, work run on
the Java main thread, and `start_activity_for_result`, whose callback survives
the activity being recreated meanwhile. `examples/intentresult` asks for VPN
consent (`VpnService.prepare`), cancels it, then agrees after a font-scale
change recreated the activity under the dialog: passed on local API 34 and 30
emulators; CI requires it on API 34, 33 and 30. In a process
started without the activity (a service, a receiver), the app hands over the
`JavaVM` from its `JNI_OnLoad` (`set_java_vm`), which Stipple can't find by
itself there before Android 12; `examples/androidservice` then uses the secure
store from its service (passed on a local API 30 emulator; required in CI
there). See
[platforms/android.md](platforms/android.md#calling-android-apis-yourself).
⁸⁸ Custom schemes, universal links (iOS) and verified App Links (Android),
claimed with cargo-stipple's `url-schemes` and `associated-domains`. iOS
hears them in the scene delegate (and the connection options at launch);
Android through Stipple's `Link` activity, a windowless trampoline in its APK
dex, as `NativeActivity` doesn't pass `onNewIntent` on: passed on local API
34 and 30 emulators cold, warm and from the background
(`examples/androiddemo/test-open-url.sh`; required in CI). On the iOS
simulator, an XCUITest (required) opens both URLs through the system,
cold and warm, and `touchdemo` logs each once. macOS uses
`application:openURLs:` (build-checked); Windows and Linux take the URL a
protocol handler starts the app with on its command line (checked on X11),
and with `App::single_instance` the one a second launch hands the running
app. The web has none: the page's URL is the
app's. See [os-integration.md](os-integration.md#urls-that-open-the-app).
⁸⁹ `cargo-stipple ios` builds `[[ios.extension]]` targets into
`PlugIns/<Name>.appex` (the `NSExtension` plist, their own entitlements and
provisioning profiles, signed before the app) and signs in `ios.app-groups`;
an extension's Rust `main` registers its principal class and calls
`platform::extension_main()`. CI packages `extensiondemo` (a notification
service extension in Rust) and, in the simulator, runs the extension's
executable in its bundle, where it reads what the app wrote in the group's
container (required in CI). The system starting the extension, and
Network Extensions (devices only), haven't been run. See
[packaging.md](packaging.md#app-extensions).
⁹⁰ `android.java` (sources compiled with the developer's `javac` and `d8`
against `android.jar`), `android.dex` (prebuilt dex files) and
`android.manifest-fragment` (services, receivers, providers, meta-data,
permissions and queries merged into the manifest `cargo-stipple` writes;
clashes with Stipple's own entries are errors). The classes call into the
app's Rust through `native` methods; Stipple defines no `JNI_OnLoad`.
`examples/androidservice` (a `Service` started with no activity and a
`BroadcastReceiver`) passed on a local API 34 emulator and in two CI trial
runs there (three times in a row each); CI packages it and runs it on API 34
and API 30 (required). `android.res` compiles the components' own resources
with `aapt2` (with an `R` class: the example's app widget reads its layout
and label), and `android.libraries` puts AARs and jars on the Java class
path, merging their manifests, resources (an `R` class per library) and
classes as Gradle would; the example packaged with androidx.startup's AAR
and its dependencies passed on a local API 34 emulator (the library's
provider runs the app's initializer, which reads the library's own
resource); CI packages it so and runs it on API 34 (required). See
[packaging.md](packaging.md#the-apps-own-java-classes-and-components).
⁹¹ Online, the transport, metered, constrained (Low Data Mode, Data Saver)
and a generation that changes with the default network, as `Event::Network`
and `App::on_network`. Linux: run locally in a user and network namespace
(`unshare -rn`) whose links and default routes a script adds and removes,
through `platform::network` and through an App's hook on X11 (CI runs the
script, required); NetworkManager's metering and connection type
read on the desktop. Android: Wi-Fi, mobile data and Data Saver turned
off and on on local API 34 and 30 emulators, heard by androiddemo's hook
(Wi-Fi to cellular a new generation, without an offline between; on API
30 Data Saver shows a brief offline first, androiddemo not holding the
`INTERNET` permission). CI runs the network test on API 34, 33 and 30
(required); a step the emulator's own network didn't make, by `dumpsys
connectivity`, starts the steps over. Windows
(IP Helper's route and connectivity hint notifications), macOS and iOS
(`nw_path_monitor`) and the web: build-checked; Windows reads the runner's
Ethernet as online in CI, and macOS reads its network in CI (both
required). See [network.md](network.md).
⁹² Small values (keys and tokens, up to 2560 bytes) by key, under the app's
id: Keychain generic passwords readable after the first unlock and never
restored to another device (macOS: the data protection keychain for a
signed app, the login keychain for an unsigned build), an optional keychain
access group shared with an app extension; on Android, files in
`no_backup/` sealed with AES-GCM by an `AndroidKeyStore` key (StrongBox
when there is one); Windows Credential Manager; the Secret Service over
D-Bus on Linux, unlocking through its prompt, and an error rather than a
plain file without one. CI runs the Linux checks against GNOME Keyring in a
private session. Linux, Windows, macOS (the login keychain self-test
and cross-process read) and Android (API 34, 33 and 30) are required. The
iOS simulator's
round trip passes and is required, with the app's entitlements
linked into its executable's `__TEXT,__entitlements` section as Xcode does
for the simulator (`cargo stipple ios --simulator` does the same). See
[secure-storage.md](secure-storage.md).

⁹³ In a window, buttons, switches, sliders, progress bars and selects (and
checkboxes and radio buttons on macOS, and on Windows in the light look,
showing their own labels) are the OS's real controls, live
(`UIButton`, `NSSwitch`, a `BUTTON` child window, a `UIButton` with a
`UIMenu` / `NSPopUpButton` / `COMBOBOX` for a select, which picks through
the OS's own menu or list), with the OS's effects, input and accessibility;
one half scrolled out of a scroll area stays live, clipped by the OS (a
clipping container view per area on iOS and macOS, a window region on
Windows). A drag that starts on a slider in a list scrolls the list when
it goes up or down and moves the slider sideways (iOS's fingers, macOS's
wheel and trackpad, Windows' wheel), and on iOS a drag on a select scrolls
too while a tap opens its menu. Wherever one can't show (under an overlay, a transform or a fade,
cut by a clip that isn't a scroll area's; off screen), the OS draws a
picture of it instead. See
[native-theme.md](native-theme.md#real-controls).

⁹⁴ In a window, `text_field`, `number_input` and `password_field` are a
`UITextField` / `NSTextField` / `EDIT`, `text_area` a `UITextView` /
`NSTextView` / multi-line `EDIT`, editing the field's `TextInput`: typing,
selection, composition, the edit menu and undo are the OS's, and each edit
reaches the field's state and handlers; the state the app sets goes back
into the control. In CI (required steps, apart from iOS's extra checks)
`nativegallery`'s self-test typed, composed (iOS, macOS), set the state and
submitted through the real controls on all three; VoiceOver's elements and
the macOS accessibility dump listed the field once, named by its hint; on
Windows a real click and real keys typed into the `EDIT`, UI Automation
listed it once and MSAA named it by its hint. An iPad's hardware Tab moves
focus out of a `UITextField` / `UITextView` (key commands, self-tested
through UIKit's action dispatch, not with real keys); CI's Windows IME job
also composes Japanese into a live `EDIT` (required).
See [native-theme.md](native-theme.md#text-fields).

⁹⁵ MP4 (fragmented too) and Matroska natively, with the `video` feature:
H.264, HEVC, AV1 and VP9 through VideoToolbox on macOS and iOS (AV1 where
the media engine has it, VP9 through the system's decoder; its
`IOSurface`s drawn by Metal without a copy), VA-API on Linux (read back
once), Media Foundation on Windows (AV1 with the AV1 Video Extension; DXVA
where there's a GPU, else software; shared NV12 textures while Direct3D
11 draws) and `MediaCodec` on Android (as the device has them;
`AHardwareBuffer`s while the GPU renderer imports them), and MPEG-1/2
everywhere through oxideav's software decoder; with the `h264`, `hevc`,
`av1` and `vp9` features, oxideav's software decoders for those where the
platform's decoder is missing or refuses the stream, at the start or
partway; on the web, whatever the browser plays, in a
`<video>` the GPU renderer imports. The sound plays through
`stipple::audio`: PCM, and with the `audio` feature AAC (HE-AAC too),
Opus, Vorbis, MP3 and FLAC. A stream the app feeds segment by segment
(`Video::open_stream`: HLS's and DASH's fragmented MP4 renditions, the
sound in them or as a rendition of its own) plays the same way natively,
and through Media Source Extensions on the web: it asks for what's
missing, says `Buffering` while it waits, and switches rendition at a new
init segment. CI requires the stream tests and `videostream`'s self-test.
Run on macOS (VideoToolbox, Metal, the
MPEG-2 decoder), on Linux with NVIDIA's VA-API driver (H.264), on CI's
Windows runner (Media Foundation in software, Direct3D 11 on WARP drawing
the frames) and the API 34 emulator (MediaCodec, GLES drawing the
buffers; required); CI runs the MPEG-2 tests on Linux, and the H.264,
HEVC, VP9 and AV1 software decoders and AAC there (VA-API's HEVC and
AV1 are compile-checked only); iOS and the web glue are compile-checked.
See [video.md](video.md).

⁹⁶ The single instance as a session bus name serving `Activate`, `Open`
and `ActivateAction` with `platform_data`'s activation token, startup id and
directory, as GApplication does; `cargo stipple linux` writes the
`DBusActivatable=true` `.desktop` file and the `.service` file. Unit-tested,
a second launch reaches the owner over a private `dbus-daemon` in `cargo
test`, and CI (required) packages and installs `instancedemo` and
lets a private bus start it for `gdbus call` (passing locally under Xvfb).
See [os-integration.md](os-integration.md#one-instance-reopening-and-the-dock).

⁹⁷ The shared text path shapes each emoji sequence as a whole using
`GSUB` or Apple Color Emoji's `morx`. CI requires the same 14 sequences
(skin tones, flags, keycaps, ZWJ, a tag flag) to be one emoji wide, in
color and one caret step, through each platform's own emoji font:
`fontdemo --emoji --emoji-strict` on Linux, macOS and Windows;
androiddemo's scripts self-test on the API 34, 33 and 30 emulators (Noto
Color Emoji, `COLR` v1 from Android 13, `CBDT` before); touchdemo's
self-test in the iOS simulator (Apple Color Emoji); webdemo's
`index.html#emoji` in headless Chrome. The
web has no system fonts and the wasm can't read the browser's, so there the
page hands the app Noto Color Emoji as a fallback; without one, emoji show
as missing boxes or the text font's monochrome glyphs, still one caret step
each. Each sequence must also draw inside its own box and fill an emoji's
worth of it (half a plain emoji's width, height and area), so one drawn in
pieces or inking too little fails; the box caught Android's `COLR` flags of
England, Scotland and Wales shading everything around them (fixed). Their
`COLR` v1 composites follow the spec's 28 modes (Noto uses `SrcIn` and soft
light). The Windows runner's Segoe UI Emoji splits the family and lacks
country flags, so with Segoe alone those two appearance checks are advisory
and the box isn't checked. A second Windows run requires all of it with
Noto Color Emoji as a fallback. See [fonts.md](fonts.md#emoji-sequences).

⁹⁸ Shared code: each build measures the view's root for the smallest size
it fits in without overflowing and the largest it has a use for, combines
them with the window's own `min_size`/`max_size` and hands them to the
backend's existing size limits (`WM_NORMAL_HINTS`, `xdg_toplevel`,
`WM_GETMINMAXINFO`, `contentMinSize`), growing or shrinking the window into
them; `App::layout_limits(false)` opts out and `App::natural_size(true)`
opens at the content's natural size. Unit- and App-tested; CI reads the X11
hints back with `xprop`. Wayland, Windows and macOS only build it. See
[layout.md](layout.md#window-size-limits).

⁹⁹ The badge and the progress: on Linux the `com.canonical.Unity.LauncherEntry`
`Update` D-Bus signal (count, progress, urgent; numbers only, matched to the
app's `.desktop` file by its id), which Ubuntu's Dock, KDE Plasma, Plank and
Latte show; on Windows `ITaskbarList3`'s overlay icon, drawn by Stipple (the
count, or a dot), and its progress bar; on macOS the Dock tile's badge and an
`NSProgressIndicator` over its icon. CI reads the Linux signals with
`dbus-monitor`, checks the Windows calls succeed (the taskbar can't be read
back) and reads the macOS badge and bar back. See
[window-lifecycle.md](window-lifecycle.md#attention-the-bell-the-badge-and-progress).

¹⁰⁰ Shared code saves the restored position and size and whether the window
is maximized (`WindowPlacement`) in the app's config directory and opens it
there next time, within its size limits (its content's minimum too); the
backend keeps it on a monitor that is still there (RandR on X11,
`EnumDisplayMonitors` on Windows, `NSScreen` on macOS). Wayland restores the
size and maximized state only (the compositor places windows). App-tested;
CI moves, resizes and reopens the lifecycle example on X11 and Windows (and
maximizes it on Windows), required; macOS is build-checked. See
[window-lifecycle.md](window-lifecycle.md#remembering-where-the-window-was).

¹⁰¹ The accessibility tree carries a slider's, progress bar's and number
input's value along its range (`AccessNode::range`, `Element::a11y_range`), a
table's size with all its rows (`AccessNode::table`, `Element::a11y_table`, a
virtualized table's rows numbered by `Element::a11y_row`) and each row's and
cell's place in it (`AccessNode::cell`), and how text is drawn
(`AccessNode::font`). Linux: AT-SPI `Value` (settable on a slider and a spin
button), `Table` and `TableCell`, a value-change event. Windows: UIA's
RangeValue, Grid, GridItem, Table and TableItem patterns, `LabeledBy`, text
attributes (font name, size, weight, italic, read-only) with `FindAttribute`,
and the text-changed and text-selection-changed events. macOS: `AXValue` with
`AXMinValue` / `AXMaxValue`, a slider's `AXIncrement` / `AXDecrement` and
settable value, `AXRowCount`, `AXColumnCount`, `AXRows`, a cell's index
ranges. iOS: a slider is adjustable (VoiceOver's swipe up and down) with its
value as words, a table is a data table (`UIAccessibilityContainerDataTable`)
whose cells say their row and column, and a caption is in its control's
label (an XCUITest check). Android: `RangeInfo`,
`ACTION_SET_PROGRESS` and scroll forward / backward on a slider,
`CollectionInfo` / `CollectionItemInfo`, `setLabeledBy`. Web: `aria-valuenow`
/ `min` / `max` / `valuetext`, `aria-rowcount`, `aria-rowindex`,
`aria-labelledby` (read-only). A screen reader sets a slider by pressing it at
the value's place (`platform::access`), a spin button by typing the number.
App tests set them through those events; from outside, the AT-SPI walk and
the UIA checks, the Android probe, the AX check (`axprobe --ranges`) and
the iOS table and caption check pass in CI and are required. See
[accessibility.md](accessibility.md#range-values-tables-and-captions).

¹⁰² `assets().open_fd(path)`: an open `File`, the asset's offset and length.
On Android the APK and the asset's range in it, for an asset stored
uncompressed (a compressed one is `AssetError::Compressed`); elsewhere the
asset's own file, with its path; the web has none. The Android emulator
reads an uncompressed PNG back through the descriptor and sees a compressed
file refused; the desktop path is unit-tested; the iOS simulator self-test
checks the asset's own file (required). See
[os-integration.md](os-integration.md#packaged-assets).

¹⁰³ A list item, tree item, tab, radio button or menu item says its place in
its set, worked out once for every bridge (`platform::access::position`):
what its widget declares (`Element::a11y_position`; `virtual_list` and
`tree` declare their rows', the rows not built counted), else counted from
its siblings. Linux: the `posinset` / `setsize` attributes; Windows: UIA's
`PositionInSet` / `SizeOfSet`; Android: a list's `CollectionInfo` and its
items' `CollectionItemInfo`; web: `aria-posinset` / `aria-setsize`. macOS
and iOS have no such attribute (VoiceOver counts the rows itself; a macOS
tree item's level is its `AXDisclosureLevel`). CI requires all four
position checks. See
[accessibility.md](accessibility.md#positions-in-a-set).

¹⁰⁴ `AccessNode::text_runs()` returns a rich text's runs. Each run has a byte
range of the node's name, a font, underline, strikethrough, colors, a link
(`SpanStyle::link`) and a language (`SpanStyle::language`). They come from
`Element::rich_text`, the rich editor's marks and links, and a text view's
highlighted matches. They are built only when a bridge asks for them.

- Windows: UIA's `GetAttributeValue` returns each run's value, or the mixed
  value over runs that differ, and `FindAttribute` and the `Format` unit
  work by run.
- Linux: AT-SPI's `GetAttributeRun`, `GetAttributes`, `GetAttributeValue`
  and `GetDefaultAttributes`.
- macOS: `AXAttributedStringForRange`.
- iOS: the speech language attribute on the attributed label and value.
- Android: the node's text as a `SpannableString` with style, URL, locale
  and color spans.
- Web: `<strong>`, `<em>`, `<a href>`, `<mark>`, `<del>` and `lang` in the
  ARIA overlay.

App-tested and unit-tested on every bridge. CI requires the checks on
Linux, Windows, macOS, Android and the web. On iOS the speech
language is build-checked. AT-SPI's `Hypertext`, UIA's `Link` and spelling
errors remain unsupported. See
[accessibility.md](accessibility.md#range-values-tables-and-captions).

¹⁰⁵ System libraries are loaded at run time everywhere, through the `dlsym`
crate. A program built for fullrust (`x86_64-unknown-linux-fullrust`: static,
no C library) runs the X11 and Wayland backends, whose few C library calls
are system calls there, and plays sound through the system's libasound,
loaded through its own `ld.so` (through PipeWire or a device; on a
PulseAudio system, whose libpulse can't run there, the null output plays).
The GPU renderers and VA-API aren't available in that build (frames render
on the CPU). A static musl build
plays through the null output. Verified under Xvfb and with ALSA locally;
CI's `static-linux` job builds with the fullrust action and runs the same
checks, plus headless sway. See
[platforms/linux.md](platforms/linux.md#static-builds).

¹⁰⁶ What is behind the window shows through wherever the app paints with
less than full alpha (a translucent theme background), on the CPU and the
GPU renderers alike: X11's ARGB visual under a compositing manager (a
Vulkan swapchain with a premultiplied `compositeAlpha`, an EGL config with
alpha), Wayland's ARGB buffers (`dma-buf`s of a format with alpha), DWM
client alpha on Windows (Direct3D 11 through a premultiplied composition swap chain
and DirectComposition), a non-opaque window and Metal layer on macOS, a
translucent window over the wallpaper on Android. Blur where the system has
one (vibrancy, acrylic, KWin's and `ext-background-effect`, Android 12's
background blur). In CI, OpenGL ES and Vulkan matched the CPU under
`xcompmgr`, on X11 without a compositing manager, under sway using `AB24`
dma-bufs and on the Android emulator over the wallpaper. CI compares
Direct3D 11 (WARP) with the CPU over a magenta window. macOS was checked
by hand. See [windows-and-cursors.md](windows-and-cursors.md#translucent-windows).
¹⁰⁷ A `MediaSession` shows the title, artist, album, artwork, duration and
a moving position, and offers the commands the app picks; they come back
as `MediaCommand`s to `App::on_media_command`, focused or not, and the
media keys come to a focused window as `KeyCode::MediaPlayPause` and the
others while there's no session. Linux: an MPRIS player served by Stipple's
D-Bus client. Windows: `SystemMediaTransportControls` for the main window,
by COM vtable. macOS and iOS: `MPNowPlayingInfoCenter` and
`MPRemoteCommandCenter` (iOS shows the app only while its audio session
plays). Android: `android.media.session.MediaSession` and its
`MediaStyle` notification, in the shade and on the lock screen, with a
`mediaPlayback` foreground service while it plays where the manifest
declares it. macOS's media keys are keys while there's no session. Web:
`navigator.mediaSession` through `stipple.js`. Build-checked on every
target, the bookkeeping, the MPRIS marshalling, the Android notification's
buttons and macOS's media keys unit-tested; CI checks the web (headless
Chrome) and Windows (WinRT's session manager); its checks of MPRIS
(`gdbus`, `playerctl`), Now Playing on macOS (MediaRemote, and the media
keys posted into the app's own queue) and the Android emulator (`dumpsys`,
`cmd media_session dispatch`) are on trial, not yet seen passing; iOS
hasn't been run. See [media-session.md](media-session.md).
¹⁰⁸ The review prompt answers what it asked (`Requested`, `StorePage`,
`Unavailable`), never whether a card showed: the store decides.
Game Center through `GKLocalPlayer`'s authenticate handler (GameKit loaded
on first use), with its sign-in sheet presented over the app; Play Games
Services v2 and Google Play's In-App Review driven over JNI when the APK has
their libraries (cargo-stipple's `play-games` and `play-review` fetch them),
the app's Play Store page otherwise. Build-checked everywhere, with the
codes and the hook unit-tested; CI asks for a review and waits for Game
Center's first answer in the iOS simulator, on trial. No real sign-in,
achievement or review card has been seen. Rewarded ads aren't wrapped. See
[game-services.md](game-services.md).

Where the clipboard isn't wired up, copy and paste still work inside the app.
Desktop file pickers return paths. For a responsive app, call
`dialog::open_file_then` or `dialog::open_files_then` from a handler. For
example, `FileDialog::new().accept("video/*,.mkv")` offers video files.
The callback receives `None` or an empty vector on cancellation. Use
`open_file_contents` and `save_file_contents` on iOS, Android and the web,
where the picker provides content without a local path.

## Topics

- [Layout](layout.md): stacks, wrapping, grids, and min/max sizes
- [The reference app](reference-app.md): a file and media browser built from the toolkit's pieces, what it shows, how it's tested, and what the toolkit gained for it
- [Lists, tables and trees](lists-and-tables.md): virtualized rows, selection, scrolling to a row, following the end, paging, sorting, resizing, swipe actions, pull to refresh
- [Widgets](widgets.md): select, number input, split pane, toolbar, toasts, tab bar,
  page stack and app bar, bottom sheet,
  password field and color picker
- [Menus](menus.md): the menu bar, shortcuts and context menus (long press on touch screens)
- [Tray icons, notifications and opening URLs](os-integration.md): `App::tray`, `notify`, `open_url`, `App::single_instance`, `App::dock_menu`
- [System media controls and media keys](media-session.md): `platform::MediaSession`, what plays in MPRIS, the System Media Transport Controls, Now Playing, Android's media session (its notification and foreground service) and the browser's, `App::on_media_command`, and the media keys
- [Network status](network.md): online or offline, Wi-Fi, cellular or a cable, metered and Low Data Mode, and hearing the default network change
- [In-app purchases](purchases.md): StoreKit and Google Play Billing, products, purchases, restoring, the mock store, and checking purchases on a server
- [Game services and store reviews](game-services.md): `platform::game_services` for Game Center and Play Games sign-in, achievements and leaderboards, `platform::request_review` for the store's rating prompt, and what's left to other crates (ads, skeletal animation)
- [Secure storage](secure-storage.md): `platform::secure_store`: secrets in the Keychain, the Android Keystore, Credential Manager and the Secret Service, sharing them with an app extension, and what each platform protects
- [Drag and drop](drag-and-drop.md): drop targets, their animated drag-over state, in-app drags, and dragging files and text out to other apps
- [Timers and background work](async.md): `AppHandle`, threads and tokio
- [Animation](animation.md): the display-driven frame clock, timed redraws, the spinner and hover fades,
  interaction states, transitions, enter/exit and layout animations, the
  built-in widgets' motion, theme cross-fades and reduced motion
- [Performance](performance.md): memoized subtrees and derived values (`Cx::memo`, `Cx::derive`), animation frames without a rebuild, painting only what shows, and what a frame costs
- [Custom painting](canvas.md): `Element::canvas`, invalidating parts of it from any thread, paths, bitmaps and glyph runs
- [Games](games.md): the game loop (`App::on_frame`), fixed time steps, polled input and rebindable actions
- [Transforms and opacity](transforms.md): scaling, rotating and moving any element, group opacity, and hit-testing through them
- [Text editing](text-editing.md): keyboard shortcuts, undo, double- and triple-click, selectable labels and paragraphs, a virtualized log view with find (plain or regex) and horizontal scrolling of long lines
- [Rich text editing](rich-text-editing.md): `rich_editor`, a formatting toolbar, headings, lists, links and images, and Markdown and HTML out and in
- [Fonts and text decorations](fonts.md): system fonts by name, bold and italic, fallbacks, metrics, underlines and strikethrough, rich text with inline icons, outlines and shadows
- [Text flowing around shapes](text-flow.md): floats, shapes in the middle of a column, images whose transparent pixels text runs over, margins, wrap sides and "through" wrapping, for plain and rich text
- [Accessibility](accessibility.md): what each platform's screen readers get, and how CI checks it from outside the app
- [Pointer events](pointer-events.md): every button, click counts, the wheel in lines or pixels, capture and the pointer leaving, for custom elements; touch gestures (scrolling, long press, pinch)
- [Right-to-left and bidirectional text](bidi.md): Hebrew, Arabic, mixed lines, editing them, and mirrored right-to-left layouts
- [Localization](localization.md): the user's languages, numbers, money, dates and times in their locale, plural forms, message catalogs, and following changes
- [The keyboard](keyboard.md): raw keys for terminals and games, keeping Tab, key repeat, Option as Meta
- [Gamepads](gamepads.md): connected pads, buttons and axes on a standard layout, rumble, and Linux device permissions
- [Input methods, dead keys and compose](ime.md): CJK IMEs, preedit, and Compose files
- [The native theme](native-theme.md): `Theme::native()` and OS-drawn controls
- [Images and SVG](images.md): bitmaps, [animated images](images.md#animated-images), [thumbnails](images.md#thumbnails), SVG, oxideav interop and remote images
- [Windows and cursors](windows-and-cursors.md): several windows opened and closed at run time, titles, position, size and state, size limits, maximize, fullscreen, the icon, and cursor shapes
- [Closing, quitting, focus and attention](window-lifecycle.md): asking before a window closes or the app quits, window focus, attention requests, the bell, Wayland title bars, and mobile apps going to the background
- [The camera and permissions](camera.md): `stipple::camera`'s live preview, frames on a capture thread, torch, zoom, focus and lenses; asking for the camera, microphone, notifications, photos and location
- [Video](video.md): `stipple::video`: playing MP4 and Matroska files decoded in hardware (VideoToolbox, VA-API, Media Foundation, MediaCodec) or software (MPEG-2; H.264, HEVC, AV1 and VP9 with their features), their sound (AAC, Opus, Vorbis, MP3, FLAC, PCM), streams the app feeds segment by segment (fragmented MP4; Media Source Extensions on the web), `video_view`, and frames drawn on the GPU without a copy
- [Sound](audio.md): `stipple::audio`: sound effects, streamed music, volume groups, streams the app decodes itself and their clock, the formats, each platform's output, latency, and the web's autoplay rule
- [Rendering on the GPU](gpu.md): `stipple::gpu` under `App::render_with`, what it draws how, how close it is to the software renderer, where it's the default, and hidden windows
- [High-DPI](high-dpi.md): logical and physical pixels, and where the scale comes from
- [CI and screenshots](ci.md): what CI checks, and how screenshots reach this repository
- [API guidelines](api-guidelines.md): for contributors: `#[non_exhaustive]`, options structs, what's public, and the audit that checks it
