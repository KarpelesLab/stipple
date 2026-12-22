//! Lampwick as an Android app: `main.rs` as a module, started from
//! `ANativeActivity_onCreate`. It's the cdylib example `gamedemo_android`
//! in Cargo.toml; package it with
//!
//! ```sh
//! STIPPLE_APK_EXAMPLE=gamedemo_android \
//!   STIPPLE_APK_MANIFEST=examples/gamedemo/AndroidManifest.xml \
//!   bash examples/androiddemo/build-apk.sh x86_64 lampwick.apk
//! ```
//!
//! (`STIPPLE_APK_FEATURES=vk` or `gl` to draw with a GPU renderer.) It runs
//! in landscape, played with the touch controls (a stick at the bottom
//! left, "Flare" and pause at the right), and saves in the app's files
//! directory. The `--selftest` needs no window: build the `gamedemo`
//! example for the device's target and run it from `adb shell`.

#[cfg_attr(not(target_os = "android"), allow(dead_code, unused_imports))]
#[path = "main.rs"]
mod example;

#[cfg(target_os = "android")]
mod app {
    use std::ffi::c_void;
    use stipple::platform::backend::android::{self, ANativeActivity};

    /// The symbol Android resolves to start a NativeActivity.
    ///
    /// # Safety
    /// Called by Android, with a live activity.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn ANativeActivity_onCreate(
        activity: *mut ANativeActivity,
        saved_state: *mut c_void,
        saved_state_size: usize,
    ) {
        unsafe {
            android::start(
                activity,
                saved_state,
                saved_state_size,
                super::example::main,
            )
        };
    }
}
