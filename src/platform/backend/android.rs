//! A native Android backend over the NDK's C API (`libandroid`), with no NDK
//! crate (`ndk`, `ndk-glue`, `android-activity`): the "talk to the OS directly"
//! policy. Android-only.
//!
//! Apps run in a `NativeActivity`. Android calls the app's
//! `ANativeActivity_onCreate` on its main (Java) thread; the app hands that to
//! [`start`], which registers the activity callbacks and runs the app's own
//! `main` on a thread of its own, the UI thread. There [`App::run`] reaches
//! `run`, which drives everything from an `ALooper`:
//!
//! - **Lifecycle.** Each activity callback queues a command and writes a byte
//!   to a pipe the looper watches. Callbacks the framework needs finished before
//!   it continues (the window or input queue going away, a redraw, the activity
//!   being destroyed) wait until the UI thread has handled them, the same
//!   handshake as the NDK's `android_native_app_glue`.
//! - **Input.** The `AInputQueue` is attached to the looper. Touches become
//!   pointer events for the first finger, the mouse its buttons, hover and
//!   wheel, and keys go through the device's key character map (over JNI) so
//!   any layout types the right characters.
//! - **Wakeups.** `platform::wake` interrupts the poll with
//!   `ALooper_wake`, and timers bound its timeout.
//! - **Frames.** `AChoreographer` paces animations at the display's refresh.
//! - **The window.** The software [`Pixmap`] is copied into the
//!   `ANativeWindow`'s buffer (`ANativeWindow_lock`), at the content rectangle
//!   the system leaves free of its bars; the rest takes the background color.
//!
//! - **Run-time classes.** A host `View` on top of the activity, written as
//!   a dex file at start-up (see `classes`), gives input methods an
//!   `InputConnection` (`ime`) and accessibility services a node per element
//!   (`a11y`).
//! - **Back and the lifecycle.** The Back key is [`Event::BackRequested`]
//!   (the system's default only when unhandled), and on Android 13 and later
//!   predictive back's `OnBackInvokedCallback` (see `back`); pause, resume
//!   and memory warnings are [`Event::Lifecycle`], and `onSaveInstanceState`
//!   is [`Event::SaveState`], kept in the activity's saved `Bundle`.
//!
//! The scale factor is the screen density over 160 dpi, and the native theme
//! follows the configuration's night mode and, on Android 12 and later, the
//! wallpaper's accent color.
//!
//! [`App::run`]: crate::App::run
#![allow(unsafe_code)]

use core::ffi::{c_char, c_int, c_long, c_void};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Instant;

use crate::geometry::{PhysicalSize, Point, Rect, ScaleFactor};
use crate::platform::ControlFlow;
use crate::platform::error::PlatformError;
use crate::platform::event::{ButtonState, Event, PointerButton, WindowId};
use crate::platform::input;
use crate::platform::window::{Window, WindowAttributes};
use crate::render::{Pixmap, Surface};

/// Accessibility: the host view's node provider (TalkBack, `uiautomator`).
mod a11y;
/// Scheduled notifications: `AlarmManager` and the broadcast receivers.
mod alarm;
/// Audio focus and the "becoming noisy" broadcast, for the audio session.
pub(crate) mod audio_focus;
/// Predictive back: the `OnBackInvokedCallback` (Android 13 and later).
mod back;
/// In-app purchases: the Play Billing Library over JNI.
pub(crate) mod billing;
/// The Java classes defined at run time: the host view and friends.
mod classes;
/// Dead keys on hardware keyboards (JVM-free, tested on hosts).
mod dead_keys;
/// Where a dex file goes on Android 7, which loads it from a file (JVM-free,
/// tested on hosts).
mod dex_file;
/// Drops from other apps: `onDragEvent` on the host view.
mod drag;
/// The system's edit menu over a text field: a floating `ActionMode`.
mod edit_menu;
// The app's FileProvider, for files dragged out of it.
mod files;
/// A folder picked as a Storage Access Framework document tree.
mod folder;
/// HDR output: the display's headroom, the window's color mode.
mod hdr;
/// The input method's `InputConnection` to the focused text field.
mod ime;
/// The geometry of the system bars' insets (Android-free, tested on hosts).
mod insets;
/// JNI access for apps: the `JavaVM`, the activity, the application
/// context, activities started for a result, the main thread.
pub(crate) mod java;
/// Hand-written JNI for the clipboard, key characters and the accent color.
mod jni;
/// The media notification's buttons (JVM-free, tested on hosts).
mod media_buttons;
/// The media session's `MediaStyle` notification and its foreground
/// service.
mod media_notification;
/// The media session: `android.media.session.MediaSession`.
#[cfg_attr(test, allow(dead_code))]
pub(crate) mod media_session;
/// The default network: a `ConnectivityManager.NetworkCallback`.
#[cfg_attr(test, allow(dead_code))]
pub(crate) mod network;
/// Notifications through `NotificationManager`.
mod notify;
/// URLs that open the app: the `Link` activity's `VIEW` intents.
mod open_url;
/// Runtime permissions: `checkSelfPermission` and `requestPermissions`.
pub(crate) mod permission;
/// Where a permission stands, and the list of those asked for (JVM-free,
/// tested on hosts).
mod permission_state;
/// The Storage Access Framework's document picker.
mod pick;
/// Google Play's In-App Review, and the task listeners of Play's libraries.
pub(crate) mod play;
/// Play Games Services v2: sign-in, achievements, leaderboards.
pub(crate) mod play_games;
/// The app's activity-result requests by request code (JVM-free, tested on
/// hosts).
mod requests;
/// The system bars' insets, edge to edge, the orientation.
mod screen;
/// Secrets: values sealed by an `AndroidKeyStore` key, in no-backup files.
pub(crate) mod secure_store;
/// The share sheet: `ACTION_SEND` through the chooser.
mod share;
/// Text attribute runs as a node text's spans (JVM-free, tested on hosts).
mod text_spans;
/// Translucent windows.
mod translucent;

pub(crate) use alarm::{cancel_scheduled, pending_scheduled, schedule};
pub(crate) use folder::DocumentTree;
pub(crate) use notify::notify;
pub(crate) use pick::{create_document, open_document, open_document_tree};
pub(crate) use share::share;

// ---- NDK FFI ----------------------------------------------------------------

/// WINDOW_FORMAT_RGBX_8888: the same layout, shown opaque.
const WINDOW_FORMAT_RGBX_8888: i32 = 2;

/// `ANativeWindow_Buffer`: the locked back buffer. `stride` is in **pixels**.
#[repr(C)]
struct ANativeWindowBuffer {
    width: i32,
    height: i32,
    stride: i32,
    format: i32,
    bits: *mut c_void,
    reserved: [u32; 6],
}

pub(crate) use insets::ARect;

const ALOOPER_PREPARE_ALLOW_NON_CALLBACKS: c_int = 1;
const ALOOPER_EVENT_INPUT: c_int = 1;
const ALOOPER_POLL_CALLBACK: c_int = -2;
const ALOOPER_POLL_ERROR: c_int = -4;
/// AWINDOW_FLAG_FULLSCREEN: hide the status bar.
const AWINDOW_FLAG_FULLSCREEN: u32 = 0x400;
/// AWINDOW_FLAG_KEEP_SCREEN_ON.
const AWINDOW_FLAG_KEEP_SCREEN_ON: u32 = 0x80;
/// Looper idents for the command pipe and the input queue.
const LOOPER_ID_COMMAND: c_int = 1;
const LOOPER_ID_INPUT: c_int = 2;

const AINPUT_EVENT_TYPE_KEY: i32 = 1;
const AINPUT_EVENT_TYPE_MOTION: i32 = 2;
const AKEY_EVENT_ACTION_DOWN: i32 = 0;
const AKEY_EVENT_ACTION_UP: i32 = 1;
const AKEYCODE_BACK: i32 = 4;
const AMOTION_EVENT_ACTION_MASK: i32 = 0xff;
const AMOTION_EVENT_ACTION_DOWN: i32 = 0;
const AMOTION_EVENT_ACTION_UP: i32 = 1;
const AMOTION_EVENT_ACTION_MOVE: i32 = 2;
const AMOTION_EVENT_ACTION_CANCEL: i32 = 3;
const AMOTION_EVENT_ACTION_POINTER_DOWN: i32 = 5;
const AMOTION_EVENT_ACTION_POINTER_UP: i32 = 6;
const AMOTION_EVENT_ACTION_HOVER_MOVE: i32 = 7;
const AMOTION_EVENT_ACTION_SCROLL: i32 = 8;
const AMOTION_EVENT_ACTION_HOVER_ENTER: i32 = 9;
const AMOTION_EVENT_ACTION_HOVER_EXIT: i32 = 10;
const AMOTION_EVENT_ACTION_BUTTON_PRESS: i32 = 11;
const AMOTION_EVENT_ACTION_BUTTON_RELEASE: i32 = 12;
const AMOTION_EVENT_AXIS_VSCROLL: i32 = 9;
const AMOTION_EVENT_AXIS_HSCROLL: i32 = 10;
const AMOTION_EVENT_BUTTON_SECONDARY: i32 = 2;
const AMOTION_EVENT_BUTTON_TERTIARY: i32 = 4;
const AMOTION_EVENT_TOOL_TYPE_FINGER: i32 = 1;
const AMOTION_EVENT_TOOL_TYPE_MOUSE: i32 = 3;
/// Meta-state bits for Ctrl and Meta (either side), which make a key a
/// shortcut rather than typing.
const AMETA_CTRL_MASK: i32 = 0x7000;
const AMETA_META_MASK: i32 = 0x7_0000;

const ACONFIGURATION_DENSITY_DEFAULT: i32 = 0;
const ACONFIGURATION_DENSITY_MEDIUM: i32 = 160;
const ACONFIGURATION_DENSITY_ANY: i32 = 0xfffe;
const ACONFIGURATION_UI_MODE_NIGHT_YES: i32 = 2;

#[link(name = "android")]
unsafe extern "C" {
    fn ANativeWindow_setBuffersGeometry(
        window: *mut c_void,
        width: i32,
        height: i32,
        format: i32,
    ) -> i32;
    fn ANativeWindow_lock(
        window: *mut c_void,
        out_buffer: *mut ANativeWindowBuffer,
        in_out_dirty_bounds: *mut c_void,
    ) -> i32;
    fn ANativeWindow_unlockAndPost(window: *mut c_void) -> i32;
    /// The window's current drawable width in pixels.
    pub fn ANativeWindow_getWidth(window: *mut c_void) -> i32;
    /// The window's current drawable height in pixels.
    pub fn ANativeWindow_getHeight(window: *mut c_void) -> i32;
    fn ANativeWindow_acquire(window: *mut c_void);
    fn ANativeWindow_release(window: *mut c_void);

    fn ANativeActivity_finish(activity: *mut ANativeActivity);
    fn ANativeActivity_showSoftInput(activity: *mut ANativeActivity, flags: u32);
    fn ANativeActivity_hideSoftInput(activity: *mut ANativeActivity, flags: u32);
    fn ANativeActivity_setWindowFlags(activity: *mut ANativeActivity, add: u32, remove: u32);

    fn ALooper_prepare(opts: c_int) -> *mut c_void;
    fn ALooper_forThread() -> *mut c_void;
    fn ALooper_acquire(looper: *mut c_void);
    fn ALooper_release(looper: *mut c_void);
    fn ALooper_wake(looper: *mut c_void);
    fn ALooper_addFd(
        looper: *mut c_void,
        fd: c_int,
        ident: c_int,
        events: c_int,
        callback: *const c_void,
        data: *mut c_void,
    ) -> c_int;
    fn ALooper_removeFd(looper: *mut c_void, fd: c_int) -> c_int;
    fn ALooper_pollOnce(
        timeout_ms: c_int,
        out_fd: *mut c_int,
        out_events: *mut c_int,
        out_data: *mut *mut c_void,
    ) -> c_int;

    fn AInputQueue_attachLooper(
        queue: *mut c_void,
        looper: *mut c_void,
        ident: c_int,
        callback: *const c_void,
        data: *mut c_void,
    );
    fn AInputQueue_detachLooper(queue: *mut c_void);
    fn AInputQueue_getEvent(queue: *mut c_void, out_event: *mut *mut c_void) -> i32;
    fn AInputQueue_preDispatchEvent(queue: *mut c_void, event: *mut c_void) -> i32;
    fn AInputQueue_finishEvent(queue: *mut c_void, event: *mut c_void, handled: c_int);

    fn AInputEvent_getType(event: *const c_void) -> i32;
    fn AInputEvent_getDeviceId(event: *const c_void) -> i32;
    fn AInputEvent_getSource(event: *const c_void) -> i32;
    fn AKeyEvent_getAction(event: *const c_void) -> i32;
    fn AKeyEvent_getKeyCode(event: *const c_void) -> i32;
    fn AKeyEvent_getMetaState(event: *const c_void) -> i32;
    fn AKeyEvent_getScanCode(event: *const c_void) -> i32;
    fn AKeyEvent_getRepeatCount(event: *const c_void) -> i32;
    fn AKeyEvent_getFlags(event: *const c_void) -> i32;
    fn AMotionEvent_getAction(event: *const c_void) -> i32;
    fn AMotionEvent_getMetaState(event: *const c_void) -> i32;
    fn AMotionEvent_getButtonState(event: *const c_void) -> i32;
    fn AMotionEvent_getPointerCount(event: *const c_void) -> usize;
    fn AMotionEvent_getPointerId(event: *const c_void, index: usize) -> i32;
    fn AMotionEvent_getToolType(event: *const c_void, index: usize) -> i32;
    fn AMotionEvent_getX(event: *const c_void, index: usize) -> f32;
    fn AMotionEvent_getY(event: *const c_void, index: usize) -> f32;
    fn AMotionEvent_getAxisValue(event: *const c_void, axis: i32, index: usize) -> f32;

    fn AConfiguration_new() -> *mut c_void;
    fn AConfiguration_delete(config: *mut c_void);
    fn AConfiguration_fromAssetManager(config: *mut c_void, assets: *mut c_void);
    fn AConfiguration_getDensity(config: *const c_void) -> i32;
    fn AConfiguration_getUiModeNight(config: *const c_void) -> i32;
}

