//! Stipple's platform layer.
//!
//! This is the **only** crate with per-OS code. It owns native windowing,
//! input, IME, clipboard, DPI, vsync, and surface acquisition, and exposes
//! them through a small platform-neutral vocabulary: [`Event`],
//! [`WindowAttributes`], [`WindowRequest`], [`WindowInfo`], and services such as
//! [`clipboard`], [`dialog`] and [`notify`] (gamepads are
//! [`crate::gamepad`]). Everything above
//! this layer (`stipple::core`, widgets, …) is free of platform `cfg`s.
//!
//! Backends live under [`backend`] and are selected by `cfg`. A headless
//! backend is always available and implements the full contract without
//! touching any OS API — it powers tests and the golden-image conformance
//! suite. The native **X11** backend is pure-socket
//! and safe; native backends that require OS FFI (e.g. Win32) opt into
//! `unsafe` per-module via `#[allow(unsafe_code)]`.

// Unsafe is denied crate-wide and re-allowed only on the FFI backend modules
// that genuinely need it (the X11 and headless backends stay safe).
#![deny(unsafe_code)]

// Public only for the repository's `a11ydemo` and `filedialog` harness
// examples, which drive the D-Bus client and the mock file portal directly.
#[cfg(any(target_os = "linux", target_os = "fullrust"))]
#[doc(hidden)]
pub mod a11y;
/// Platform-neutral accessibility tree handed to each backend's OS bridge.
pub(crate) mod access;
/// JNI access for Android APIs Stipple doesn't wrap: the `JavaVM`, the
/// activity, the application context, activities started for a result, the
/// main thread.
#[cfg(target_os = "android")]
pub mod android;
/// Files the app was packaged with: the APK's assets, the bundle's
/// resources, a directory next to the executable, the web server's.
mod assets;
/// The AT-SPI bridge X11 and Wayland windows serve their trees through.
#[cfg(any(target_os = "linux", target_os = "fullrust"))]
pub(crate) mod atspi;
/// Keeping the screen awake on desktops.
pub(crate) mod awake;
/// Predictive back: whether the app would go back, and the gesture's progress.
pub(crate) mod back;
pub mod backend;
/// The badge picture drawn for a Windows taskbar button's overlay icon.
#[cfg(any(target_os = "windows", test))]
pub(crate) mod badge;
/// The app's directories (data, config, cache, temp) and bundle information
/// (identifier, name, version, build number).
mod bundle;
pub mod clipboard;
/// Dead keys and compose sequences from the libX11 Compose file (X11 and
/// Wayland, where composing is the client's job).
#[cfg_attr(
    not(any(target_os = "linux", target_os = "fullrust")),
    allow(dead_code)
)]
pub(crate) mod compose;
/// A writer for the Dalvik executables the Android backend loads at run time
/// (and the one an APK carries, from [`android_receiver_dex`] on any host).
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
pub(crate) mod dex;
/// GPU frames handed to the compositor as `dma-buf`s (Wayland).
#[cfg(any(target_os = "linux", target_os = "fullrust"))]
#[cfg_attr(
    any(target_os = "fullrust", not(any(feature = "gl", feature = "vk"))),
    allow(dead_code)
)]
pub(crate) mod dmabuf;
/// The edit menu over a text field's selection on a touch screen.
mod edit_menu;
/// App extensions (`NSExtensionMain`) and app groups' shared containers.
mod extension;

