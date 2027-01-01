//! Backend selection.
//!
//! Each supported OS gets a module here that implements the backend window
//! contract and an event loop against that platform's lowest idiomatic interface, written
//! by hand with no windowing crates:
//!
//! - **Linux**: Wayland (`wl_shm`), then X11 (MIT-SHM), over their wire
//!   protocols.
//! - **Windows**: Win32 (`HWND`, GDI blit).
//! - **macOS**: AppKit (`NSWindow`/`NSView`).
//! - **iOS**: UIKit (`UIApplicationMain`, `UIView`).
//! - **Android**: NDK `NativeActivity` / `ANativeWindow`.
//!
//! A headless backend is always available, so the rest of the stack builds, runs
//! and is golden-image testable on any target. [`App::run`](crate::App::run)
//! picks the native backend for the target; on Linux it tries Wayland, then X11, then headless. On the web
//! (`web`) a `wasm32` module renders frames that a page script blits to a
//! `<canvas>`, and the page drives the loop (see `docs/platforms/web.md`).

use crate::platform::ControlFlow;
use crate::platform::event::Event;
use crate::platform::window::{Window, WindowAttributes};

pub(crate) mod headless;

#[cfg(any(target_os = "linux", target_os = "fullrust"))]
pub(crate) mod wayland;

/// The launcher's startup id and activation token, and `WM_CLASS` (Linux;
/// its pure parts tested everywhere).
#[cfg(any(target_os = "linux", target_os = "fullrust", test))]
#[cfg_attr(
    not(any(target_os = "linux", target_os = "fullrust")),
    allow(dead_code)
)]
pub(crate) mod startup;

// Public only for the repository's `dri3probe` and `dmabuftest` harness
// examples, which drive the DRI3/Present probes directly.
#[cfg(any(target_os = "linux", target_os = "fullrust"))]
#[doc(hidden)]
pub mod x11;

#[cfg(target_os = "windows")]
pub(crate) mod windows;

#[cfg(target_os = "macos")]
pub(crate) mod macos;

/// A `CAMetalLayer` over a view, for GPU presentation (macOS, iOS).
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub(crate) mod metal_layer;

// Public only for the repository's `touchdemo` harness example, which drives
// the UIKit text-input protocol through `ios::simulate`.
#[cfg(target_os = "ios")]
#[doc(hidden)]
pub mod ios;
// The iOS backend's UIKit-free parts, unit-tested on every host.
// The macOS backend's AppKit-free accessibility parts, likewise.
#[cfg(all(test, not(target_os = "ios")))]
#[path = "ios/a11y_tree.rs"]
mod ios_a11y_tree;
// The Android backend's virtual view ids, likewise.
#[cfg(all(test, not(target_os = "android")))]
#[path = "android/a11y/ids.rs"]
mod android_a11y_ids;
#[cfg(all(test, not(target_os = "android")))]
#[path = "android/a11y/scroll.rs"]
mod android_a11y_scroll;
#[cfg(all(test, not(target_os = "ios")))]
#[path = "ios/doc.rs"]
mod ios_doc;
#[cfg(all(test, not(target_os = "ios")))]
#[path = "ios/edge_swipe.rs"]
pub(crate) mod ios_edge_swipe;
#[cfg(all(test, not(target_os = "ios")))]
#[path = "ios/focus.rs"]
mod ios_focus;
#[cfg(all(test, not(target_os = "ios")))]
#[path = "ios/saved_state.rs"]
mod ios_saved_state;
#[cfg(all(test, not(target_os = "macos")))]
#[path = "macos/ax_plan.rs"]
mod macos_ax_plan;

// The Android backend's NDK-free parts, unit-tested on every host.
#[cfg(all(test, not(target_os = "android")))]
#[path = "android/dead_keys.rs"]
mod android_dead_keys;
#[cfg(all(test, not(target_os = "android")))]
#[path = "android/dex_file.rs"]
mod android_dex_file;
#[cfg(all(test, not(target_os = "android")))]
#[path = "android/hdr.rs"]
mod android_hdr;
#[cfg(all(test, not(target_os = "android")))]
#[path = "android/insets.rs"]
mod android_insets;
#[cfg(all(test, not(target_os = "android")))]
#[path = "android/media_buttons.rs"]
mod android_media_buttons;
#[cfg(all(test, not(target_os = "android")))]
#[path = "android/permission_state.rs"]
mod android_permission_state;
#[cfg(all(test, not(target_os = "android")))]
#[path = "android/requests.rs"]
mod android_requests;
#[cfg(all(test, not(target_os = "android")))]
#[path = "android/text_spans.rs"]
mod android_text_spans;
#[cfg(all(test, not(target_os = "ios")))]
#[path = "ios/pan_scroll.rs"]
mod ios_pan_scroll;

/// What iOS and Android drops carry, as `DropData` (system-free, tested on
/// hosts).
#[cfg(any(target_os = "ios", target_os = "android", test))]
pub(crate) mod mobile_drop;

/// Files dragged out of the app on Android: the provider's URIs and types
/// (system-free, tested on hosts).
#[cfg(any(target_os = "android", test))]
pub(crate) mod mobile_drag;

/// The Android entry point: an app's `ANativeActivity_onCreate` hands the
/// activity to [`android::start`].
#[cfg(target_os = "android")]
pub mod android;