#[link(name = "log")]
unsafe extern "C" {
    fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
}

unsafe extern "C" {
    fn pipe2(fds: *mut c_int, flags: c_int) -> c_int;
    fn dup2(old: c_int, new: c_int) -> c_int;
    fn read(fd: c_int, buf: *mut c_void, n: usize) -> isize;
    fn write(fd: c_int, buf: *const c_void, n: usize) -> isize;
    fn close(fd: c_int) -> c_int;
    fn malloc(size: usize) -> *mut c_void;
}

const O_NONBLOCK: c_int = 0o4000;
const O_CLOEXEC: c_int = 0o2_000_000;

/// `ANativeActivityCallbacks` — the lifecycle/window function-pointer table a
/// `NativeActivity` invokes. Only the fields a backend wires up need non-null
/// pointers; the rest stay null. Field order matches `native_activity.h`.
#[repr(C)]
#[derive(Debug)]
pub(crate) struct ANativeActivityCallbacks {
    pub on_start: Option<unsafe extern "C" fn(*mut ANativeActivity)>,
    pub on_resume: Option<unsafe extern "C" fn(*mut ANativeActivity)>,
    pub on_save_instance_state:
        Option<unsafe extern "C" fn(*mut ANativeActivity, *mut usize) -> *mut c_void>,
    pub on_pause: Option<unsafe extern "C" fn(*mut ANativeActivity)>,
    pub on_stop: Option<unsafe extern "C" fn(*mut ANativeActivity)>,
    pub on_destroy: Option<unsafe extern "C" fn(*mut ANativeActivity)>,
    pub on_window_focus_changed: Option<unsafe extern "C" fn(*mut ANativeActivity, i32)>,
    pub on_native_window_created: Option<unsafe extern "C" fn(*mut ANativeActivity, *mut c_void)>,
    pub on_native_window_resized: Option<unsafe extern "C" fn(*mut ANativeActivity, *mut c_void)>,
    pub on_native_window_redraw_needed:
        Option<unsafe extern "C" fn(*mut ANativeActivity, *mut c_void)>,
    pub on_native_window_destroyed: Option<unsafe extern "C" fn(*mut ANativeActivity, *mut c_void)>,
    pub on_input_queue_created: Option<unsafe extern "C" fn(*mut ANativeActivity, *mut c_void)>,
    pub on_input_queue_destroyed: Option<unsafe extern "C" fn(*mut ANativeActivity, *mut c_void)>,
    pub on_content_rect_changed: Option<unsafe extern "C" fn(*mut ANativeActivity, *const ARect)>,
    pub on_configuration_changed: Option<unsafe extern "C" fn(*mut ANativeActivity)>,
    pub on_low_memory: Option<unsafe extern "C" fn(*mut ANativeActivity)>,
}

/// `ANativeActivity` — the activity handed to `ANativeActivity_onCreate`, which
/// the app passes on to [`start`]. Opaque to apps; the field order matches
/// `native_activity.h`.
#[repr(C)]
#[derive(Debug)]
pub struct ANativeActivity {
    pub(crate) callbacks: *mut ANativeActivityCallbacks,
    pub(crate) vm: *mut c_void,
    pub(crate) env: *mut c_void,
    pub(crate) clazz: *mut c_void,
    pub(crate) internal_data_path: *const c_char,
    pub(crate) external_data_path: *const c_char,
    pub(crate) sdk_version: i32,
    pub(crate) instance: *mut c_void,
    pub(crate) asset_manager: *mut c_void,
    pub(crate) obb_path: *const c_char,
}

/// Write `msg` to logcat under the `stipple` tag.
pub(crate) fn log(msg: &str) {
    const ANDROID_LOG_INFO: c_int = 4;
    if let Ok(text) = std::ffi::CString::new(msg) {
        unsafe { __android_log_write(ANDROID_LOG_INFO, c"stipple".as_ptr(), text.as_ptr()) };
    }
}

/// Send the process's stdout and stderr to logcat, line by line, so `println!`
/// and Stipple's own diagnostics show up in `adb logcat`. Done once.
///
/// Each stream gets its own pipe, and its lines are put back together apart
/// from the other's. stdout is line-buffered and writes a whole line at once,
/// but stderr isn't buffered, so `eprintln!` writes a line in pieces (each
/// argument, then the newline); through one shared pipe, a `println!` from
/// another thread could land between them and cut the line in two.
fn redirect_stdio() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        forward_to_logcat(1, "stipple-stdout");
        forward_to_logcat(2, "stipple-stderr");
    });
}

/// Point file descriptor `fd` at a new pipe, and log what comes out of it, a
/// line at a time, on a thread called `name`.
fn forward_to_logcat(fd: c_int, name: &str) {
    let mut fds = [0 as c_int; 2];
    if unsafe { pipe2(fds.as_mut_ptr(), O_CLOEXEC) } != 0 {
        return;
    }
    let (rd, wr) = (fds[0], fds[1]);
    unsafe {
        dup2(wr, fd);
        close(wr);
    }
    let _ = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let mut pending = Vec::new();
            let mut buf = [0u8; 1024];
            loop {
                let n = unsafe { read(rd, buf.as_mut_ptr().cast(), buf.len()) };
                if n <= 0 {
                    break;
                }
                pending.extend_from_slice(&buf[..n as usize]);
                while let Some(i) = pending.iter().position(|&b| b == b'\n') {
                    let line: Vec<u8> = pending.drain(..=i).collect();
                    log(String::from_utf8_lossy(&line[..i]).trim_end());
                }
            }
        });
}

// ---- The activity, shared with the Java main thread -------------------------

/// A lifecycle event from an activity callback, handled on the UI thread.
#[derive(Clone, Debug)]
enum Command {
    Start,
    Resume,
    Pause,
    Stop,
    Destroy,
    Focus(bool),
    /// An `ANativeWindow*`, acquired by the callback for the UI thread.
    WindowCreated(usize),
    WindowResized,
    RedrawNeeded,
    WindowDestroyed,
    /// An `AInputQueue*`.
    InputQueueCreated(usize),
    InputQueueDestroyed,
    ContentRect(ARect),
    /// The system bars' and the keyboard's insets (see [`screen`]).
    Insets(insets::WindowInsets),
    ConfigChanged,
    LowMemory,
    /// An event for the app from the main thread (a key an accessibility
    /// action types, a key the input method's action key stands for).
    Deliver(Event),
    /// An accessibility action on the node of this identity, from the main
    /// thread: its events are worked out as the UI thread takes it, from
    /// the tree of the frame shown then, wherever the node is in it (see
    /// [`a11y::resolve`]).
    A11y(u64, a11y::Act),
    /// An edit from the input method's connection (see [`ime`]).
    Ime(crate::platform::event::Ime),
    /// Back, from predictive back's callback (see [`back`]).
    Back,
    /// A drag from another app over the host view (see [`drag`]).
    Drag(drag::Drag),
    /// `onSaveInstanceState`: ask the app for the state to keep.
    SaveState,
    /// The document picker's answer to request `id` (see [`pick`]).
    Picked(u32, pick::Outcome),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// The UI thread hasn't reached [`run`] yet; commands queue up.
    Starting,
    Running,
    /// The loop has ended (or never will): callbacks no longer wait.
    Exited,
}

#[derive(Debug)]
struct Shared {
    queue: VecDeque<Command>,
    /// How many commands were queued, and how many the UI thread handled.
    posted: u64,
    done: u64,
    phase: Phase,
}

/// One activity: what its callbacks share with the UI thread. The callbacks
/// reach it through `ANativeActivity::instance`, the UI thread through an
/// `Arc` of its own.
#[derive(Debug)]
struct Instance {
    activity: *mut ANativeActivity,
    /// The command pipe: callbacks write a byte, the looper watches the read end.
    pipe: (c_int, c_int),
    shared: Mutex<Shared>,
    cond: Condvar,
    /// The way back to the main thread, for the calls Android wants made
    /// there: a pipe its looper watches, and what the UI thread asked for.
    main_looper: *mut c_void,
    main_pipe: (c_int, c_int),
    requests: Mutex<MainRequests>,
    /// What the app saved for `onSaveInstanceState`.
    saved: Mutex<Option<Vec<u8>>>,
}

/// Work the UI thread hands to the main thread.
#[derive(Debug, Default)]
struct MainRequests {
    /// Color the system bars: the background as ARGB (0, transparent, edge
    /// to edge), and whether the status bar's and the navigation bar's are
    /// light.
    bars: Option<(u32, (bool, bool))>,
    /// Show (`true`) or hide the soft keyboard.
    soft_input: Option<bool>,
    /// Tell the input method the field changed.
    ime: Option<crate::platform::input_connection::Sync>,
    /// Tell accessibility services the tree changed.
    a11y: a11y::Changes,
    /// Back wasn't handled: do the system's default.
    back: bool,
    /// Register predictive back's callback (`true`), or unregister it.
    back_callback: Option<bool>,
    /// Run the input connection's self-test.
    self_test: bool,
    /// Other work, run with the main thread's env and the activity.
    jobs: Vec<MainJob>,
}

/// Work for the main thread: run with its env and the activity object.
struct MainJob(Box<MainFn>);

type MainFn = dyn FnOnce(&jni::Jni, jni::JObject) + Send;

impl std::fmt::Debug for MainJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MainJob")
    }
}

/// Run `job` on the main thread, with its env and the activity. `false` if
/// no activity is alive. Safe from any thread.
fn run_on_main(job: impl FnOnce(&jni::Jni, jni::JObject) + Send + 'static) -> bool {
    let current = CURRENT.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let Some(instance) = current else {
        return false;
    };
    instance.request(|r| r.jobs.push(MainJob(Box::new(job))));
    true
}

// The activity pointer is only dereferenced while the activity lives (until
// the UI thread has handled `Destroy`, which `onDestroy` waits for), and the
// rest is behind the mutex.
unsafe impl Send for Instance {}
unsafe impl Sync for Instance {}

impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            close(self.pipe.0);
            close(self.pipe.1);
            close(self.main_pipe.0);
            close(self.main_pipe.1);
        }
    }
}

impl Instance {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Queue `cmd` for the UI thread; with `sync`, wait until it has been
    /// handled. Returns `false` if the loop has ended, so nobody will.
    fn post(&self, cmd: Command, sync: bool) -> bool {
        let mut s = self.lock();
        if s.phase == Phase::Exited {
            return false;
        }
        s.queue.push_back(cmd);
        s.posted += 1;
        let seq = s.posted;
        unsafe { write(self.pipe.1, [1u8].as_ptr().cast(), 1) };
        while sync && s.done < seq && s.phase != Phase::Exited {
            s = self.cond.wait(s).unwrap_or_else(|e| e.into_inner());
        }
        true
    }

    /// Ask the main thread to do something (see [`MainRequests`]).
    fn request(&self, f: impl FnOnce(&mut MainRequests)) {
        f(&mut self.requests.lock().unwrap_or_else(|e| e.into_inner()));
        unsafe { write(self.main_pipe.1, [1u8].as_ptr().cast(), 1) };
    }

    fn next(&self) -> Option<Command> {
        self.lock().queue.pop_front()
    }

    /// The UI thread finished a command taken with [`next`](Self::next).
    fn handled(&self) {
        self.lock().done += 1;
        self.cond.notify_all();
    }

