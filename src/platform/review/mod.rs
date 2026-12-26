//! Asking for a rating: [`request_review`] asks the app store's own review
//! prompt to show, where there's one.
//!
//! | | How | Answer |
//! |---|---|---|
//! | iOS | `SKStoreReviewController` (`requestReviewInScene:`, iOS 14; `requestReview` before) | [`ReviewRequest::Requested`] |
//! | macOS | `SKStoreReviewController requestReview` (a Mac App Store app only) | [`ReviewRequest::Requested`] |
//! | Android | Google Play's In-App Review (`com.google.android.play:review`) over JNI, when the APK has the library; otherwise the app's page in the Play Store (`market://details?id=…`) | [`Requested`](ReviewRequest::Requested), else [`StorePage`](ReviewRequest::StorePage) |
//! | Windows | the Microsoft Store's review page for a packaged app (`ms-windows-store://review/?PFN=…`) | [`StorePage`](ReviewRequest::StorePage), else [`Unavailable`](ReviewRequest::Unavailable) |
//! | Linux, web | — | [`ReviewRequest::Unavailable`] |
//!
//! The system decides whether its prompt shows (StoreKit shows it at most
//! three times in 365 days, Google Play keeps a quota of its own, neither
//! shows it in a TestFlight or internal-testing build the same way), and
//! neither says whether it did or what the user gave. So the answer says
//! what was asked, never that a prompt appeared.
//!
//! See `docs/game-services.md`.

#[cfg(any(target_os = "ios", target_os = "macos"))]
#[allow(unsafe_code)]
mod apple;

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod windows;

/// What [`request_review`] did.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReviewRequest {
    /// The store's in-app review prompt was asked for: StoreKit's, or
    /// Google Play's In-App Review flow. The system decides whether it
    /// shows, and doesn't say.
    Requested,
    /// There's no in-app prompt here, so the app's page in its store was
    /// opened instead, where the user can rate it: the Play Store's (an APK
    /// without the In-App Review library), the Microsoft Store's review page
    /// (a packaged Windows app).
    StorePage,
    /// Neither: no store here (Linux, the web, an unpackaged Windows app),
    /// or nothing could open it (no activity yet on Android, no Play Store
    /// and no browser). The reason goes to the log.
    Unavailable,
}

/// Ask the app store to prompt the user for a rating, and say what was
/// asked. Call it at a calm moment the player earned (a level won, a goal
/// reached), not from a button: the stores' guidelines ask for that, and
/// both may show nothing (StoreKit shows its card at most three times in
/// 365 days, Google Play keeps a quota of its own). For a button ("Rate
/// us"), open the store page with [`open_url`](crate::platform::open_url)
/// instead.
///
/// - iOS, macOS: StoreKit's `SKStoreReviewController` ([`Requested`](ReviewRequest::Requested)).
/// - Android: Google Play's In-App Review when the APK has
///   `com.google.android.play:review` ([`Requested`](ReviewRequest::Requested)),
///   else the app's Play Store page ([`StorePage`](ReviewRequest::StorePage)).
/// - Windows: the Microsoft Store's review page for a packaged app
///   ([`StorePage`](ReviewRequest::StorePage)).
/// - Linux, the web, an unpackaged Windows app:
///   [`Unavailable`](ReviewRequest::Unavailable).
///
/// Call it from the UI thread; it returns at once, before the prompt shows.
///
/// ```no_run
/// use stipple::platform::{ReviewRequest, request_review};
/// match request_review() {
///     ReviewRequest::Requested => {}   // the system may show its prompt
///     ReviewRequest::StorePage => {}   // the store's page opened instead
///     _ => {}                          // no store here
/// }
/// ```
pub fn request_review() -> ReviewRequest {
    os::request_review()
}

/// The Play Store's page for the app with package `package`, in the Play
/// Store app (`market:`), then on the web, where Android falls back when no
/// app takes `market:` links.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
pub(crate) fn play_store_urls(package: &str) -> [String; 2] {
    [
        format!("market://details?id={package}"),
        format!("https://play.google.com/store/apps/details?id={package}"),
    ]
}

/// The Microsoft Store's review page for the packaged app of package family
/// name `family` (`Publisher.App_8wekyb3d8bbwe`).
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
pub(crate) fn windows_store_review_url(family: &str) -> String {
    let encoded: String = family
        .bytes()
        .flat_map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
                vec![b as char]
            } else {
                format!("%{b:02X}").chars().collect()
            }
        })
        .collect();
    format!("ms-windows-store://review/?PFN={encoded}")
}

// ---- Per-platform dispatch -------------------------------------------------

#[cfg(any(target_os = "ios", target_os = "macos"))]
mod os {
    pub(super) use super::apple::request_review;
}

#[cfg(target_os = "android")]
mod os {
    pub(super) use crate::platform::backend::android::play::request_review;
}

#[cfg(target_os = "windows")]
mod os {
    pub(super) use super::windows::request_review;
}

#[cfg(not(any(
    target_os = "ios",
    target_os = "macos",
    target_os = "android",
    target_os = "windows"
)))]
mod os {
    use super::ReviewRequest;

    pub(super) fn request_review() -> ReviewRequest {
        ReviewRequest::Unavailable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_play_store_page_in_the_app_then_on_the_web() {
        let [app, web] = play_store_urls("com.example.everguild");
        assert_eq!(app, "market://details?id=com.example.everguild");
        assert_eq!(
            web,
            "https://play.google.com/store/apps/details?id=com.example.everguild"
        );
    }

    #[test]
    fn the_microsoft_store_review_page_names_the_package_family() {
        assert_eq!(
            windows_store_review_url("Karpeles.Everguild_8wekyb3d8bbwe"),
            "ms-windows-store://review/?PFN=Karpeles.Everguild_8wekyb3d8bbwe"
        );
        // Anything outside a family name's characters is escaped.
        assert_eq!(
            windows_store_review_url("a b&c"),
            "ms-windows-store://review/?PFN=a%20b%26c"
        );
    }

    #[cfg(not(any(
        target_os = "ios",
        target_os = "macos",
        target_os = "android",
        target_os = "windows"
    )))]
    #[test]
    fn nothing_to_ask_without_a_store() {
        assert_eq!(request_review(), ReviewRequest::Unavailable);
    }
}
