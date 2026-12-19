//! Secure keyboard entry while a password field has focus.
//!
//! On macOS, `EnableSecureEventInput` (Carbon's HIToolbox) stops other
//! processes from reading keystrokes through event taps while it is on; the
//! system keeps a count, so every enable is balanced by a disable. Elsewhere
//! there is nothing equivalent to turn on: the IME is turned off for a
//! password field instead (see [`secure_focused`](crate::core::secure_focused)).

/// Ask for secure keyboard entry (`true`), or stop asking (`false`): for an
/// app that takes a secret somewhere other than a password field (a custom
/// PIN pad, a terminal's password prompt). It stays on for as long as the
/// app asks, whatever has the focus; a focused password field turns it on
/// too, by itself, and focus leaving that field doesn't undo the app's
/// request. It is off once neither asks. It does nothing where the platform
/// has no such mode.
pub fn set_secure_input(on: bool) {
    update(|r| r.app = on);
}

/// A password field took (`true`) or lost (`false`) the focus: the App
/// calls this, apart from what the app asks through [`set_secure_input`].
pub(crate) fn set_password_focused(on: bool) {
    update(|r| r.focus = on);
}

/// Whether secure keyboard entry is on (as far as Stipple turned it on):
/// the app asked for it, or a password field has the focus.
pub fn secure_input() -> bool {
    os::get()
}

/// Who wants secure keyboard entry on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Requests {
    /// The app, through [`set_secure_input`].
    app: bool,
    /// A focused password field.
    focus: bool,
}

impl Requests {
    /// On while either asks.
    const fn on(self) -> bool {
        self.app || self.focus
    }
}

static REQUESTS: std::sync::Mutex<Requests> = std::sync::Mutex::new(Requests {
    app: false,
    focus: false,
});

/// Change who asks, and bring the system's mode in line (under the lock, so
/// two threads' changes reach the system in order).
fn update(change: impl FnOnce(&mut Requests)) {
    let mut requests = REQUESTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    change(&mut requests);
    os::set(requests.on());
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod os {
    use std::sync::atomic::{AtomicBool, Ordering};

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn EnableSecureEventInput() -> i32;
        fn DisableSecureEventInput() -> i32;
    }

    static ON: AtomicBool = AtomicBool::new(false);

    pub(super) fn set(on: bool) {
        // Only on a change, so the system's count stays balanced.
        if ON.swap(on, Ordering::AcqRel) == on {
            return;
        }
        unsafe {
            if on {
                EnableSecureEventInput();
            } else {
                DisableSecureEventInput();
            }
        }
    }

    pub(super) fn get() -> bool {
        ON.load(Ordering::Acquire)
    }
}

#[cfg(not(target_os = "macos"))]
mod os {
    use std::sync::atomic::{AtomicBool, Ordering};

    static ON: AtomicBool = AtomicBool::new(false);

    pub(super) fn set(on: bool) {
        ON.store(on, Ordering::Release);
    }

    pub(super) fn get() -> bool {
        ON.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_on_while_the_app_or_a_password_field_asks() {
        let mut r = Requests::default();
        assert!(!r.on());
        r.focus = true;
        assert!(r.on(), "a focused password field");
        r.app = true;
        r.focus = false;
        assert!(r.on(), "focus leaving the field doesn't undo the app's");
        r.app = false;
        assert!(!r.on());
        r.app = true;
        r.focus = true;
        r.app = false;
        assert!(r.on(), "nor the app's `false` the field's");
    }

    /// The process-wide switch: only what holds whatever other tests'
    /// password fields do with the focus meanwhile.
    #[test]
    fn the_apps_request_outlives_a_password_fields_focus() {
        set_secure_input(true);
        assert!(secure_input());
        // Focus enters a password field, then leaves it: what the App
        // reports through `sync_ime`.
        set_password_focused(true);
        assert!(secure_input());
        set_password_focused(false);
        assert!(secure_input(), "still on: the app asked");
        set_secure_input(false);
    }
}