// Public only because the `web_app!` macro expands to calls into it.
#[cfg(target_arch = "wasm32")]
#[allow(unsafe_code)]
#[doc(hidden)]
pub mod web;
// The ARIA overlay's runs are plain Rust: tested on the host too.
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "web/aria_runs.rs"]
mod web_aria_runs;
// So is what a keydown does there.
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "web/keydown.rs"]
mod web_keydown;

/// Deliver [`Event::ThemeChanged`] (and [`Event::LocaleChanged`]) ahead of the wake that follows an appearance
/// change, which the OS reports through a notification, a window message or (on
/// Linux) a D-Bus signal heard on another thread, and the events
/// [`shell::post`](crate::platform::shell) queued from other threads (tray
/// picks on Linux), and the [`Event::Gamepad`]s waiting.
fn with_theme_changes<H>(mut handler: H) -> impl FnMut(Event, &dyn Window) -> ControlFlow
where
    H: FnMut(Event, &dyn Window) -> ControlFlow,
{
    move |event, window| {
        if matches!(event, Event::Wake) {
            if crate::platform::native::take_changed()
                && handler(Event::ThemeChanged, window) == ControlFlow::Exit
            {
                return ControlFlow::Exit;
            }
            if crate::platform::locale::take_changed()
                && handler(Event::LocaleChanged, window) == ControlFlow::Exit
            {
                return ControlFlow::Exit;
            }
            // The media session's changes go to the system from here.
            crate::platform::media::sync();
            // Tray picks heard on another thread (Linux's D-Bus service).
            for posted in crate::platform::shell::take_posted() {
                if handler(posted, window) == ControlFlow::Exit {
                    return ControlFlow::Exit;
                }
            }
            // Gamepad input, read on a thread, a timer or from the page.
            for pad in crate::platform::gamepad::take_events() {
                if handler(Event::Gamepad(pad), window) == ControlFlow::Exit {
                    return ControlFlow::Exit;
                }
            }
        }
        handler(event, window)
    }
}

/// Run `handler` against the best available native backend, falling back to a
/// one-shot [`headless`] present when no display is reachable.
///
/// The handler receives platform-neutral [`Event`]s and the live [`Window`];
/// returning [`ControlFlow::Exit`] tears the loop down.
///
/// On the web this returns at once: the page keeps calling the handler.
// `mut` is used by the native backends that can fail over (they take
// `&mut handler`); on targets with no such backend the handler is moved
// straight to its only backend, so the `mut` is unused there.
#[cfg_attr(
    not(any(
        target_os = "linux",
        target_os = "fullrust",
        target_os = "windows",
        target_os = "macos",
        target_os = "android"
    )),
    allow(unused_mut)
)]
pub(crate) fn run<H>(attrs: WindowAttributes, handler: H)
where
    H: FnMut(Event, &dyn Window) -> ControlFlow + 'static,
{
    let handler = with_theme_changes(handler);
    // A URL the desktop's protocol handler started the app with.
    #[cfg(any(target_os = "linux", target_os = "fullrust", target_os = "windows"))]
    crate::platform::incoming_url::post_launch_args();
    // Window activation and screen-reader actions for the AT-SPI bridge.
    #[cfg(any(target_os = "linux", target_os = "fullrust"))]
    let handler = crate::platform::atspi::wrap(handler);
    let mut handler = handler;
    // The page drives the web's loop, so the handler outlives this call.
    #[cfg(target_arch = "wasm32")]
    {
        web::run(attrs, handler);
    }
    // iOS hands control to UIApplicationMain (which never returns), so it owns
    // the handler outright rather than falling through to headless.
    #[cfg(target_os = "ios")]
    {
        let _ = ios::run(attrs, handler);
    }
    #[cfg(not(any(target_os = "ios", target_arch = "wasm32")))]
    {
        #[cfg(any(target_os = "linux", target_os = "fullrust"))]
        {
            // Wayland is preferred; fall back to X11, then headless.
            if wayland::available() {
                match wayland::run(attrs.clone(), &mut handler) {
                    Ok(()) => return,
                    Err(err) => {
                        eprintln!(
                            "stipple: Wayland backend unavailable ({err}); falling back to X11/headless"
                        );
                    }
                }
            }
            if x11::available() {
                match x11::run(attrs.clone(), &mut handler) {
                    Ok(()) => return,
                    Err(err) => {
                        eprintln!(
                            "stipple: X11 backend unavailable ({err}); falling back to headless"
                        );
                    }
                }
            }
        }
        #[cfg(target_os = "windows")]
        {
            match windows::run(attrs.clone(), &mut handler) {
                Ok(()) => return,
                Err(err) => {
                    eprintln!(
                        "stipple: Windows backend unavailable ({err}); falling back to headless"
                    );
                }
            }
        }
        #[cfg(target_os = "macos")]
        {
            match macos::run(attrs.clone(), &mut handler) {
                Ok(()) => return,
                Err(err) => {
                    eprintln!(
                        "stipple: macOS backend unavailable ({err}); falling back to headless"
                    );
                }
            }
        }
        #[cfg(target_os = "android")]
        {
            match android::run(attrs.clone(), &mut handler) {
                Ok(()) => return,
                Err(err) => {
                    eprintln!(
                        "stipple: Android backend unavailable ({err}); falling back to headless"
                    );
                }
            }
        }
        // Headless fallback: present one frame, then close.
        let _ = headless::run(
            attrs,
            [Event::RedrawRequested, Event::CloseRequested],
            handler,
        );
    }
}