    fn set_phase(&self, phase: Phase) {
        let mut s = self.lock();
        s.phase = phase;
        if phase == Phase::Exited {
            // Nobody will handle what's left; let go of the windows in it.
            for cmd in s.queue.drain(..) {
                if let Command::WindowCreated(w) = cmd {
                    unsafe { ANativeWindow_release(w as *mut c_void) };
                }
            }
        }
        drop(s);
        self.cond.notify_all();
    }
}

/// The running activity, for the clipboard and the system look, which can be
/// asked for from any thread.
static CURRENT: Mutex<Option<Arc<Instance>>> = Mutex::new(None);

thread_local! {
    /// The activity of the UI thread [`start`] spawned, until [`run`] takes it.
    static PENDING: RefCell<Option<Arc<Instance>>> = const { RefCell::new(None) };
}

/// Queue `cmd` for the UI thread of the current activity, if one is alive.
/// From the main thread (the run-time classes' natives).
fn post_command(cmd: Command) {
    let current = CURRENT.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(instance) = current {
        instance.post(cmd, false);
    }
}

/// Drive the text field that has focus through the host view's
/// `InputConnection`, as an input method would (composing, committing an
/// emoji, deleting around the caret), and log what it reads back under the
/// `stipple` tag. For tests on a device without a composing keyboard: CI's
/// emulator run calls it from `androiddemo`. Safe from any thread.
// Public only for the repository's `androiddemo` harness (CI's emulator run).
#[doc(hidden)]
pub fn input_connection_self_test() {
    let current = CURRENT.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(instance) = current {
        instance.request(|r| r.self_test = true);
    }
}

/// Start a system drag of `text` from the host view
/// (`View.startDragAndDrop` with `DRAG_FLAG_GLOBAL`), as another app's view
/// would, while a finger is down: the drag then follows the finger, and
/// wherever it is let go, over this app or another one, gets the system's
/// `DragEvent`s. For tests: CI's emulator run drags into the app's own
/// window, which receives it through the same path as a drop from another
/// app. Safe from any thread.
// Public only for the repository's `androiddemo` harness (CI's emulator run).
#[doc(hidden)]
pub fn drag_self_test(text: &str) {
    let what = drag::Dragged::Text(text.to_string());
    run_on_main(move |jni, activity| drag::start_drag(jni, activity, &what));
}

/// Like [`drag_self_test`], dragging a file instead: `bytes`, named `name`,
/// of type `mime`, put in `MediaStore`'s Downloads so the drag carries its
/// `content:` URI (Android 10 and later), which the drop copies through the
/// `ContentResolver`.
// Public only for the repository's `androiddemo` harness (CI's emulator run).
#[doc(hidden)]
pub fn drag_file_self_test(name: &str, bytes: &[u8], mime: &str) {
    let what = drag::Dragged::File(crate::platform::shell::ShareFile::new(
        name,
        bytes.to_vec(),
        mime,
    ));
    run_on_main(move |jni, activity| drag::start_drag(jni, activity, &what));
}

/// The app now would (or wouldn't) go back: register or unregister
/// predictive back's callback, on the main thread. From the UI thread.
pub(crate) fn back_enabled_changed(enabled: bool) {
    let current = CURRENT.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(instance) = current {
        instance.request(|r| r.back_callback = Some(enabled));
    }
}

/// Run `f` on the current activity, if one is alive.
fn with_activity<R>(f: impl FnOnce(&ANativeActivity) -> Option<R>) -> Option<R> {
    let current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    let instance = current.as_ref()?;
    // Valid while CURRENT holds it: `Destroy` clears CURRENT first.
    f(unsafe { &*instance.activity })
}

/// The Android API level of the device running the current activity,
/// such as 34 on Android 14. This is the system's version, independent
/// of the minimum and target SDKs in the manifest. Returns `None` when
/// there is no current activity. Safe to call from any thread.
pub fn api_level() -> Option<i32> {
    with_activity(|activity| Some(activity.sdk_version))
}

/// Start a Stipple app from `ANativeActivity_onCreate`: register the activity
/// callbacks and run `main` on a new thread, the UI thread, where it builds an
/// [`App`](crate::App) and calls [`App::run`](crate::App::run).
///
/// ```ignore
/// #[unsafe(no_mangle)]
/// pub unsafe extern "C" fn ANativeActivity_onCreate(
///     activity: *mut ANativeActivity,
///     saved_state: *mut c_void,
///     saved_state_size: usize,
/// ) {
///     unsafe { android::start(activity, saved_state, saved_state_size, main) };
/// }
/// ```
///
/// `saved_state` is what the app saved (on [`Event::SaveState`]) before
/// Android ended its process, when it starts the activity again from it: it
/// reaches the app through [`take_restored_state`](crate::platform::take_restored_state)
/// ([`App::restore_state`](crate::App::restore_state)).
///
/// Android may destroy the activity and create a new one in the same process
/// (on a configuration change the manifest doesn't declare in
/// `android:configChanges`, for one): `App::run` then returns, and `main` runs
/// again on a fresh thread for the new activity.
///
/// The process's stdout and stderr are sent to logcat, under the `stipple` tag.
///
/// # Safety
/// `activity` must be the live activity Android passed to
/// `ANativeActivity_onCreate`, and this must be called from that function.
pub unsafe fn start<F>(
    activity: *mut ANativeActivity,
    saved_state: *mut c_void,
    saved_state_size: usize,
    main: F,
) where
    F: FnOnce() + Send + 'static,
{
    if activity.is_null() {
        return;
    }
    redirect_stdio();
    // The state the app saved before the system ended it (NativeActivity
    // keeps it in the saved Bundle as a byte array).
    let restored = (!saved_state.is_null()).then(|| {
        unsafe { std::slice::from_raw_parts(saved_state as *const u8, saved_state_size) }.to_vec()
    });
    if let Some(bytes) = &restored {
        log(&format!(
            "stipple: restoring {} bytes of saved state",
            bytes.len()
        ));
    }
    crate::platform::saved_state::set_restored_state(restored);
    let (mut fds, mut main_fds) = ([0 as c_int; 2], [0 as c_int; 2]);
    unsafe {
        if pipe2(fds.as_mut_ptr(), O_NONBLOCK | O_CLOEXEC) != 0 {
            log("stipple: can't create the command pipe");
            return;
        }
        if pipe2(main_fds.as_mut_ptr(), O_NONBLOCK | O_CLOEXEC) != 0 {
            log("stipple: can't create the main-thread pipe");
            close(fds[0]);
            close(fds[1]);
            return;
        }
    }
    let instance = Arc::new(Instance {
        activity,
        pipe: (fds[0], fds[1]),
        shared: Mutex::new(Shared {
            queue: VecDeque::new(),
            posted: 0,
            done: 0,
            phase: Phase::Starting,
        }),
        cond: Condvar::new(),
        // onCreate runs on the main thread, so this is its looper.
        main_looper: unsafe { ALooper_forThread() },
        main_pipe: (main_fds[0], main_fds[1]),
        requests: Mutex::new(MainRequests::default()),
        saved: Mutex::new(None),
    });
    if !instance.main_looper.is_null() {
        unsafe {
            ALooper_acquire(instance.main_looper);
            ALooper_addFd(
                instance.main_looper,
                instance.main_pipe.0,
                ALOOPER_POLL_CALLBACK,
                ALOOPER_EVENT_INPUT,
                on_main_request as *const c_void,
                Arc::as_ptr(&instance) as *mut c_void,
            );
        }
    }
    unsafe {
        let cb = (*activity).callbacks;
        if !cb.is_null() {
            let cb = &mut *cb;
            cb.on_start = Some(on_start);
            cb.on_resume = Some(on_resume);
            cb.on_save_instance_state = Some(on_save_instance_state);
            cb.on_pause = Some(on_pause);
            cb.on_stop = Some(on_stop);
            cb.on_destroy = Some(on_destroy);
            cb.on_window_focus_changed = Some(on_window_focus_changed);
            cb.on_native_window_created = Some(on_native_window_created);
            cb.on_native_window_resized = Some(on_native_window_resized);
            cb.on_native_window_redraw_needed = Some(on_native_window_redraw_needed);
            cb.on_native_window_destroyed = Some(on_native_window_destroyed);
            cb.on_input_queue_created = Some(on_input_queue_created);
            cb.on_input_queue_destroyed = Some(on_input_queue_destroyed);
            cb.on_content_rect_changed = Some(on_content_rect_changed);
            cb.on_configuration_changed = Some(on_configuration_changed);
            cb.on_low_memory = Some(on_low_memory);
        }
        (*activity).instance = Arc::into_raw(instance.clone()) as *mut c_void;
        // The VM and the application context, for platform::android.
        java::activity_created(&*activity);
        jni::prepare_clipboard((*activity).env, (*activity).clazz);
        // The input method's connection, accessibility and memory warnings.
        classes::install(&*activity);
    }
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = Some(instance.clone());

    /// Marks the loop ended when the UI thread finishes, however it finishes,
    /// so callbacks never wait on a thread that's gone.
    struct Exit(Arc<Instance>);
    impl Drop for Exit {
        fn drop(&mut self) {
            self.0.set_phase(Phase::Exited);
        }
    }
    let spawned = std::thread::Builder::new()
        .name("stipple-main".into())
        .spawn(move || {
            let _exit = Exit(instance.clone());
            PENDING.with(|p| *p.borrow_mut() = Some(instance));
            main();
        });
    if spawned.is_err() {
        log("stipple: can't start the UI thread");
    }
}

/// The instance a callback's activity carries.
unsafe fn instance<'a>(activity: *mut ANativeActivity) -> Option<&'a Instance> {
    unsafe {
        let ptr = activity.as_ref()?.instance as *const Instance;
        ptr.as_ref()
    }
}

unsafe fn post(activity: *mut ANativeActivity, cmd: Command, sync: bool) {
    if let Some(i) = unsafe { instance(activity) } {
        i.post(cmd, sync);
    }
}

unsafe extern "C" fn on_start(a: *mut ANativeActivity) {
    unsafe { post(a, Command::Start, false) }
}
unsafe extern "C" fn on_resume(a: *mut ANativeActivity) {
    unsafe { post(a, Command::Resume, false) }
}
/// `onSaveInstanceState`: the app's state, as a `malloc`ed buffer that
/// NativeActivity copies into the saved Bundle and frees (`null`: nothing).
unsafe extern "C" fn on_save_instance_state(
    a: *mut ANativeActivity,
    size: *mut usize,
) -> *mut c_void {
    let Some(instance) = (unsafe { instance(a) }) else {
        return std::ptr::null_mut();
    };
    *instance.saved.lock().unwrap_or_else(|e| e.into_inner()) = None;
    if !instance.post(Command::SaveState, true) {
        return std::ptr::null_mut();
    }
    let Some(bytes) = instance
        .saved
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
    else {
        return std::ptr::null_mut();
    };
    unsafe {
        let buffer = malloc(bytes.len().max(1));
        if buffer.is_null() {
            return std::ptr::null_mut();
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer.cast::<u8>(), bytes.len());
        if !size.is_null() {
            *size = bytes.len();
        }
        log(&format!("stipple: saved {} bytes of state", bytes.len()));
        buffer
    }
}
unsafe extern "C" fn on_pause(a: *mut ANativeActivity) {
    unsafe { post(a, Command::Pause, true) }
}
unsafe extern "C" fn on_stop(a: *mut ANativeActivity) {
    unsafe { post(a, Command::Stop, false) }
}
unsafe extern "C" fn on_destroy(a: *mut ANativeActivity) {
    unsafe {
        post(a, Command::Destroy, true);
        classes::uninstall((*a).env);
        back::uninstall((*a).env);
        // The UI thread is done with the activity; drop the callbacks' share.
        let ptr = (*a).instance as *const Instance;
        (*a).instance = std::ptr::null_mut();
        if !ptr.is_null() {
            let instance = Arc::from_raw(ptr);
            if !instance.main_looper.is_null() {
                ALooper_removeFd(instance.main_looper, instance.main_pipe.0);
                ALooper_release(instance.main_looper);
            }
            drop(instance);
        }
    }
}