/// A `classes.dex` for an Android APK holding the `org.stipple.android.Alarm`
/// broadcast receiver, which shows the app's
/// [scheduled notifications](schedule_notification) when its process isn't
/// running, and the `org.stipple.android.Tapped` activity, which reports a
/// tap on one while the app's activity runs: both load the native library
/// `lib` (the `android.app.lib_name` of the app's `NativeActivity`,
/// `stipple_android` for `libstipple_android.so`). Write it from a build
/// script (or a host tool) into the APK as `classes.dex`, set
/// `android:hasCode="true"`, and declare the receiver and the activity in the
/// manifest; see `docs/platforms/android.md`.
// Hidden: an Android packaging step, not an app API.
#[doc(hidden)]
pub fn android_receiver_dex(lib: &str) -> Vec<u8> {
    dex::receiver_dex(lib)
}
pub mod dialog;
mod error;
mod event;
// Images in another API's memory (dma-buf, IOSurface, DXGI shared handles,
// AHardwareBuffer), drawn without a copy; public as `render::external`.
pub(crate) mod external;
/// The font the system's own text falls back to for a character (Core Text).
#[cfg(any(target_os = "macos", target_os = "ios"))]
#[allow(unsafe_code)]
pub(crate) mod font_match;
pub mod frame;
// Static, libc-free Linux (`x86_64-unknown-linux-fullrust`): the few C
// library functions the Linux backends declare, as raw system calls.
#[cfg(target_os = "fullrust")]
#[allow(unsafe_code)]
mod fullrust;
/// Gamepads: connection, buttons and axes on a standard layout, rumble.
pub(crate) mod gamepad;
/// Game sign-in, achievements and leaderboards: Game Center, Play Games.
pub(crate) mod games;
/// URLs that open the app (custom schemes, universal links, App Links), for
/// `App::on_open_url`.
pub(crate) mod incoming_url;
/// Key and scroll translation tables shared by the native backends.
mod input;
/// Android's `InputConnection` model of a Stipple text field.
#[cfg(any(target_os = "android", test))]
pub(crate) mod input_connection;
/// The on-screen keyboard's hints for a text field, and their platform tables.
pub(crate) mod input_hints;
/// One running instance per app: a second launch forwards itself.
pub(crate) mod instance;
/// Raw key events: physical keys, key text, left/right modifiers, repeat.
mod key;
/// X11 keysym names and their Unicode characters (generated table).
#[cfg_attr(
    not(any(target_os = "linux", target_os = "fullrust")),
    allow(dead_code)
)]
mod keysyms;
/// The user's preferred languages and formatting settings.
pub(crate) mod locale;
/// The system's media controls and media keys: what plays, and the
/// commands from there.
pub(crate) mod media;
/// Keyboard shortcuts and the native menu bar description.
pub(crate) mod menu;
/// OS-drawn controls and system appearance for the native theme.
pub mod native;
/// Network connectivity: online, the transport, metered, constrained.
pub(crate) mod network;
/// Runtime permissions: the camera, the microphone, notifications, photos,
/// the location.
pub mod permission;
/// Orientations: which way the screen is turned, and which ways it may turn.
/// A window's placement, kept across runs (`App::remember_window`).
pub(crate) mod placement;
mod pointer;
/// The store's review prompt: StoreKit, Google Play's In-App Review.
pub(crate) mod review;
// Public only for the repository's `contentproc` harness example.
#[cfg(any(target_os = "linux", target_os = "fullrust"))]
#[doc(hidden)]
pub mod sandbox;
/// The app's state, kept across process death (Android's saved instance state).
mod saved_state;
/// File-descriptor passing over a Unix socket (`SCM_RIGHTS`) — the transport for
/// DRI3/Present GPU buffers and the browser content-process IPC.
// Public only for the repository's `contentproc` harness example.
#[cfg(any(target_os = "linux", target_os = "fullrust"))]
#[doc(hidden)]
pub mod scm;
mod screen;
/// Secure keyboard entry (macOS) while a password field has focus.
mod secure;
/// Secrets kept by the OS: the Keychain, the Android Keystore, Credential
/// Manager, the Secret Service.
pub(crate) mod secure_store;
/// Opening URLs and files in the default app, notifications, and the plumbing
/// behind tray icons.
pub(crate) mod shell;
// Public only for the repository's `contentproc` harness example.
#[cfg(any(target_os = "linux", target_os = "fullrust"))]
#[doc(hidden)]
pub mod shm;
/// In-app purchases: StoreKit, Google Play Billing, a mock.
pub(crate) mod store;
/// The text store behind the Windows Text Services Framework bridge, without
/// the COM (unit-tested everywhere).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) mod text_store;
pub mod time;
/// Hand-written UI Automation provider (Windows accessibility bridge).
// Public only for the repository's `uiademo` harness example, which runs its
// self-test.
#[cfg(target_os = "windows")]
#[doc(hidden)]
pub mod uia;
/// The UI Automation bridge's COM-free logic (unit-tested everywhere).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) mod uia_logic;
/// Waking the event loop from timers and other threads.
pub(crate) mod wake;
mod window;

