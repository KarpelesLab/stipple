# Game services and store reviews

A mobile game's online corner, as far as the platforms provide it:

- **A store review prompt** ([below](#asking-for-a-review)):
  `platform::request_review()` asks StoreKit, or Google Play's In-App
  Review, for its rating card.
- **Signing in to the platform's game service**
  ([below](#signing-in)): `platform::game_services()` signs the player in to
  Game Center (iOS, macOS) or Play Games Services (Android), says who they
  are, and tells [`App::on_game_player`](#signing-in) each time that changes.
- **Achievements and leaderboards** ([below](#achievements-and-leaderboards)):
  unlock one, submit a score.

Not here, on purpose:

- **Rewarded and other ads.** Ad networks (AdMob, AppLovin, Unity Ads) ship
  their own SDKs (Java, Objective-C, Swift, with their own views, consent
  flows and mediation) and change them often; Stipple doesn't wrap any. An
  app can still drive one: on Android through
  [`platform::android`](platforms/android.md) (JNI, the activity, the main
  thread) with the SDK packaged by cargo-stipple's
  [`libraries`](packaging.md#android-libraries-aars-and-jars), on iOS through
  the Objective-C runtime.
- **Skeletal (Spine-style) and Live2D-style animation.** A runtime for
  either belongs in a crate of its own over the canvas's `Scene`; Stipple
  draws frame sprites and tweened transforms ([games.md](games.md)).
- **HTTP, a backend, a database.** Plain crates.

The `gameservices` example shows all of it: the player, a "Sign in" button
while there's none, an achievement, a score, and "Rate the game".

## Asking for a review

```rust,no_run
use stipple::platform::{ReviewRequest, request_review};

// After a level the player won, not from a button.
match request_review() {
    ReviewRequest::Requested => {} // the store may show its card
    ReviewRequest::StorePage => {} // no in-app card here: the store page opened
    _ => {}                        // no store (Linux, the web)
}
```

| | How | Answer |
|---|---|---|
| iOS | `SKStoreReviewController requestReviewInScene:` with the app window's scene (iOS 14; `requestReview` before) | `Requested` |
| macOS | `SKStoreReviewController requestReview` (an app from the Mac App Store; nothing shows otherwise) | `Requested` |
| Android | Google Play's In-App Review (`com.google.android.play:review`) when the APK has it; otherwise the app's Play Store page (`market://details?id=…`, the web page without the Play Store app) | `Requested`, else `StorePage` |
| Windows | a packaged (MSIX) app: the Microsoft Store's review page (`ms-windows-store://review/?PFN=…`) | `StorePage`; unpackaged: `Unavailable` |
| Linux, web | — | `Unavailable` |

`Requested` means the request was made, never that a card showed: the store
decides, and says nothing either way (nor what the player gave). StoreKit
shows its card at most three times in 365 days, always in a development
build, never in TestFlight; Google Play keeps a quota of its own, shows the
card on the internal test track and through internal app sharing, and
doesn't once the player has reviewed. So ask at a calm moment the player
earned, never from a button and never with a reward attached (both stores'
guidelines forbid it). For a "Rate us" button, open the store page with
`platform::open_url` instead.

On Android the library is found in the app's class loader on the calling
thread; then, on Android's main thread,
`ReviewManagerFactory.create(activity).requestReviewFlow()` and, with the
`ReviewInfo` it gives, `launchReviewFlow(activity, info)`, heard through an
`OnCompleteListener` proxied over Stipple's native invocation handler (no
Java of Stipple's, as with [in-app purchases](purchases.md)). A failure on
the way (no Play Store, signed out) goes to logcat; `Requested` was already
answered.

## Signing in

```rust,no_run
use stipple::platform::{GamePlayer, game_services};
use stipple::prelude::*;

#[derive(Default)]
struct State { player: Option<GamePlayer> }

fn view(state: &State, cx: &mut Cx<State>) -> Element {
    let mut items = vec![];
    match &state.player {
        Some(p) if p.authenticated => items.push(label(cx, p.display_name.as_str())),
        Some(p) if p.can_sign_in => items.push(
            button(cx, "Sign in").on_tap(cx, |_| game_services().sign_in()),
        ),
        _ => {}
    }
    column(items)
}

fn main() {
    let app = App::new(State::default(), view)
        // The first answer, and each change after it.
        .on_game_player(|s, p: &GamePlayer| s.player = Some(p.clone()));
    // Early: Apple asks for it as soon as the game can show its sheet.
    game_services().authenticate();
    app.run();
}
```

`authenticate()` signs the player in the way the platform does at launch;
`sign_in()` is for a "Sign in" button. Each answer that changes the player
goes to `App::on_game_player` (as `Event::GamePlayer`), and the views are
built again, so a view can also read `game_services().player()`.

A `GamePlayer` has:

| Field | |
|---|---|
| `authenticated` | signed in |
| `id` | the player's id for this game, stable across devices: Game Center's `gamePlayerID`, Play Games' player id. Key a cloud save by it. |
| `team_id` | Game Center's `teamPlayerID`, the same in all of the developer team's games; empty on Play Games |
| `display_name` | the name to show |
| `can_sign_in` | whether `sign_in()` can show a sign-in screen now |
| `error` | why not signed in, when the service said: `Cancelled` (the player closed the screen), `Unavailable(…)` (the game isn't set up, or there's no service), `Network`, `NotSignedIn`, `Service(…)` |

**Game Center** (iOS, macOS). `authenticate()` sets `GKLocalPlayer`'s
`authenticateHandler` (once; GameKit is loaded then, nothing links it).
Signed in already, the player arrives at once. Otherwise GameKit hands over
its sign-in sheet, which Stipple presents over the app as soon as the window
is up (`GKDialogController` on macOS), and the outcome arrives when the
player is done. GameKit calls the handler again when the player changes:
signed out in Settings and back to the game. After a cancelled sheet
GameKit offers no other for the session; the player signs in from Settings
(`can_sign_in` is false then).

The game must be known to Game Center: an App Store Connect record for its
bundle id with Game Center on, and the `com.apple.developer.game-center`
entitlement (cargo-stipple's `game-center = true` under
`[package.metadata.stipple.ios]`; on macOS, in the app's signed
entitlements). Otherwise the answer is `Unavailable("Game Center: … not
recognized … (15)")`. Sandbox accounts sign in on development builds.

**Play Games Services v2** (Android). The library
(`com.google.android.gms:play-services-games-v2`) must be in the APK, like
Play Billing's: `play-games = true` and `play-games-app-id` in cargo-stipple
([packaging.md](packaging.md#google-plays-in-app-review-and-play-games-services)),
or with Gradle:

```kotlin
implementation("com.google.android.gms:play-services-games-v2:22.1.0")
implementation("com.google.android.play:review:2.0.2") // for request_review
```

```xml
<!-- In <application>: the game's project id, as a string resource. -->
<meta-data android:name="com.google.android.gms.games.APP_ID"
    android:value="@string/game_services_project_id"/>
```

Nothing in Java references the libraries (Stipple calls them by name), so
keep them from R8 when minifying:

```proguard
-keep class com.google.android.gms.games.** { *; }
-keep class com.google.android.gms.tasks.** { *; }
-keep class com.google.android.play.core.review.** { *; }
```

`authenticate()` calls `PlayGamesSdk.initialize` once, then asks whether
the SDK's automatic sign-in worked (`GamesSignInClient.isAuthenticated`):
no screen shows. Signed in, the player comes from
`PlayersClient.getCurrentPlayer`. `sign_in()` shows Play Games' sign-in
screen (`signIn`); closing it answers `Cancelled`. A project that doesn't
match the app (its package, and the SHA-1 of the key that signs it: Play
App Signing's for the store, the upload or debug key's for testing, each
added as a credential in the Play Console) fails with `DEVELOPER_ERROR`,
reported as `Unavailable`. Without the library, everything answers
`Unavailable("the Play Games Services library isn't in the APK …")`.

**Elsewhere** (Windows, Linux, the web): `kind()` is `Unavailable`, and
`authenticate()` answers a signed-out player with
`GameServicesError::Unavailable`.

## Achievements and leaderboards

```rust,no_run
use stipple::platform::game_services;

let games = game_services();
let _ = games.unlock_achievement("first_win"); // its id in App Store Connect / the Play Console
let _ = games.submit_score("high_scores", 1_200);
```

Both are fire and forget: they return `Err` at once when there's no service
or the player isn't signed in, and a failure on the way goes to the log.
Game Center: `GKAchievement reportAchievements:` at 100 % with the system's
banner, `GKLeaderboard submitScore:context:player:leaderboardIDs:` (iOS 14,
macOS 11; `GKScore` before). Play Games: `AchievementsClient.unlock`,
`LeaderboardsClient.submitScore`, which the SDK queues while offline. The
system's own achievement and leaderboard screens, incremental achievements,
saved games and friends aren't wrapped.

## What's been verified

Everything compiles on every target (`clippy` for iOS on arm64 and x86_64,
macOS, Android, Linux, Windows and the web). Unit tests cover the store page
URLs, the mapping of both services' error codes, which answers count as a
change, the `App::on_game_player` hook, and cargo-stipple's options (the
manifest's meta-data and string resource, the joint dependency resolution,
the entitlement on simulator and device builds). On the iOS simulator, CI
runs `gameservices` with `GAMESERVICES_SELFTEST=1` (not blocking yet): it
asks for a review and waits for Game Center's first answer, which for this
unregistered game is "not recognized" or a sign-in sheet. Not run: a real
Game Center or Play Games sign-in, an achievement or score reaching a
service, and Google Play's review card, which need store listings and
signed-in testers.