/// On the main thread, when the UI thread has asked for something: color the
/// system bars, or show or hide the soft keyboard.
unsafe extern "C" fn on_main_request(fd: c_int, _events: c_int, data: *mut c_void) -> c_int {
    let mut buf = [0u8; 64];
    while unsafe { read(fd, buf.as_mut_ptr().cast(), buf.len()) } > 0 {}
    // Valid until onDestroy removes this callback, before dropping it.
    let Some(instance) = (unsafe { (data as *const Instance).as_ref() }) else {
        return 0;
    };
    let requests =
        std::mem::take(&mut *instance.requests.lock().unwrap_or_else(|e| e.into_inner()));
    let activity = instance.activity;
    let (vm, clazz, sdk) = unsafe { ((*activity).vm, (*activity).clazz, (*activity).sdk_version) };
    if let Some((argb, light)) = requests.bars {
        unsafe { jni::style_system_bars(vm, clazz, sdk, argb, light) };
    }
    // The run-time classes' work, with this (the main) thread's env.
    let host_view = unsafe {
        jni::with_env(vm, |env| {
            if let Some(what) = requests.ime {
                ime::notify(env, what);
            }
            a11y::announce(env, requests.a11y);
            if let Some(enabled) = requests.back_callback {
                back::set(env, &*activity, enabled);
            }
            if requests.back {
                // What Back does when the app doesn't handle it: finish, or
                // (Android 12 and later, for the task's root) move to the back.
                env.call_void(clazz, c"onBackPressed", c"()V", &[]);
            }
            if requests.self_test {
                ime::self_test(env);
            }
            for job in requests.jobs {
                (job.0)(env, clazz);
            }
            Some(requests.soft_input.map(|show| ime::soft_input(env, show)))
        })
    }
    .flatten()
    .unwrap_or(false);
    if let Some(show) = requests.soft_input
        && !host_view
    {
        // InputMethodManager, for the decor view: the NDK's own call asks for
        // the activity's content view, which Android 13 and later refuse to
        // serve. The NDK's call stays as the fallback.
        unsafe {
            if !jni::soft_input(vm, clazz, show) {
                if show {
                    ANativeActivity_showSoftInput(activity, 0);
                } else {
                    ANativeActivity_hideSoftInput(activity, 0);
                }
            }
        }
    }
    1
}
unsafe extern "C" fn on_window_focus_changed(a: *mut ANativeActivity, focused: i32) {
    unsafe { post(a, Command::Focus(focused != 0), false) }
}
unsafe extern "C" fn on_native_window_created(a: *mut ANativeActivity, window: *mut c_void) {
    unsafe {
        // Hold a reference for the UI thread, which releases it on destroy.
        ANativeWindow_acquire(window);
        let posted =
            instance(a).is_some_and(|i| i.post(Command::WindowCreated(window as usize), true));
        if !posted {
            ANativeWindow_release(window);
        }
    }
}
unsafe extern "C" fn on_native_window_resized(a: *mut ANativeActivity, _window: *mut c_void) {
    unsafe { post(a, Command::WindowResized, false) }
}
unsafe extern "C" fn on_native_window_redraw_needed(a: *mut ANativeActivity, _window: *mut c_void) {
    unsafe { post(a, Command::RedrawNeeded, true) }
}
unsafe extern "C" fn on_native_window_destroyed(a: *mut ANativeActivity, _window: *mut c_void) {
    unsafe { post(a, Command::WindowDestroyed, true) }
}
unsafe extern "C" fn on_input_queue_created(a: *mut ANativeActivity, queue: *mut c_void) {
    unsafe { post(a, Command::InputQueueCreated(queue as usize), true) }
}
unsafe extern "C" fn on_input_queue_destroyed(a: *mut ANativeActivity, _queue: *mut c_void) {
    unsafe { post(a, Command::InputQueueDestroyed, true) }
}
unsafe extern "C" fn on_content_rect_changed(a: *mut ANativeActivity, rect: *const ARect) {
    if let Some(rect) = unsafe { rect.as_ref() } {
        unsafe { post(a, Command::ContentRect(*rect), false) }
    }
}
unsafe extern "C" fn on_configuration_changed(a: *mut ANativeActivity) {
    unsafe { post(a, Command::ConfigChanged, false) }
}
unsafe extern "C" fn on_low_memory(a: *mut ANativeActivity) {
    unsafe { post(a, Command::LowMemory, false) }
}

// ---- Configuration and the system look --------------------------------------

/// What the stack reads from the activity's configuration.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Config {
    /// Physical pixels per logical pixel: the density over 160 dpi.
    scale: f64,
    dark: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            scale: 1.0,
            dark: false,
        }
    }
}

/// The density bucket's scale factor. 160 dpi is 1x.
fn density_scale(density: i32) -> f64 {
    match density {
        ACONFIGURATION_DENSITY_DEFAULT => 1.0,
        d if d <= 0 || d >= ACONFIGURATION_DENSITY_ANY => 1.0,
        d => f64::from(d) / f64::from(ACONFIGURATION_DENSITY_MEDIUM),
    }
}

/// Read the configuration from the activity's `Resources` over JNI, which
/// follow changes; the asset manager's copy that `AConfiguration` reads can lag
/// behind `onConfigurationChanged`. The NDK's is the fallback.
fn read_config(activity: &ANativeActivity) -> Config {
    if let Some((dpi, dark)) = unsafe { jni::configuration(activity.vm, activity.clazz) } {
        return Config {
            scale: density_scale(dpi),
            dark,
        };
    }
    if activity.asset_manager.is_null() {
        return Config::default();
    }
    unsafe {
        let config = AConfiguration_new();
        if config.is_null() {
            return Config::default();
        }
        AConfiguration_fromAssetManager(config, activity.asset_manager);
        let out = Config {
            scale: density_scale(AConfiguration_getDensity(config)),
            dark: AConfiguration_getUiModeNight(config) == ACONFIGURATION_UI_MODE_NIGHT_YES,
        };
        AConfiguration_delete(config);
        out
    }
}

/// The system's light/dark mode, and its accent color on Android 12 and later,
/// for [`native::system_look`](crate::platform::native::system_look).
pub(crate) fn system_look() -> crate::platform::native::SystemLook {
    with_activity(|a| {
        let config = read_config(a);
        let accent = (a.sdk_version >= 31)
            .then(|| unsafe { jni::accent_color(a.vm, a.clazz, config.dark) })
            .flatten()
            .map(|argb| {
                crate::render::Color::rgb((argb >> 16) as u8, (argb >> 8) as u8, argb as u8)
            });
        Some(crate::platform::native::SystemLook {
            dark: config.dark,
            accent,
            overlay_scrollers: None,
        })
    })
    .unwrap_or_default()
}

/// The animator duration scale (0 under *Remove animations*), for
/// [`native::motion_scale`](crate::platform::native::motion_scale).
pub(crate) fn motion_scale() -> f64 {
    with_activity(|a| unsafe { jni::animator_duration_scale(a.vm, a.clazz) }).map_or(1.0, f64::from)
}

/// The clipboard's text, through `ClipboardManager` over JNI.
pub(crate) fn clipboard_text() -> Option<String> {
    with_activity(|a| unsafe { jni::clipboard_text(a.vm, a.clazz) })
}

/// Replace the clipboard's text, through `ClipboardManager` over JNI.
pub(crate) fn set_clipboard_text(text: &str) -> bool {
    with_activity(|a| unsafe { jni::set_clipboard_text(a.vm, a.clazz, text) }.then_some(()))
        .is_some()
}

/// Play `kind` with `View.performHapticFeedback` on the host view (the
/// window's decor view without one), on the main thread. It follows the
/// user's touch-feedback setting and needs no permission.
pub(crate) fn haptic(kind: crate::platform::Haptic) {
    run_on_main(move |jni, activity| {
        let mut view = classes::host().view.get();
        if view.is_null() {
            view = jni
                .call_object(activity, c"getWindow", c"()Landroid/view/Window;", &[])
                .and_then(|w| jni.call_object(w, c"getDecorView", c"()Landroid/view/View;", &[]))
                .unwrap_or(std::ptr::null_mut());
        }
        if view.is_null() {
            return;
        }
        let constant = kind.android_constant(alarm::sdk(jni));
        jni.call_bool(
            view,
            c"performHapticFeedback",
            c"(I)Z",
            &[jni::JValue { i: constant }],
        );
    });
}

/// Degrees the screen's content is turned counterclockwise from the
/// device's natural orientation (`Display.getRotation()`), for the camera's
/// frames; 0 without an activity.
pub(crate) fn display_rotation() -> u32 {
    with_activity(|a| {
        let (vm, activity) = (a.vm, a.clazz);
        unsafe {
            jni::with_env(vm, |jni| {
                let wm = jni.call_object(
                    activity,
                    c"getWindowManager",
                    c"()Landroid/view/WindowManager;",
                    &[],
                )?;
                let display =
                    jni.call_object(wm, c"getDefaultDisplay", c"()Landroid/view/Display;", &[])?;
                jni.call_int(display, c"getRotation", c"()I", &[])
            })
        }
    })
    .map_or(0, |r| (r.clamp(0, 3) as u32) * 90)
}

/// Open `url` in the app that handles it, through an `ACTION_VIEW` intent.
pub(crate) fn open_url(url: &str) -> bool {
    with_activity(|a| unsafe { jni::open_url(a.vm, a.clazz, url) }.then_some(())).is_some()
}

/// The user's languages, 24-hour setting and first day of the week, for
/// [`platform::locale`](crate::platform::locale).
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn locale() -> Option<crate::platform::locale::OsLocale> {
    use crate::locale::{HourCycle, Weekday};
    let info = with_activity(|a| unsafe { jni::locale(a.vm, a.clazz, a.sdk_version) })?;
    let mut os = crate::platform::locale::OsLocale {
        languages: info.languages,
        ..Default::default()
    };
    os.formats.hour_cycle = info
        .is_24_hour
        .map(|h24| if h24 { HourCycle::H23 } else { HourCycle::H12 });
    // `Calendar`: 1 is Sunday.
    os.formats.first_weekday = info
        .first_day
        .filter(|d| (1..=7).contains(d))
        .map(|d| Weekday::from_days_from_monday((d as u32 + 5) % 7));
    Some(os)
}

/// The package's name, label, version name and version code, for
/// [`app_info`](crate::platform::app_info). Asked once, once there is an
/// activity.
pub(crate) fn app_info() -> Option<crate::platform::bundle::OsInfo> {
    static INFO: std::sync::OnceLock<jni::Package> = std::sync::OnceLock::new();
    let p = match INFO.get() {
        Some(p) => p,
        None => {
            let p = with_activity(|a| unsafe { jni::package(a.vm, a.clazz, a.sdk_version) })?;
            INFO.get_or_init(|| p)
        }
    };
    Some(crate::platform::bundle::OsInfo {
        id: Some(p.name.clone()),
        name: p.label.clone(),
        version: p.version_name.clone(),
        build: p.version_code.map(|c| c.to_string()),
    })
}

/// Run `f` with the activity's `AAssetManager` (the APK's `assets/`), for
/// [`assets`](crate::platform::assets), while the activity is current, so
/// the manager stays alive through `f`. `None` before there is an activity.
pub(crate) fn with_asset_manager<R>(f: impl FnOnce(*mut c_void) -> Option<R>) -> Option<R> {
    with_activity(|a| {
        if a.asset_manager.is_null() {
            return None;
        }
        f(a.asset_manager)
    })
}

/// The app's files directory (`ANativeActivity.internalDataPath`, else
/// `getFilesDir()`) and `getCacheDir()`, for
/// [`dirs`](crate::platform::dirs). Asked once, once there is an activity.
pub(crate) fn app_dirs() -> Option<crate::platform::AppDirs> {
    static DIRS: std::sync::OnceLock<(std::path::PathBuf, std::path::PathBuf)> =
        std::sync::OnceLock::new();
    let (files, cache) = match DIRS.get() {
        Some(d) => d,
        None => {
            let d = with_activity(|a| {
                let internal = (!a.internal_data_path.is_null()).then(|| {
                    unsafe { std::ffi::CStr::from_ptr(a.internal_data_path) }
                        .to_string_lossy()
                        .into_owned()
                });
                let files = internal
                    .filter(|p| !p.is_empty())
                    .or_else(|| unsafe { jni::context_dir(a.vm, a.clazz, c"getFilesDir") })?;
                let cache = unsafe { jni::context_dir(a.vm, a.clazz, c"getCacheDir") }?;
                Some((files.into(), cache.into()))
            })?;
            DIRS.get_or_init(|| d)
        }
    };
    Some(crate::platform::AppDirs {
        data: files.clone(),
        config: files.clone(),
        cache: cache.clone(),
        temp: cache.join("tmp"),
    })
}

// ---- The frame clock: AChoreographer -----------------------------------------

