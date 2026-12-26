//! This example as an Android app: `main.rs` as a module, started from
//! `ANativeActivity_onCreate`. It's the cdylib example `mediasession_android`
//! in Cargo.toml; package it with
//!
//! ```sh
//! STIPPLE_APK_EXAMPLE=mediasession_android \
//!   STIPPLE_APK_MANIFEST=examples/mediasession/AndroidManifest.xml \
//!   bash examples/androiddemo/build-apk.sh x86_64 mediasession.apk
//! ```
//!
//! Its manifest declares Stipple's media playback service, so the pretend
//! player stays in the foreground while it plays (see
//! `docs/media-session.md`).
//!
//! An Android app has no command line: the flags come from the system
//! property `debug.stipple.mediasession`, words split at commas or spaces,
//! each word but a number standing for its `--` flag. `play,drop,60` is
//! `--play --drop 60`:
//!
//! ```sh
//! adb shell setprop debug.stipple.mediasession play,drop,60
//! ```
//!
//! Its `println!`s go to logcat under the `stipple` tag
//! (`mediasession: command Next`), which
//! `.github/scripts/media-session-android.sh` reads back.

#[cfg_attr(not(target_os = "android"), allow(dead_code, unused_imports))]
#[path = "main.rs"]
mod example;

/// The flags `property` stands for: `play,drop,60` is `--play --drop 60`.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn flags(property: &str) -> Vec<String> {
    let words = property
        .split([',', ' '])
        .map(str::trim)
        .filter(|w| !w.is_empty());
    let flag = |w: &str| {
        if w.starts_with('-') || w.parse::<f64>().is_ok() {
            w.to_string()
        } else {
            format!("--{w}")
        }
    };
    std::iter::once("mediasession".to_string())
        .chain(words.map(flag))
        .collect()
}

#[cfg(target_os = "android")]
mod app {
    use std::ffi::{CStr, c_char, c_int, c_void};
    use stipple::platform::backend::android::{self, ANativeActivity};

    unsafe extern "C" {
        fn __system_property_get(name: *const c_char, value: *mut c_char) -> c_int;
    }

    /// A system property's value (empty when it isn't set).
    fn property(name: &CStr) -> String {
        // PROP_VALUE_MAX.
        let mut value = [0 as c_char; 92];
        // SAFETY: a NUL-terminated name, and room for the longest value.
        unsafe { __system_property_get(name.as_ptr(), value.as_mut_ptr()) };
        // SAFETY: bionic NUL-terminates what it writes.
        unsafe { CStr::from_ptr(value.as_ptr()) }
            .to_string_lossy()
            .into_owned()
    }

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
        let args = super::flags(&property(c"debug.stipple.mediasession"));
        unsafe {
            android::start(activity, saved_state, saved_state_size, move || {
                super::example::run(args)
            })
        };
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_property_stands_for_flags() {
        assert_eq!(
            super::flags("play,drop,60"),
            ["mediasession", "--play", "--drop", "60"]
        );
        assert_eq!(
            super::flags(" seconds 90 "),
            ["mediasession", "--seconds", "90"]
        );
        assert_eq!(super::flags(""), ["mediasession"]);
        assert_eq!(super::flags("--play"), ["mediasession", "--play"]);
    }
}
