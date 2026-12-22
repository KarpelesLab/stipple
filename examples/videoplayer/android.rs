//! This example as an Android app: `main.rs` as a module, started from
//! `ANativeActivity_onCreate`. It's the cdylib example `videoplayer_android`
//! in Cargo.toml; package it with
//!
//! ```sh
//! STIPPLE_APK_EXAMPLE=videoplayer_android STIPPLE_APK_FEATURES=video,audio \
//!   STIPPLE_APK_MANIFEST=examples/videoplayer/AndroidManifest.xml \
//!   bash examples/androiddemo/build-apk.sh x86_64 videoplayer.apk
//! ```
//!
//! (`video,audio,gl` or `video,audio,vk` to draw with a GPU renderer, which
//! samples `MediaCodec`'s buffers without a copy.) The bundled H.264 clip
//! starts with the app, looping, `MediaCodec` decoding it and its Opus
//! track playing through AAudio. Its `println!`s go to logcat under the
//! `stipple` tag: what decodes it, then a line as each second of the clip
//! starts and at each pause, mute or change of volume (see `main.rs`).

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