/// Animation frames from `AChoreographer`, resolved at run time: it appeared
/// in API 24 and its 64-bit callback in API 29, above the API 21 the NDK
/// links against.
mod choreographer {
    use super::{c_long, c_void};
    use std::sync::Arc;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, Ordering};

    type Callback64 = unsafe extern "C" fn(i64, *mut c_void);
    type Callback = unsafe extern "C" fn(c_long, *mut c_void);

    dlsym::library! {
        struct Api {
            unsafe extern "C" {
                #[link_name = "AChoreographer_getInstance"]
                fn get_instance() -> *mut c_void;
                /// API 29.
                #[optional]
                #[link_name = "AChoreographer_postFrameCallback64"]
                fn post64(ch: *mut c_void, cb: Callback64, data: *mut c_void);
                /// API 24 (deprecated in 29).
                #[optional]
                #[link_name = "AChoreographer_postFrameCallback"]
                fn post(ch: *mut c_void, cb: Callback, data: *mut c_void);
            }
        }
    }

    fn api() -> Option<&'static Api> {
        static API: OnceLock<Option<Api>> = OnceLock::new();
        API.get_or_init(|| {
            // SAFETY: a system library, trusted like the rest of the platform.
            unsafe { <Api as dlsym::Bindings>::open("libandroid.so") }.ok()
        })
        .as_ref()
    }

    /// Whether a frame callback is outstanding, so one is posted at a time.
    static ARMED: AtomicBool = AtomicBool::new(false);

    fn ticked() {
        ARMED.store(false, Ordering::Release);
        crate::platform::frame::tick();
    }

    unsafe extern "C" fn on_frame64(_nanos: i64, _data: *mut c_void) {
        ticked();
    }

    unsafe extern "C" fn on_frame(_nanos: c_long, _data: *mut c_void) {
        ticked();
    }

    /// Install the choreographer of the calling thread (the UI thread, which
    /// has a looper) as the frame source. Without one, the frame clock's timer
    /// paces frames instead.
    pub(super) fn install() {
        let Some(api) = api() else {
            return;
        };
        let choreographer = unsafe { api.get_instance() };
        if choreographer.is_null() {
            return;
        }
        let choreographer = choreographer as usize;
        ARMED.store(false, Ordering::Release);
        crate::platform::frame::name_source("AChoreographer");
        crate::platform::frame::install(
            Arc::new(move || {
                if ARMED.swap(true, Ordering::AcqRel) {
                    return;
                }
                let ch = choreographer as *mut c_void;
                unsafe {
                    // The 32-bit build's `long` callback overflows its
                    // nanoseconds, which only matters if they're read.
                    if api.post64(ch, on_frame64, std::ptr::null_mut()).is_none() {
                        let _ = api.post(ch, on_frame, std::ptr::null_mut());
                    }
                }
            }),
            None,
        );
    }
}

// ---- The window --------------------------------------------------------------

/// The window state the event loop, the [`Window`] and the [`Surface`] share
/// on the UI thread.
#[derive(Debug)]
struct View {
    instance: Arc<Instance>,
    /// The `ANativeWindow*`, while there is one.
    window: Cell<*mut c_void>,
    /// The window's full size, in pixels.
    window_size: Cell<(i32, i32)>,
    /// The content rectangle `NativeActivity` reports: the window less the
    /// system bars (on Android 14 and before).
    content: Cell<Option<ARect>>,
    /// The system bars' and the keyboard's insets, once read.
    insets: Cell<insets::WindowInsets>,
    /// The app draws under the system bars ([`WindowAttributes::edge_to_edge`]).
    edge_to_edge: bool,
    /// Edge to edge, whether the status bar and the navigation bar have
    /// light content under them, as last told to the system.
    bars_light: Cell<Option<(bool, bool)>>,
    scale: Cell<f64>,
    /// The color around the content rectangle and behind the system bars: the
    /// app's background, read from the corner of each frame.
    background: Cell<[u8; 4]>,
    redraw: Cell<bool>,
    /// Whether a text input has focus, and whether the soft keyboard was asked
    /// to show for it.
    text_input: Cell<bool>,
    soft_input: Cell<bool>,
    /// Whether a frame has reached the screen yet (logged once, for CI).
    presented: Cell<bool>,
    /// The window is translucent (see `translucent`): its buffers keep the
    /// frames' alpha.
    transparent: bool,
    /// The app asked for HDR output (see [`hdr`]): the display's HDR is
    /// read when a window comes and the configuration changes.
    hdr: bool,
}

impl View {
    /// Where the app draws, in the window: clear of the system bars (unless
    /// edge to edge) and of the keyboard (see [`screen::content_rect`]).
    fn content_rect(&self) -> ARect {
        insets::content_rect(
            self.window_size.get(),
            self.content.get(),
            self.insets.get(),
            self.edge_to_edge,
        )
    }

    /// The safe area in logical pixels: what of the system bars overlaps
    /// the content.
    fn safe_area(&self) -> crate::geometry::Insets {
        let r = insets::safe_area(
            self.window_size.get(),
            self.content_rect(),
            self.insets.get(),
        );
        let s = self.scale.get();
        let l = |v: i32| f64::from(v) / s;
        crate::geometry::Insets::new(l(r.top), l(r.right), l(r.bottom), l(r.left))
    }

    /// How far up from the content's bottom the keyboard reaches, in
    /// logical pixels.
    fn keyboard_inset(&self) -> f64 {
        let px = insets::keyboard(
            self.window_size.get(),
            self.content_rect(),
            self.insets.get(),
        );
        f64::from(px) / self.scale.get()
    }

    /// Ask the main thread to read the window's insets again.
    fn request_insets(&self) {
        let sdk = unsafe { (*self.instance.activity).sdk_version };
        run_on_main(move |jni, activity| screen::report(jni, activity, sdk));
    }

    /// For an app that asked for HDR output, ask the main thread to read
    /// the display's HDR again (and set the window's color mode for it).
    fn request_hdr(&self) {
        if self.hdr {
            let sdk = unsafe { (*self.instance.activity).sdk_version };
            run_on_main(move |jni, activity| hdr::read_and_apply(jni, activity, sdk));
        }
    }

    fn inner_size(&self) -> PhysicalSize {
        let r = self.content_rect();
        PhysicalSize::new(
            (r.right - r.left).max(1) as u32,
            (r.bottom - r.top).max(1) as u32,
        )
    }

    /// A window-relative position in pixels as a logical, content-relative point.
    fn to_logical(&self, x: f32, y: f32) -> Point {
        let r = self.content_rect();
        let s = self.scale.get();
        Point::new(
            (f64::from(x) - f64::from(r.left)) / s,
            (f64::from(y) - f64::from(r.top)) / s,
        )
    }

    /// Re-read the window's size. Returns whether it changed.
    fn update_size(&self) -> bool {
        let window = self.window.get();
        if window.is_null() {
            return false;
        }
        let size = unsafe {
            (
                ANativeWindow_getWidth(window),
                ANativeWindow_getHeight(window),
            )
        };
        self.window_size.replace(size) != size
    }

    /// Color what is around a frame from its corners: the window around the
    /// content rectangle and the system bars from its top-left pixel, or,
    /// edge to edge, the bars' icons from what is under them. `pixel` reads
    /// the frame (`size` pixels), a pixmap or what the GPU is about to
    /// present. Returns whether the color around the content changed.
    fn frame_corners(
        &self,
        pixel: &dyn Fn(u32, u32) -> Option<[u8; 4]>,
        size: PhysicalSize,
    ) -> bool {
        let top = pixel(0, 0);
        let changed = top
            .is_some_and(|p| self.set_background(translucent::margin_color(p, self.transparent)));
        if self.edge_to_edge {
            // The bars are see-through: their icons go dark over light
            // content, light over dark.
            let light = |p: Option<[u8; 4]>| {
                p.is_some_and(|[r, g, b, _]| {
                    299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b) > 128_000
                })
            };
            let bars = (light(top), light(pixel(0, size.height.saturating_sub(1))));
            if self.bars_light.replace(Some(bars)) != Some(bars) {
                self.instance.request(|req| req.bars = Some((0, bars)));
                // CI looks for this line in logcat.
                log(&format!(
                    "Stipple Android: bars over light content: status {} navigation {}",
                    bars.0, bars.1
                ));
            }
        }
        changed
    }

    /// Copy `pixmap` into the window at the content rectangle, filling the rest
    /// with the background. With `damage` (in the pixmap's pixels), only that
    /// part is copied, and the window keeps the rest of its last frame.
    fn present(&self, pixmap: &Pixmap, damage: &[Rect]) {
        let window = self.window.get();
        if window.is_null() {
            return;
        }
        let content = self.content_rect();
        let new_background = self.frame_corners(&|x, y| pixmap.pixel(x, y), pixmap.size());
        // The part of the window to redraw: the damage, moved to the content's
        // place, or everything.
        let mut dirty = (!damage.is_empty() && !new_background).then(|| {
            let (x0, y0, x1, y1) = damage.iter().fold(
                (f64::MAX, f64::MAX, f64::MIN, f64::MIN),
                |(x0, y0, x1, y1), r| {
                    (
                        x0.min(r.min_x()),
                        y0.min(r.min_y()),
                        x1.max(r.max_x()),
                        y1.max(r.max_y()),
                    )
                },
            );
            ARect {
                left: content.left + x0.floor() as i32,
                top: content.top + y0.floor() as i32,
                right: content.left + x1.ceil() as i32,
                bottom: content.top + y1.ceil() as i32,
            }
        });
        let mut buf = ANativeWindowBuffer {
            width: 0,
            height: 0,
            stride: 0,
            format: 0,
            bits: std::ptr::null_mut(),
            reserved: [0; 6],
        };
        let bounds = dirty
            .as_mut()
            .map_or(std::ptr::null_mut(), |d| d as *mut ARect as *mut c_void);
        if unsafe { ANativeWindow_lock(window, &mut buf, bounds) } != 0 || buf.bits.is_null() {
            return;
        }
        let (bw, bh) = (buf.width.max(0), buf.height.max(0));
        // On return the bounds are what must be redrawn, which can be more.
        let area = dirty.unwrap_or(ARect {
            left: 0,
            top: 0,
            right: bw,
            bottom: bh,
        });
        let (ax0, ax1) = (
            area.left.clamp(0, bw) as usize,
            area.right.clamp(0, bw) as usize,
        );
        let (ay0, ay1) = (
            area.top.clamp(0, bh) as usize,
            area.bottom.clamp(0, bh) as usize,
        );
        let dst_stride = buf.stride.max(0) as usize * 4;
        let dst = unsafe {
            std::slice::from_raw_parts_mut(buf.bits as *mut u8, dst_stride * bh as usize)
        };
        let size = pixmap.size();
        let (left, top) = (content.left.max(0) as usize, content.top.max(0) as usize);
        let (pw, ph) = (size.width as usize, size.height as usize);
        // The window columns the pixmap covers.
        let (cx0, cx1) = (left.min(bw as usize), (left + pw).min(bw as usize));
        let src = pixmap.as_bytes();
        let src_stride = pixmap.stride();
        // A translucent window's buffers hold premultiplied pixels (the
        // pixmap's are straight).
        let transparent = self.transparent;
        let background = if transparent {
            translucent::premultiplied(self.background.get())
        } else {
            self.background.get()
        };
        let fill = |row: &mut [u8], from: usize, to: usize| {
            if from < to {
                for px in row[from * 4..to * 4].as_chunks_mut::<4>().0 {
                    px.copy_from_slice(&background);
                }
            }
        };
        for y in ay0..ay1 {
            let row = &mut dst[y * dst_stride..y * dst_stride + bw as usize * 4];
            if y < top || y >= top + ph {
                fill(row, ax0, ax1);
                continue;
            }
            fill(row, ax0, ax1.min(cx0));
            let (x0, x1) = (ax0.max(cx0), ax1.min(cx1));
            if x0 < x1 {
                let s = (y - top) * src_stride + (x0 - left) * 4;
                let (to, from) = (&mut row[x0 * 4..x1 * 4], &src[s..s + (x1 - x0) * 4]);
                if transparent {
                    translucent::premultiply_row(from, to);
                } else {
                    to.copy_from_slice(from);
                }
            }
            fill(row, ax0.max(cx1), ax1);
        }
        let ok = unsafe { ANativeWindow_unlockAndPost(window) } == 0;
        if ok && !self.presented.replace(true) {
            // CI looks for this line in logcat.
            log(&format!(
                "Stipple Android: window {bw}x{bh} presented=true content {pw}x{ph} at ({left},{top}) scale {}",
                self.scale.get()
            ));
        }
    }

    /// Show or hide the soft keyboard to match whether a text input has focus.
    fn sync_soft_input(&self) {
        let want = self.text_input.get();
        if want != self.soft_input.replace(want) {
            self.instance.request(|r| r.soft_input = Some(want));
        }
    }

    /// Ask the main thread to tell the input method what changed.
    fn request_ime(&self, what: crate::platform::input_connection::Sync) {
        use crate::platform::input_connection::Sync;
        self.instance.request(|r| {
            r.ime = match (r.ime, what) {
                (Some(Sync::Restart), _) | (_, Sync::Restart) => Some(Sync::Restart),
                _ => Some(what),
            }
        });
    }

    /// Fill around the content with `rgba`, and color the system bars to match.
    /// Returns whether it changed.
    fn set_background(&self, rgba: [u8; 4]) -> bool {
        if self.background.replace(rgba) == rgba {
            return false;
        }
        if self.edge_to_edge {
            // The bars are see-through (see `present`).
            return true;
        }
        // (The bars are opaque, in the color without its alpha.)
        let [r, g, b, _] = rgba.map(u32::from);
        let argb = 0xff00_0000 | (r << 16) | (g << 8) | b;
        let light = 299 * r + 587 * g + 114 * b > 128_000;
        self.instance
            .request(|req| req.bars = Some((argb, (light, light))));
        // CI looks for this line in logcat.
        log(&format!("Stipple Android: bars #{:06x}", argb & 0xff_ffff));
        true
    }
}

