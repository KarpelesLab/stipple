//! iOS and macOS: StoreKit's `SKStoreReviewController`, through the
//! Objective-C runtime.
//!
//! On iOS the request names the app window's scene (`requestReviewInScene:`,
//! iOS 14), else goes without (`requestReview`); on macOS it's
//! `requestReview` (10.14), which shows only in an app from the Mac App
//! Store. StoreKit is loaded if nothing linked it yet. The request is made
//! on the main queue (after launch, for a call made before).

use super::ReviewRequest;
use crate::platform::games::apple::after;
use crate::platform::native::objc::{Id, class, load_framework, msg, sel, with_pool};

pub(crate) fn request_review() -> ReviewRequest {
    if load_framework("StoreKit").is_null() || class("SKStoreReviewController").is_null() {
        eprintln!("stipple: no SKStoreReviewController: can't ask for a review");
        return ReviewRequest::Unavailable;
    }
    after(0, || with_pool(ask));
    ReviewRequest::Requested
}

/// On the main thread: ask StoreKit.
fn ask() {
    let controller = class("SKStoreReviewController");
    if unsafe { ask_in_scene(controller) } {
        return;
    }
    let s = sel("requestReview");
    unsafe {
        if msg!(controller, "respondsToSelector:", (s: *mut std::ffi::c_void) -> bool) {
            msg!(controller, "requestReview", () -> ());
            eprintln!("stipple: review requested (requestReview)");
        } else {
            eprintln!("stipple: SKStoreReviewController can't request a review here");
        }
    }
}

/// `requestReviewInScene:` with the app window's scene, where there's both
/// (iOS 14). Whether it asked.
#[cfg(target_os = "ios")]
unsafe fn ask_in_scene(controller: Id) -> bool {
    unsafe {
        let scene = window_scene();
        let s = sel("requestReviewInScene:");
        if scene.is_null()
            || !msg!(controller, "respondsToSelector:", (s: *mut std::ffi::c_void) -> bool)
        {
            return false;
        }
        msg!(controller, "requestReviewInScene:", (scene: Id) -> ());
        eprintln!("stipple: review requested (requestReviewInScene:)");
        true
    }
}

/// macOS has no scenes.
#[cfg(target_os = "macos")]
unsafe fn ask_in_scene(_controller: Id) -> bool {
    false
}

/// The scene of the app's window (iOS 13), if it has one yet.
#[cfg(target_os = "ios")]
unsafe fn window_scene() -> Id {
    unsafe {
        let view = crate::platform::backend::ios::app_view();
        if view.is_null() {
            return std::ptr::null_mut();
        }
        let window = msg!(view, "window", () -> Id);
        let s = sel("windowScene");
        if window.is_null()
            || !msg!(window, "respondsToSelector:", (s: *mut std::ffi::c_void) -> bool)
        {
            return std::ptr::null_mut();
        }
        msg!(window, "windowScene", () -> Id)
    }
}