pub(crate) use access::{A11yNode, A11yRole};
pub use assets::{AssetError, AssetFd, AssetReader, Assets, assets, set_assets_dir};
pub use back::{BackEdge, BackGesture, back_enabled, set_back_enabled};
pub(crate) use bundle::declared_name;
pub use bundle::{AppDirs, AppInfo, app_info, dirs, set_app_info};
pub use edit_menu::{EditAction, EditMenu};
pub use error::PlatformError;
pub(crate) use event::apple_keys;
#[cfg(test)]
pub(crate) use event::with_apple_keys;
pub use event::{
    ButtonState, DragOffer, DropData, Event, Ime, KeyCode, Lifecycle, Modifiers, PointerButton,
    SCROLL_LINE_PX, ScrollDelta, ScrollPhase, ScrollUnit, Touch, TouchPhase, WindowId,
    file_uri_to_path, parse_uri_list, path_to_file_uri, uri_list,
};
pub use extension::{extension_main, shared_dir};
pub use games::{GamePlayer, GameServices, GameServicesError, GameServicesKind, game_services};
pub(crate) use input_hints::InputHints;
pub use input_hints::{Autocapitalize, Autofill, EnterAction, InputKind};
pub use instance::{Launch, forward_launch};
pub use key::{
    KeyEvent, KeyLocation, ModifierSides, OptionAsMeta, PhysicalKey, consume_key, handle_back,
};
pub(crate) use locale::utc_offset;
pub use locale::{locale, preferred_languages, set_preferred_languages};
pub use media::{MediaCommand, MediaMetadata, MediaSession, PlaybackState};
pub(crate) use menu::{DOCK_ID_BASE, NativeMenu, NativeMenuBar, NativeTray, TRAY_ID_BASE};
pub(crate) use menu::{MenuPopup, Shortcut};
pub use menu::{mnemonic, mnemonic_at, mnemonic_range};
pub use network::{NetworkStatus, Transport, network};
pub use placement::WindowPlacement;
pub use pointer::{
    DoubleClick, double_click, pointer_modifiers, set_double_click, set_pointer_modifiers,
};
pub use review::{ReviewRequest, request_review};
pub use saved_state::{save_state, take_restored_state};
pub use screen::{Orientation, Orientations};
pub(crate) use secure::PasswordFocus;
pub use secure::{secure_input, set_secure_input};
pub use secure_store::{SecureStore, SecureStoreError, secure_store};
pub use shell::{
    Haptic, Notification, NotificationTime, ScheduledNotification, Share, ShareFile, ShareOutcome,
    cancel_all_notifications, cancel_notification, haptic, notify, open_path, open_url,
    pending_notifications, schedule_notification, share, tray_shown,
};
pub use store::{
    MockOutcome, MockStore, Product, ProductId, ProductKind, PurchaseResult, Store, StoreError,
    StoreKind, Transaction, TransactionState, store,
};
pub use window::{
    CursorIcon, ImeState, UserAttention, WindowAttributes, WindowInfo, WindowRequest,
};
pub(crate) use window::{DragLift, Window};
#[cfg_attr(not(feature = "gpu"), allow(unused_imports))]
pub(crate) use window::{GpuLayer, Headroom};
#[cfg_attr(
    not(any(target_os = "windows", target_os = "macos")),
    allow(unused_imports)
)]
pub(crate) use window::{app_confirms_quit, set_app_confirms_quit};

/// What a window should do after the application handles an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ControlFlow {
    /// Continue running; wake again as soon as more events arrive.
    // Part of the backend contract; nothing asks for it today.
    #[allow(dead_code)]
    Poll,
    /// Continue running; sleep until the next event.
    Wait,
    /// Tear down the window / event loop.
    Exit,
}