#[derive(Debug)]
struct AndroidWindow {
    view: Rc<View>,
}

/// Have the GPU renderer let go of what it presents to `window` with.
fn release_gpu(window: *mut c_void) {
    crate::app_gpu::release_gpu_layer(crate::platform::GpuLayer::Android {
        window,
        size: (0, 0),
        content: [0; 4],
        margin: [0; 4],
        alpha: false,
    });
}

impl Window for AndroidWindow {
    fn id(&self) -> WindowId {
        WindowId(1)
    }
    fn inner_size(&self) -> PhysicalSize {
        self.view.inner_size()
    }
    fn scale_factor(&self) -> ScaleFactor {
        ScaleFactor::new(self.view.scale.get())
    }
    fn request_redraw(&self) {
        self.view.redraw.set(true);
    }
    fn set_title(&self, _title: &str) {}
    fn clipboard(&self) -> Option<String> {
        clipboard_text()
    }
    fn set_clipboard(&self, text: &str) {
        set_clipboard_text(text);
    }
    fn set_text_input_active(&self, active: bool) {
        self.view.text_input.set(active);
        if ime::set_text_input(active) && active {
            // A field (a password field, say) the input method must look at.
            self.view
                .request_ime(crate::platform::input_connection::Sync::Restart);
        }
    }
    fn has_edit_menu(&self) -> bool {
        edit_menu::available(unsafe { (*self.view.instance.activity).sdk_version })
    }
    fn show_edit_menu(&self, menu: Option<&crate::platform::EditMenu>) {
        edit_menu::show(menu, self.view.scale.get());
    }
    fn set_input_hints(&self, hints: &crate::platform::InputHints) {
        // A field wanting another keyboard: the input method starts over.
        if ime::set_hints(*hints) && self.view.text_input.get() {
            self.view
                .request_ime(crate::platform::input_connection::Sync::Restart);
        }
    }
    fn set_ime(&self, state: Option<&crate::platform::window::ImeState>) {
        let what = ime::sync(state, self.view.content_rect(), self.view.scale.get());
        if what != crate::platform::input_connection::Sync::Unchanged {
            self.view.request_ime(what);
        }
    }
    fn set_accessibility_tree(&self, root: &crate::platform::access::A11yNode) {
        let changes = a11y::update(root, self.view.content_rect(), self.view.scale.get());
        if changes != a11y::Changes::default() {
            self.view.instance.request(|r| r.a11y.merge(changes));
        }
    }
    fn set_fullscreen(&self, fullscreen: bool) {
        set_fullscreen(self.view.instance.activity, fullscreen);
    }
    fn set_drop_accepted(&self, accepted: bool) {
        drag::set_accepted(accepted);
    }
    fn lift_drag(&self, lift: &crate::platform::DragLift) -> bool {
        if classes::host().view.get().is_null() {
            return false;
        }
        if matches!(lift.data, crate::platform::DropData::Files(_)) {
            let provider = with_activity(|a| unsafe {
                jni::with_env(a.vm, |jni| Some(drag::has_provider(jni, a.clazz)))
            })
            .unwrap_or(false);
            if !provider {
                log(
                    "stipple: files can't leave the app: its manifest declares no org.stipple.android.Files provider",
                );
                return false;
            }
        }
        let what = drag::Dragged::Lift(lift.clone());
        run_on_main(move |jni, activity| drag::start_drag(jni, activity, &what))
    }
    fn info(&self) -> crate::platform::WindowInfo {
        let mut info =
            crate::platform::WindowInfo::from_size(self.inner_size(), self.scale_factor());
        info.safe_area = self.view.safe_area();
        info.keyboard_inset = self.view.keyboard_inset();
        info
    }
    fn set_keep_awake(&self, on: bool) {
        // Posted to the main thread by the NDK; the flag holds while the
        // window shows.
        let (add, remove) = if on {
            (AWINDOW_FLAG_KEEP_SCREEN_ON, 0)
        } else {
            (0, AWINDOW_FLAG_KEEP_SCREEN_ON)
        };
        unsafe { ANativeActivity_setWindowFlags(self.view.instance.activity, add, remove) };
    }
    fn set_orientations(&self, set: crate::platform::Orientations) {
        let value = set.android_request();
        run_on_main(move |jni, activity| screen::request_orientation(jni, activity, value));
    }
    fn gpu_layer(&self) -> Option<crate::platform::GpuLayer> {
        // The window itself: a GPU renderer makes its swapchain (or EGL
        // surface) on it, sized to the whole window, and draws the frame at
        // the content rectangle, the margin color around it.
        let window = self.view.window.get();
        if window.is_null() {
            return None;
        }
        let r = self.view.content_rect();
        Some(crate::platform::GpuLayer::Android {
            window,
            size: self.view.window_size.get(),
            content: [r.left, r.top, r.right, r.bottom],
            margin: self.view.background.get(),
            alpha: self.view.transparent,
        })
    }
    fn headroom(&self) -> crate::platform::Headroom {
        hdr::current()
    }
    fn gpu_frame(&self, pixel: &dyn Fn(u32, u32) -> Option<[u8; 4]>) -> bool {
        // As `present` does from a pixmap: the GPU's frame is at the content
        // rectangle, the rest of the window in the color of its corner.
        self.view.frame_corners(pixel, self.view.inner_size())
    }
    fn create_surface(&self) -> Box<dyn Surface> {
        Box::new(AndroidSurface {
            view: self.view.clone(),
        })
    }
}

#[derive(Debug)]
struct AndroidSurface {
    view: Rc<View>,
}

impl Surface for AndroidSurface {
    fn resize(&mut self, _size: PhysicalSize) {}
    fn size(&self) -> PhysicalSize {
        self.view.inner_size()
    }
    fn present(&mut self, pixmap: &Pixmap, damage: &[Rect]) {
        self.view.present(pixmap, damage);
    }
}

// ---- The event loop ----------------------------------------------------------

/// The UI thread's loop state.
struct Loop<'h> {
    instance: Arc<Instance>,
    looper: *mut c_void,
    queue: *mut c_void,
    view: Rc<View>,
    window: AndroidWindow,
    config: Config,
    handler: &'h mut dyn FnMut(Event, &dyn Window) -> ControlFlow,
    /// The handler asked to exit; the activity is finishing.
    exiting: bool,
    /// The pointer (touch) id being followed, and the button it pressed.
    pointer: Option<(i32, PointerButton)>,
    touches: input::AndroidTouches,
    /// The mouse buttons held (`AMotionEvent_getButtonState` bits).
    mouse_buttons: i32,
    /// The activity is paused (in the background).
    background: bool,
    /// The window went (`onNativeWindowDestroyed`) and no new one came yet:
    /// the app was told it's hidden.
    occluded: bool,
    /// The activity was destroyed: the loop ends.
    ended: bool,
    /// A hardware keyboard's dead key waiting for the next key.
    dead_keys: dead_keys::DeadKeys,
}

