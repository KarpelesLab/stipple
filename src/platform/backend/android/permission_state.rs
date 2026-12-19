//! Where a permission stands, from what Android says and what Stipple wrote
//! down, and the list of the permissions asked for. System-free, so it's
//! tested on every host; [`permission`](super::permission) asks the system.
//!
//! Android doesn't tell "never asked" from "refused" (both are just not
//! granted), so the permissions the user answered a prompt for are written
//! down: not held and never answered is
//! [`NotDetermined`](PermissionStatus::NotDetermined), not held after an
//! answer is [`Denied`](PermissionStatus::Denied).
//!
//! Notifications have a switch of their own in the settings
//! (`NotificationManager.areNotificationsEnabled()`), which only says
//! something once the app may post at all: from Android 13 it is `false`
//! until `POST_NOTIFICATIONS` is granted, so on an app that never asked it
//! means "not asked", not "refused". It's read only when the permission is
//! held (or, before Android 13, where there is no permission to hold).

use crate::platform::permission::PermissionStatus;

/// What decides a permission's status.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Facts {
    /// Whether the app holds it: `checkSelfPermission` says granted, or
    /// there is nothing to ask for on this Android version.
    pub(crate) held: bool,
    /// Whether the user answered a prompt for it (see [`add`]).
    pub(crate) asked: bool,
}

/// Where a permission stands. `enabled` is only called for a permission the
/// app holds: pass `areNotificationsEnabled()` for notifications, and
/// `|| true` for the others.
pub(crate) fn decide(facts: Facts, enabled: impl FnOnce() -> bool) -> PermissionStatus {
    if !facts.held {
        return if facts.asked {
            PermissionStatus::Denied
        } else {
            PermissionStatus::NotDetermined
        };
    }
    if enabled() {
        PermissionStatus::Granted
    } else {
        PermissionStatus::Denied
    }
}

/// Whether `name` is in the asked list `text` (one permission a line).
pub(crate) fn listed(text: &str, name: &str) -> bool {
    text.lines().any(|l| l == name)
}

/// `text` with `names` added, each once. `None` when they were all there.
pub(crate) fn add(text: &str, names: &[&str]) -> Option<String> {
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    let mut changed = false;
    for name in names {
        if !listed(&out, name) {
            out.push_str(name);
            out.push('\n');
            changed = true;
        }
    }
    changed.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTIFICATIONS: &str = "android.permission.POST_NOTIFICATIONS";

    fn never() -> bool {
        panic!("the notification switch is only read once the permission is held")
    }

    #[test]
    fn a_fresh_install_is_not_determined() {
        // Android 13+, never asked: areNotificationsEnabled() is false there,
        // and must not be read as a refusal (#103).
        let facts = Facts {
            held: false,
            asked: false,
        };
        assert_eq!(decide(facts, never), PermissionStatus::NotDetermined);
    }

    #[test]
    fn refused_after_asking_is_denied() {
        let facts = Facts {
            held: false,
            asked: true,
        };
        assert_eq!(decide(facts, never), PermissionStatus::Denied);
    }

    #[test]
    fn held_follows_the_notification_switch() {
        for asked in [false, true] {
            let facts = Facts { held: true, asked };
            assert_eq!(decide(facts, || true), PermissionStatus::Granted);
            // Granted, then switched off in the settings; or, before Android
            // 13, switched off with nothing to ask.
            assert_eq!(decide(facts, || false), PermissionStatus::Denied);
        }
    }

    #[test]
    fn the_asked_list_keeps_each_name_once() {
        assert!(!listed("", NOTIFICATIONS));
        let text = add("", &[NOTIFICATIONS]).expect("added");
        assert_eq!(text, format!("{NOTIFICATIONS}\n"));
        assert!(listed(&text, NOTIFICATIONS));
        assert!(!listed(&text, "android.permission.CAMERA"));
        assert_eq!(add(&text, &[NOTIFICATIONS]), None);
        let both = add(&text, &["android.permission.CAMERA", NOTIFICATIONS]).expect("added");
        assert_eq!(
            both,
            format!("{NOTIFICATIONS}\nandroid.permission.CAMERA\n")
        );
    }

    #[test]
    fn a_list_without_a_last_newline_is_completed() {
        let text = add("android.permission.CAMERA", &[NOTIFICATIONS]).expect("added");
        assert_eq!(
            text,
            format!("android.permission.CAMERA\n{NOTIFICATIONS}\n")
        );
        // A name that is only the start of a line isn't the line.
        assert!(!listed(&text, "android.permission.CAM"));
    }
}