impl Loop<'_> {
    fn deliver(&mut self, event: Event) {
        if self.exiting {
            return;
        }
        if (self.handler)(event, &self.window) == ControlFlow::Exit {
            self.exiting = true;
            unsafe { ANativeActivity_finish(self.instance.activity) };
        }
    }

    /// Tell the app the content size changed.
    fn resized(&mut self) {
        if !self.view.window.get().is_null() {
            let size = self.view.inner_size();
            self.deliver(Event::Resized(size));
        }
    }

    /// Handle the commands queued so far. Returns `true` when the loop
    /// should end.
    fn run_commands(&mut self) -> bool {
        while !self.ended
            && let Some(cmd) = self.instance.next()
        {
            self.ended = self.command(cmd);
            self.instance.handled();
        }
        self.ended
    }

    /// Handle one lifecycle command. Returns `true` when the loop should end.
    fn command(&mut self, cmd: Command) -> bool {
        use crate::platform::event::Lifecycle;
        let cmd_is_resume = matches!(cmd, Command::Resume);
        match cmd {
            Command::WindowCreated(w) => {
                let window = w as *mut c_void;
                let old = self.view.window.replace(window);
                if !old.is_null() {
                    release_gpu(old);
                    unsafe { ANativeWindow_release(old) };
                }
                let format = if self.view.transparent {
                    translucent::WINDOW_FORMAT_RGBA_8888
                } else {
                    WINDOW_FORMAT_RGBX_8888
                };
                unsafe { ANativeWindow_setBuffersGeometry(window, 0, 0, format) };
                self.view.update_size();
                self.view.presented.set(false);
                self.resized();
                self.view.request_insets();
                self.view.request_hdr();
                if std::mem::take(&mut self.occluded) {
                    self.deliver(Event::Occluded(false));
                }
            }
            Command::WindowResized => {
                if self.view.update_size() {
                    self.resized();
                }
                self.view.request_insets();
            }
            Command::RedrawNeeded => {
                if !self.view.window.get().is_null() {
                    self.view.redraw.set(false);
                    self.deliver(Event::RedrawRequested);
                }
            }
            Command::WindowDestroyed => {
                let old = self.view.window.replace(std::ptr::null_mut());
                if !old.is_null() {
                    // The main thread waits for this: a swapchain or EGL
                    // surface on the window must be gone before it returns.
                    release_gpu(old);
                    unsafe { ANativeWindow_release(old) };
                }
                // Nothing to draw into until a new window comes: frames stop.
                if !std::mem::replace(&mut self.occluded, true) {
                    self.deliver(Event::Occluded(true));
                }
            }
            Command::ContentRect(rect) => {
                let before = self.view.inner_size();
                self.view.content.set(Some(rect));
                if self.view.inner_size() != before {
                    self.resized();
                } else {
                    self.view.redraw.set(true);
                }
                self.view.request_insets();
            }
            Command::Insets(insets) => {
                let before = self.view.inner_size();
                if self.view.insets.replace(insets) != insets {
                    let safe = self.view.safe_area();
                    // CI looks for this line in logcat.
                    log(&format!(
                        "Stipple Android: safe area {} {} {} {} edge {}",
                        safe.top, safe.right, safe.bottom, safe.left, self.view.edge_to_edge
                    ));
                    log(&format!(
                        "Stipple Android: keyboard inset {}",
                        self.view.keyboard_inset()
                    ));
                    if self.view.inner_size() != before {
                        self.resized();
                    } else {
                        // Moved without resizing (turned half a turn), or
                        // only the safe area changed.
                        self.deliver(Event::WindowChanged);
                    }
                    self.view.redraw.set(true);
                }
            }
            Command::InputQueueCreated(q) => {
                self.detach_queue();
                self.queue = q as *mut c_void;
                unsafe {
                    AInputQueue_attachLooper(
                        self.queue,
                        self.looper,
                        LOOPER_ID_INPUT,
                        std::ptr::null(),
                        std::ptr::null_mut(),
                    )
                };
            }
            Command::InputQueueDestroyed => self.detach_queue(),
            Command::Focus(focused) => {
                if let Some(clear) = self.dead_keys.reset().filter(|_| !focused) {
                    self.deliver(Event::Ime(clear));
                }
                self.deliver(Event::FocusChanged(focused));
            }
            Command::ConfigChanged => {
                let config = read_config(unsafe { &*self.instance.activity });
                let old = std::mem::replace(&mut self.config, config);
                if config.scale != old.scale {
                    self.view.scale.set(config.scale);
                    self.deliver(Event::ScaleFactorChanged(ScaleFactor::new(config.scale)));
                    self.resized();
                }
                self.view.request_insets();
                // The activity may be on another display now.
                self.view.request_hdr();
                if config.dark != old.dark {
                    // Delivered as `ThemeChanged` ahead of the wake this causes.
                    crate::platform::native::note_changed();
                }
                // The languages may have changed (with `locale` in the
                // manifest's `configChanges`); the App compares.
                crate::platform::locale::note_changed();
            }
            Command::Resume | Command::Start => {
                self.view.redraw.set(true);
                if cmd_is_resume && std::mem::take(&mut self.background) {
                    self.deliver(Event::Lifecycle(Lifecycle::Foreground));
                }
                // The animation setting changes no configuration, so look
                // again whenever the app comes back (from the settings, say).
                if crate::anim::set_system_motion_scale(motion_scale()) {
                    crate::platform::native::note_changed();
                }
                // Nor does the 24-hour clock setting: read it again too.
                if cmd_is_resume {
                    crate::platform::locale::note_changed();
                }
            }
            Command::Pause => {
                if !std::mem::replace(&mut self.background, true) {
                    // The app saves its state now: onPause waits for this.
                    self.deliver(Event::Lifecycle(Lifecycle::Background));
                }
            }
            Command::Stop => {}
            Command::LowMemory => {
                crate::platform::native::clear_cache();
                self.deliver(Event::Lifecycle(Lifecycle::LowMemory));
            }
            Command::Deliver(event) => self.deliver(event),
            Command::A11y(identity, act) => {
                for event in a11y::resolve(identity, act) {
                    self.deliver(event);
                }
            }
            Command::Ime(edit) => {
                ime::handled();
                self.deliver(Event::Ime(edit));
            }
            Command::Back => self.go_back(),
            Command::Drag(drag) => {
                let event = drag.event(|x, y| self.view.to_logical(x, y));
                self.deliver(event);
            }
            Command::SaveState => {
                let saved = crate::platform::saved_state::deliver_save(|e| self.deliver(e));
                *self
                    .instance
                    .saved
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()) = saved;
            }
            Command::Picked(id, outcome) => pick::deliver(id, outcome),
            Command::Destroy => {
                let mut current = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
                if current
                    .as_ref()
                    .is_some_and(|c| Arc::ptr_eq(c, &self.instance))
                {
                    *current = None;
                }
                drop(current);
                self.deliver(Event::CloseRequested);
                return true;
            }
        }
        false
    }

    fn detach_queue(&mut self) {
        if !self.queue.is_null() {
            unsafe { AInputQueue_detachLooper(self.queue) };
            self.queue = std::ptr::null_mut();
        }
    }

    /// Handle every event waiting in the input queue.
    fn input(&mut self) {
        loop {
            let queue = self.queue;
            if queue.is_null() {
                return;
            }
            let mut event = std::ptr::null_mut();
            if unsafe { AInputQueue_getEvent(queue, &mut event) } < 0 {
                return;
            }
            // The IME gets the first look at key events.
            if unsafe { AInputQueue_preDispatchEvent(queue, event) } != 0 {
                continue;
            }
            let handled = match unsafe { AInputEvent_getType(event) } {
                AINPUT_EVENT_TYPE_KEY if self.gamepad_key(event) => true,
                AINPUT_EVENT_TYPE_MOTION if self.gamepad_motion(event) => true,
                AINPUT_EVENT_TYPE_KEY => {
                    let handled = self.key(event);
                    ime::key_handled();
                    handled
                }
                AINPUT_EVENT_TYPE_MOTION => self.motion(event),
                _ => false,
            };
            unsafe { AInputQueue_finishEvent(queue, event, handled as c_int) };
        }
    }

    /// What the platform says about input device `device`, for a gamepad.
    fn gamepad_info(&self, device: i32) -> crate::platform::gamepad::GamepadInfo {
        use crate::platform::gamepad::GamepadInfo;
        let vm = unsafe { (*self.instance.activity).vm };
        match unsafe { jni::input_device(vm, device) } {
            Some((name, vendor, product)) if vendor > 0 && product > 0 => {
                GamepadInfo::new(name).ids(vendor as u16, product as u16)
            }
            Some((name, ..)) => GamepadInfo::new(name),
            None => GamepadInfo::new("Gamepad"),
        }
    }

    /// A key from a gamepad: its button goes to the gamepad. Returns whether
    /// that's all it does; D-pad keys also go on as arrow keys.
    fn gamepad_key(&mut self, event: *mut c_void) -> bool {
        use crate::platform::gamepad::{Change, GamepadButton, android};
        let source = unsafe { AInputEvent_getSource(event) };
        if source & android::AINPUT_SOURCE_GAMEPAD != android::AINPUT_SOURCE_GAMEPAD {
            return false;
        }
        let (action, code, device) = unsafe {
            (
                AKeyEvent_getAction(event),
                AKeyEvent_getKeyCode(event),
                AInputEvent_getDeviceId(event),
            )
        };
        let Some(button) = android::button(code) else {
            return false;
        };
        let pressed = match action {
            AKEY_EVENT_ACTION_DOWN => true,
            AKEY_EVENT_ACTION_UP => false,
            _ => return true,
        };
        android::input(
            device,
            || self.gamepad_info(device),
            &[Change::Button(button, pressed)],
        );
        !matches!(
            button,
            GamepadButton::DPadUp
                | GamepadButton::DPadDown
                | GamepadButton::DPadLeft
                | GamepadButton::DPadRight
        )
    }

    /// A joystick motion: the gamepad's sticks, triggers and hat.
    fn gamepad_motion(&mut self, event: *mut c_void) -> bool {
        use crate::platform::gamepad::android;
        let source = unsafe { AInputEvent_getSource(event) };
        if source & android::AINPUT_SOURCE_JOYSTICK != android::AINPUT_SOURCE_JOYSTICK {
            return false;
        }
        if unsafe { AMotionEvent_getAction(event) } & AMOTION_EVENT_ACTION_MASK
            != AMOTION_EVENT_ACTION_MOVE
        {
            return true;
        }
        let device = unsafe { AInputEvent_getDeviceId(event) };
        let changes = android::motion(|axis| unsafe { AMotionEvent_getAxisValue(event, axis, 0) });
        android::input(device, || self.gamepad_info(device), &changes);
        true
    }

    /// A key. Named keys become [`Event::Key`]; keys that type a character
    /// become [`Event::Text`], or a `Key` carrying the character while Ctrl or
    /// Meta is held (a shortcut). Keys the app doesn't know (Back, volume)
    /// stay with the system.
    fn key(&mut self, event: *mut c_void) -> bool {
        let (action, code, meta, device) = unsafe {
            (
                AKeyEvent_getAction(event),
                AKeyEvent_getKeyCode(event),
                AKeyEvent_getMetaState(event),
                AInputEvent_getDeviceId(event),
            )
        };
        let state = match action {
            AKEY_EVENT_ACTION_DOWN => ButtonState::Pressed,
            AKEY_EVENT_ACTION_UP => ButtonState::Released,
            _ => return false,
        };
        if code == AKEYCODE_BACK {
            return self.back(event, state);
        }
        // The media keys (KEYCODE_MEDIA_PLAY_PAUSE …) go on to the system,
        // which hands them to a media session: the app's own, which then has
        // them instead of the window, or another app's.
        let media = matches!(code, 85..=88 | 126 | 127);
        if media && crate::platform::media::session_live() {
            return false;
        }
        // A key typed while the input method composes: the composition
        // becomes text first, as in Android's own fields. The input method's
        // edits already on the way come before that.
        if state == ButtonState::Pressed {
            if self.run_commands() {
                return false;
            }
            for edit in ime::key_typed() {
                self.deliver(Event::Ime(edit));
            }
        }
        let modifiers = input::android_modifiers(meta);
        if self.dead_key(code, meta, device, state, modifiers) {
            return true;
        }
        if self.raw_key(event, code, meta, device, state) {
            return true;
        }
        // The keypad's digits are its navigation keys without Num Lock.
        if let Some(code) = input::android_key(code, meta) {
            self.deliver(Event::Key {
                code,
                state,
                modifiers,
            });
            return !media;
        }
        // The character without Ctrl and Meta, which would map it to nothing.
        let typing = meta & !(AMETA_CTRL_MASK | AMETA_META_MASK);
        let vm = unsafe { (*self.instance.activity).vm };
        let Some(c) = unsafe { jni::unicode_char(vm, device, code, typing) }
            .or_else(|| input::android_ascii(code, modifiers.shift))
            .filter(|c| !c.is_control())
        else {
            return false;
        };
        if modifiers.ctrl || modifiers.meta {
            self.deliver(Event::Key {
                code: crate::platform::event::KeyCode::Char(c.to_ascii_lowercase()),
                state,
                modifiers,
            });
        } else if state == ButtonState::Pressed {
            self.deliver(Event::Text(c.to_string()));
        }
        true
    }

    /// Run a key through the dead-key state (see [`dead_keys`]): a dead key
    /// shows its accent as a preedit, and the next key commits the composed
    /// letter. Returns whether the sequence took the key.
    fn dead_key(
        &mut self,
        code: i32,
        meta: i32,
        device: i32,
        state: ButtonState,
        modifiers: crate::platform::event::Modifiers,
    ) -> bool {
        use crate::platform::event::KeyCode;
        use dead_keys::{NamedKey, Press};
        if state == ButtonState::Released {
            return self.dead_keys.release(code);
        }
        let vm = unsafe { (*self.instance.activity).vm };
        let typing = meta & !(AMETA_CTRL_MASK | AMETA_META_MASK);
        let value = unsafe { jni::key_value(vm, device, code, typing) }.unwrap_or(0);
        let named = input::android_key(code, meta).map(|k| match k {
            KeyCode::Backspace | KeyCode::Escape => NamedKey::Cancel,
            _ => NamedKey::Other,
        });
        let press = Press::of(value, named, modifiers.ctrl || modifiers.meta);
        let out = self.dead_keys.press(code, press, |accent, c| {
            match unsafe { jni::dead_char(vm, accent, c) } {
                Some(v) => char::from_u32(v as u32).filter(|_| v > 0),
                None => dead_keys::dead_char(accent, c),
            }
        });
        for edit in out.events {
            self.deliver(Event::Ime(edit));
        }
        !out.pass
    }

    /// The Back key: [`Event::BackRequested`] when it's released, and the
    /// system's default (`onBackPressed`) if the app doesn't go back. The key
    /// is always taken, so the system doesn't act on it too.
    fn back(&mut self, event: *mut c_void, state: ButtonState) -> bool {
        if state != ButtonState::Released || self.exiting {
            return true;
        }
        // AKEY_EVENT_FLAG_CANCELED: a back gesture the user took back.
        const AKEY_EVENT_FLAG_CANCELED: i32 = 0x20;
        if unsafe { AKeyEvent_getFlags(event) } & AKEY_EVENT_FLAG_CANCELED != 0 {
            return true;
        }
        self.go_back();
        true
    }

    /// Back, from the key or predictive back's callback:
    /// [`Event::BackRequested`], and the system's default (`onBackPressed`)
    /// if the app doesn't go back.
    fn go_back(&mut self) {
        if self.exiting {
            return;
        }
        let (handled, flow) =
            crate::platform::key::deliver_back(|e| (self.handler)(e, &self.window));
        if flow == ControlFlow::Exit {
            self.exiting = true;
            unsafe { ANativeActivity_finish(self.instance.activity) };
        } else if !handled {
            self.instance.request(|r| r.back = true);
        }
        log(&format!(
            "stipple: back {}",
            if handled { "handled" } else { "not handled" }
        ));
    }

    /// Deliver a key as a raw key first. Returns whether the app used it.
    fn raw_key(
        &mut self,
        event: *mut c_void,
        code: i32,
        meta: i32,
        device: i32,
        state: ButtonState,
    ) -> bool {
        use crate::platform::key::{KeyEvent, PhysicalKey, deliver_raw};
        if self.exiting {
            return false;
        }
        let (scan, repeats) = unsafe {
            (
                AKeyEvent_getScanCode(event),
                AKeyEvent_getRepeatCount(event),
            )
        };
        let modifiers = input::android_modifiers(meta);
        let physical = PhysicalKey::from_evdev(scan.max(0) as u32);
        let pressed = state == ButtonState::Pressed;
        let vm = unsafe { (*self.instance.activity).vm };
        let printable = |c: Option<char>| c.filter(|c| !c.is_control()).map(String::from);
        // The character with Shift only (AMETA_SHIFT_ON, _LEFT_ON, _RIGHT_ON),
        // and with every modifier but Ctrl and Meta.
        let shifted = printable(
            unsafe { jni::unicode_char(vm, device, code, meta & (0x1 | 0x40 | 0x80)) }
                .or_else(|| input::android_ascii(code, modifiers.shift)),
        );
        let named = input::android_named(code, meta);
        let logical = input::raw_logical(named, physical, shifted.as_deref(), code as u32);
        let mut ev = KeyEvent::new(state, logical, physical);
        ev.modifiers = modifiers;
        ev.sides = input::android_sides(meta);
        ev.repeat = pressed && repeats > 0;
        ev.scancode = code as u32;
        if pressed && named.is_none() {
            let typing = meta & !(AMETA_CTRL_MASK | AMETA_META_MASK);
            ev.text = printable(unsafe { jni::unicode_char(vm, device, code, typing) })
                .or_else(|| shifted.clone());
            ev.text_ignoring_modifiers = shifted;
        } else if pressed && named == Some(crate::platform::event::KeyCode::Space) {
            ev.text = Some(" ".into());
            ev.text_ignoring_modifiers = Some(" ".into());
        }
        let (used, flow) = deliver_raw(ev, |e| (self.handler)(e, &self.window));
        if flow == ControlFlow::Exit {
            self.exiting = true;
            unsafe { ANativeActivity_finish(self.instance.activity) };
        }
        used
    }

    /// A touch, mouse or stylus event. Every finger is reported as a
    /// [`Touch`](crate::platform::Touch); the first finger down is also the
    /// pointer until it lifts.
    fn motion(&mut self, event: *mut c_void) -> bool {
        let raw = unsafe { AMotionEvent_getAction(event) };
        let action = raw & AMOTION_EVENT_ACTION_MASK;
        let index = ((raw >> 8) & 0xff) as usize;
        let view = self.view.clone();
        let at = |i: usize| unsafe {
            view.to_logical(AMotionEvent_getX(event, i), AMotionEvent_getY(event, i))
        };
        let tool = unsafe { AMotionEvent_getToolType(event, 0) };
        let mouse = tool == AMOTION_EVENT_TOOL_TYPE_MOUSE;
        // A finger that hovers is touch exploration (TalkBack): leave it to
        // the host view, which tells the screen reader what is under it.
        if tool == AMOTION_EVENT_TOOL_TYPE_FINGER
            && matches!(
                action,
                AMOTION_EVENT_ACTION_HOVER_ENTER
                    | AMOTION_EVENT_ACTION_HOVER_MOVE
                    | AMOTION_EVENT_ACTION_HOVER_EXIT
            )
        {
            return false;
        }
        crate::platform::set_pointer_modifiers(input::android_modifiers(unsafe {
            AMotionEvent_getMetaState(event)
        }));
        let find = |id: i32| {
            let n = unsafe { AMotionEvent_getPointerCount(event) };
            (0..n).find(|&i| unsafe { AMotionEvent_getPointerId(event, i) } == id)
        };
        // Fingers and styluses first report their touches, ahead of the
        // pointer events the first finger also makes.
        if !mouse {
            let n = unsafe { AMotionEvent_getPointerCount(event) };
            let pointers = (0..n).map(|i| (unsafe { AMotionEvent_getPointerId(event, i) }, at(i)));
            let mut touches = std::mem::take(&mut self.touches);
            for &touch in touches.update(action, index, pointers) {
                self.deliver(Event::Touch(touch));
            }
            self.touches = touches;
        }
        // A mouse's buttons, each pressed and released on its own (the
        // middle and side buttons too), from the changes in its button state.
        if mouse
            && matches!(
                action,
                AMOTION_EVENT_ACTION_DOWN
                    | AMOTION_EVENT_ACTION_UP
                    | AMOTION_EVENT_ACTION_MOVE
                    | AMOTION_EVENT_ACTION_CANCEL
                    | AMOTION_EVENT_ACTION_BUTTON_PRESS
                    | AMOTION_EVENT_ACTION_BUTTON_RELEASE
            )
        {
            let state = unsafe { AMotionEvent_getButtonState(event) };
            let held = match action {
                // A tap on a touchpad can come with no button.
                AMOTION_EVENT_ACTION_DOWN if state == 0 => 1,
                AMOTION_EVENT_ACTION_UP | AMOTION_EVENT_ACTION_CANCEL => 0,
                _ => state,
            };
            // A cancelled press is released far away, so it doesn't click.
            let position = if action == AMOTION_EVENT_ACTION_CANCEL {
                Point::new(-1.0e9, -1.0e9)
            } else {
                at(0)
            };
            self.deliver(Event::PointerMoved { position });
            let was = std::mem::replace(&mut self.mouse_buttons, held);
            for (bits, state) in [
                (was & !held, ButtonState::Released),
                (held & !was, ButtonState::Pressed),
            ] {
                for button in input::android_buttons(bits) {
                    self.deliver(Event::PointerButton {
                        button,
                        state,
                        position,
                    });
                }
            }
            return true;
        }
        match action {
            AMOTION_EVENT_ACTION_DOWN => {
                let buttons = unsafe { AMotionEvent_getButtonState(event) };
                let button = if mouse && buttons & AMOTION_EVENT_BUTTON_SECONDARY != 0 {
                    PointerButton::Right
                } else if mouse && buttons & AMOTION_EVENT_BUTTON_TERTIARY != 0 {
                    PointerButton::Middle
                } else {
                    PointerButton::Left
                };
                let id = unsafe { AMotionEvent_getPointerId(event, 0) };
                self.pointer = Some((id, button));
                let position = at(0);
                self.deliver(Event::PointerMoved { position });
                self.deliver(Event::PointerButton {
                    button,
                    state: ButtonState::Pressed,
                    position,
                });
            }
            AMOTION_EVENT_ACTION_MOVE => {
                if let Some(i) = self.pointer.and_then(|(id, _)| find(id)) {
                    self.deliver(Event::PointerMoved { position: at(i) });
                }
            }
            AMOTION_EVENT_ACTION_UP | AMOTION_EVENT_ACTION_POINTER_UP => {
                let lifted = unsafe { AMotionEvent_getPointerId(event, index) };
                if let Some((id, button)) = self.pointer
                    && id == lifted
                {
                    self.pointer = None;
                    self.deliver(Event::PointerButton {
                        button,
                        state: ButtonState::Released,
                        position: at(index),
                    });
                    if !mouse {
                        // A finger that lifts leaves no hover behind.
                        self.deliver(Event::PointerLeft);
                    }
                }
            }
            AMOTION_EVENT_ACTION_CANCEL => {
                if let Some((_, button)) = self.pointer.take() {
                    // Released far away, so the press doesn't count as a tap.
                    self.deliver(Event::PointerButton {
                        button,
                        state: ButtonState::Released,
                        position: Point::new(-1.0e9, -1.0e9),
                    });
                    self.deliver(Event::PointerLeft);
                }
            }
            AMOTION_EVENT_ACTION_HOVER_MOVE | AMOTION_EVENT_ACTION_HOVER_ENTER => {
                self.deliver(Event::PointerMoved { position: at(0) });
            }
            // Another finger: reported as a touch above, not the pointer.
            AMOTION_EVENT_ACTION_POINTER_DOWN => {}
            AMOTION_EVENT_ACTION_HOVER_EXIT => self.deliver(Event::PointerLeft),
            AMOTION_EVENT_ACTION_SCROLL => {
                let (h, v) = unsafe {
                    (
                        AMotionEvent_getAxisValue(event, AMOTION_EVENT_AXIS_HSCROLL, 0),
                        AMotionEvent_getAxisValue(event, AMOTION_EVENT_AXIS_VSCROLL, 0),
                    )
                };
                self.deliver(Event::PointerMoved { position: at(0) });
                self.deliver(Event::Scroll {
                    delta: input::android_scroll(h, v),
                });
            }
            _ => return false,
        }
        true
    }

    /// Drain the command pipe's bytes; the commands themselves are in the queue.
    fn drain_pipe(&self) {
        let mut buf = [0u8; 64];
        while unsafe { read(self.instance.pipe.0, buf.as_mut_ptr().cast(), buf.len()) } > 0 {}
    }
}

/// Run the event loop on the UI thread [`start`] spawned, until the activity
/// is destroyed or the handler exits (which finishes the activity).
pub(crate) fn run<H>(attrs: WindowAttributes, mut handler: H) -> Result<(), PlatformError>
where
    H: FnMut(Event, &dyn Window) -> ControlFlow,
{
    let instance = PENDING
        .with(|p| p.borrow_mut().take())
        .ok_or(PlatformError::NoBackend(
            "no NativeActivity: call App::run from the thread android::start spawned",
        ))?;
    let looper = unsafe { ALooper_prepare(ALOOPER_PREPARE_ALLOW_NON_CALLBACKS) };
    if looper.is_null() {
        instance.set_phase(Phase::Exited);
        return Err(PlatformError::Os("ALooper_prepare failed".into()));
    }
    unsafe {
        ALooper_acquire(looper);
        ALooper_addFd(
            looper,
            instance.pipe.0,
            LOOPER_ID_COMMAND,
            ALOOPER_EVENT_INPUT,
            std::ptr::null(),
            std::ptr::null_mut(),
        );
    }
    let activity = unsafe { &*instance.activity };
    let vm = activity.vm;
    unsafe { jni::attach(vm) };

    // Wakeups and timers interrupt the poll.
    let looper_addr = looper as usize;
    crate::platform::wake::install(
        Arc::new(move || unsafe { ALooper_wake(looper_addr as *mut c_void) }),
        None,
    );
    choreographer::install();

    let config = read_config(activity);
    if attrs.fullscreen {
        set_fullscreen(instance.activity, true);
    }
    let view = Rc::new(View {
        instance: instance.clone(),
        window: Cell::new(std::ptr::null_mut()),
        window_size: Cell::new((1, 1)),
        content: Cell::new(None),
        insets: Cell::new(insets::WindowInsets::default()),
        edge_to_edge: attrs.edge_to_edge,
        bars_light: Cell::new(None),
        scale: Cell::new(config.scale),
        background: Cell::new([0, 0, 0, 0]),
        redraw: Cell::new(false),
        text_input: Cell::new(false),
        soft_input: Cell::new(false),
        presented: Cell::new(false),
        transparent: attrs.is_transparent(),
        hdr: attrs.hdr,
    });
    let mut lp = Loop {
        instance: instance.clone(),
        looper,
        queue: std::ptr::null_mut(),
        window: AndroidWindow { view: view.clone() },
        view,
        config,
        handler: &mut handler,
        exiting: false,
        pointer: None,
        touches: input::AndroidTouches::default(),
        mouse_buttons: 0,
        background: false,
        occluded: false,
        ended: false,
        dead_keys: dead_keys::DeadKeys::default(),
    };
    if let Some(c) = attrs.background {
        lp.view.set_background([c.r, c.g, c.b, 255]);
    }
    instance.set_phase(Phase::Running);
    // A new activity has no back callback yet: give it the app's last word.
    instance.request(|r| r.back_callback = Some(crate::platform::back_enabled()));
    let sdk = activity.sdk_version;
    if attrs.is_transparent() {
        // The wallpaper shows through, and the window composes with its
        // alpha.
        unsafe {
            ANativeActivity_setWindowFlags(instance.activity, translucent::FLAG_SHOW_WALLPAPER, 0)
        };
        let blur = attrs.blur;
        run_on_main(move |jni, activity| {
            if translucent::make_translucent(jni, activity, blur, sdk).is_none() {
                log("stipple: can't make the window translucent");
            }
        });
    }
    if attrs.edge_to_edge {
        run_on_main(move |jni, activity| {
            if screen::draw_edge_to_edge(jni, activity, sdk).is_none() {
                log("stipple: can't draw edge to edge");
            }
            screen::report(jni, activity, sdk);
        });
    }
    if let Some(set) = attrs.orientations {
        lp.window.set_orientations(set);
    }

    loop {
        if lp.run_commands() {
            break;
        }
        if crate::platform::wake::take(Instant::now()) {
            lp.deliver(Event::Wake);
        }
        if lp.view.redraw.take() && !lp.view.window.get().is_null() {
            lp.deliver(Event::RedrawRequested);
        }
        lp.view.sync_soft_input();

        let ms = match crate::platform::wake::timeout(Instant::now()) {
            // Round up, so the poll doesn't wake a hair early and spin.
            Some(t) => t.as_micros().div_ceil(1000).min(c_int::MAX as u128) as c_int,
            None => -1,
        };
        let (mut fd, mut events, mut data) = (0, 0, std::ptr::null_mut());
        match unsafe { ALooper_pollOnce(ms, &mut fd, &mut events, &mut data) } {
            LOOPER_ID_COMMAND => lp.drain_pipe(),
            LOOPER_ID_INPUT => lp.input(),
            ALOOPER_POLL_ERROR => break,
            // A wake, a callback (the choreographer's) or the timeout.
            _ => {}
        }
    }

    // Leave nothing pointing at this thread's looper.
    crate::platform::wake::install(Arc::new(|| {}), None);
    crate::platform::frame::install(Arc::new(|| {}), None);
    lp.detach_queue();
    let window = lp.view.window.replace(std::ptr::null_mut());
    drop(lp);
    unsafe {
        if !window.is_null() {
            ANativeWindow_release(window);
        }
        ALooper_removeFd(looper, instance.pipe.0);
        ALooper_release(looper);
        jni::detach(vm);
    }
    instance.set_phase(Phase::Exited);
    Ok(())
}

/// Hide (or show again) the status bar. Safe from any thread: the NDK posts
/// it to the main thread.
fn set_fullscreen(activity: *mut ANativeActivity, fullscreen: bool) {
    let (add, remove) = if fullscreen {
        (AWINDOW_FLAG_FULLSCREEN, 0)
    } else {
        (0, AWINDOW_FLAG_FULLSCREEN)
    };
    unsafe { ANativeActivity_setWindowFlags(activity, add, remove) };
}
