//! Game sign-in, achievements and leaderboards: [`game_services`] is the
//! platform's game service, the same shape on both phones.
//!
//! | | How | [`GamePlayer::id`] | [`GamePlayer::team_id`] |
//! |---|---|---|---|
//! | iOS, macOS | Game Center: `GKLocalPlayer`'s `authenticateHandler` (through the Objective-C runtime; GameKit is loaded on first use) | `gamePlayerID` | `teamPlayerID` |
//! | Android | Play Games Services v2 (`com.google.android.gms:play-services-games-v2`) over JNI, when the APK has the library | `Player.getPlayerId` | — |
//! | Windows, Linux, web | — ([`GameServicesKind::Unavailable`]) | | |
//!
//! Signing in is the system's: Game Center hands over its own sign-in sheet,
//! which [`GameServices::authenticate`] presents; Play Games signs the player
//! in by itself at launch when it can, and [`GameServices::sign_in`] shows its
//! sign-in screen for a "Sign in" button. Each answer, and each later change
//! (the player signing out of Game Center in Settings and coming back), goes
//! to [`App::on_game_player`](crate::App::on_game_player) as a
//! [`GamePlayer`]; [`GameServices::player`] reads the latest.
//!
//! See `docs/game-services.md`.

use std::fmt;
use std::sync::Mutex;

use crate::platform::event::Event;

#[cfg(any(target_os = "ios", target_os = "macos"))]
#[allow(unsafe_code)]
pub(crate) mod apple;

/// Which game service a [`GameServices`] talks to.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GameServicesKind {
    /// Apple's Game Center (iOS, macOS).
    GameCenter,
    /// Google Play Games Services v2 (Android, with the library in the APK).
    PlayGames,
    /// None: Windows, Linux, the web, an APK without the Play Games library.
    Unavailable,
}

/// Why the game service couldn't do something, or why the player isn't
/// signed in.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GameServicesError {
    /// There's no game service here, or the app isn't set up for it: a
    /// desktop without Game Center, an APK without the Play Games library,
    /// a game Game Center doesn't recognize (no App Store Connect record, no
    /// entitlement), a Play Games project that doesn't match the app's
    /// package and signing key, Google Play services missing. The text says
    /// which.
    Unavailable(String),
    /// The player isn't signed in (and may sign in with
    /// [`GameServices::sign_in`], or in the system's settings).
    NotSignedIn,
    /// The player closed the sign-in screen, or declined.
    Cancelled,
    /// The service couldn't be reached.
    Network,
    /// Anything else, as the service worded it.
    Service(String),
}

impl fmt::Display for GameServicesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GameServicesError::Unavailable(why) => write!(f, "no game service: {why}"),
            GameServicesError::NotSignedIn => f.write_str("the player isn't signed in"),
            GameServicesError::Cancelled => f.write_str("sign-in cancelled"),
            GameServicesError::Network => f.write_str("the game service couldn't be reached"),
            GameServicesError::Service(msg) => write!(f, "game service error: {msg}"),
        }
    }
}

impl std::error::Error for GameServicesError {}

/// The player as the game service knows them, reported to
/// [`App::on_game_player`](crate::App::on_game_player).
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GamePlayer {
    /// Signed in to the game service.
    pub authenticated: bool,
    /// The player's identifier for this game, stable across devices and
    /// reinstalls: Game Center's `gamePlayerID`, Play Games' player id.
    /// Empty when not signed in. Key a cloud save by it, not by the name.
    pub id: String,
    /// Game Center's `teamPlayerID`: the same player in every game of the
    /// developer's team. Empty on Play Games and when not signed in.
    pub team_id: String,
    /// The name to show: Game Center's `displayName`, Play Games'
    /// `getDisplayName`. Empty when not signed in.
    pub display_name: String,
    /// Whether [`GameServices::sign_in`] can show a sign-in screen now: Game
    /// Center handed one over that hasn't shown yet; Play Games can always
    /// try while the player is signed out.
    pub can_sign_in: bool,
    /// Why the player isn't signed in, when the service said
    /// ([`GameServicesError::Cancelled`] after a closed sign-in screen,
    /// [`GameServicesError::Unavailable`] for a game that isn't set up);
    /// `None` when signed in, or simply signed out.
    pub error: Option<GameServicesError>,
}

impl GamePlayer {
    /// A signed-in player: for tests, and the app's own mock.
    pub fn signed_in(id: impl Into<String>, display_name: impl Into<String>) -> Self {
        Self {
            authenticated: true,
            id: id.into(),
            display_name: display_name.into(),
            ..Self::default()
        }
    }

    /// A signed-out player: why, if the service said, and whether a sign-in
    /// screen can show.
    pub fn signed_out(error: Option<GameServicesError>, can_sign_in: bool) -> Self {
        Self {
            can_sign_in,
            error,
            ..Self::default()
        }
    }

    /// Set the team-wide identifier (Game Center's `teamPlayerID`).
    pub fn team_id(mut self, team_id: impl Into<String>) -> Self {
        self.team_id = team_id.into();
        self
    }
}

/// The platform's game service: sign-in, achievements, leaderboards. Get it
/// with [`game_services`]; it's a cheap handle, callable from the UI thread
/// (the work hops to the thread the service wants).
#[derive(Clone, Copy, Debug)]
pub struct GameServices {
    _private: (),
}

/// The platform's game service: Game Center on iOS and macOS, Play Games
/// Services on Android (when the APK has its library), none
/// ([`GameServicesKind::Unavailable`]) elsewhere.
///
/// ```no_run
/// use stipple::platform::game_services;
/// let games = game_services();
/// if games.is_available() {
///     games.authenticate();
/// }
/// ```
pub fn game_services() -> GameServices {
    GameServices { _private: () }
}

/// The player last reported, and whether the service answered yet.
static PLAYER: Mutex<Option<GamePlayer>> = Mutex::new(None);

/// Whether `next` is news after `last` (the first answer always is).
pub(crate) fn is_change(last: Option<&GamePlayer>, next: &GamePlayer) -> bool {
    last != Some(next)
}

/// The service's answer: keep it, and tell the app if it changed. Safe from
/// any thread.
pub(crate) fn report(player: GamePlayer) {
    let changed = {
        let mut last = PLAYER.lock().unwrap_or_else(|e| e.into_inner());
        let changed = is_change(last.as_ref(), &player);
        *last = Some(player.clone());
        changed
    };
    if changed {
        crate::platform::shell::post(Event::GamePlayer(player));
    }
}

/// The player last reported, if the service answered.
pub(crate) fn last() -> Option<GamePlayer> {
    PLAYER.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

impl GameServices {
    /// Which service this is. On Android, whether the Play Games library is
    /// in the APK (and an activity runs, to ask).
    pub fn kind(&self) -> GameServicesKind {
        os::kind()
    }

    /// Whether there's a game service ([`kind`](Self::kind) isn't
    /// [`GameServicesKind::Unavailable`]). Whether the game is set up for it
    /// (an App Store Connect record, a Play Games project) shows only once
    /// [`authenticate`](Self::authenticate) answers.
    pub fn is_available(&self) -> bool {
        self.kind() != GameServicesKind::Unavailable
    }

    /// Sign the player in, as the platform does at launch: call it once, early
    /// (Apple asks for it as soon as the game can show the sign-in sheet).
    /// The answer, and each later change, goes to
    /// [`App::on_game_player`](crate::App::on_game_player).
    ///
    /// - Game Center: sets `GKLocalPlayer`'s `authenticateHandler`. Signed in
    ///   already, the player is reported at once; otherwise Game Center
    ///   hands over its sign-in sheet, presented over the app as soon as its
    ///   window shows. Calling it again does nothing more.
    /// - Play Games: initializes the SDK and asks whether its automatic
    ///   sign-in worked (`isAuthenticated`). No screen shows; a player who
    ///   isn't signed in may [`sign_in`](Self::sign_in).
    /// - Elsewhere: reports a signed-out player with
    ///   [`GameServicesError::Unavailable`].
    pub fn authenticate(&self) {
        os::authenticate();
    }

    /// Show the sign-in screen, for the game's "Sign in" button: Play Games'
    /// `signIn`; on Game Center, the sign-in sheet it handed over, if it's
    /// waiting ([`GamePlayer::can_sign_in`]; otherwise the player signs in
    /// in Settings, and the next [`authenticate`](Self::authenticate)
    /// answer reports it). Starts [`authenticate`](Self::authenticate) if
    /// it hasn't run. The outcome goes to
    /// [`App::on_game_player`](crate::App::on_game_player).
    pub fn sign_in(&self) {
        os::sign_in();
    }

    /// The player as last reported (signed out, with no error, before the
    /// service first answers).
    pub fn player(&self) -> GamePlayer {
        last().unwrap_or_default()
    }

    /// Unlock achievement `id` (as set up in App Store Connect or the Play
    /// Console), showing the system's banner. Fire and forget: an error
    /// from the service goes to the log. `Err` at once when there's no
    /// service or the player isn't signed in.
    pub fn unlock_achievement(&self, id: &str) -> Result<(), GameServicesError> {
        self.signed_in()?;
        os::unlock_achievement(id);
        Ok(())
    }

    /// Submit `score` to leaderboard `leaderboard` (its id in App Store
    /// Connect or the Play Console). Fire and forget, as
    /// [`unlock_achievement`](Self::unlock_achievement).
    pub fn submit_score(&self, leaderboard: &str, score: i64) -> Result<(), GameServicesError> {
        self.signed_in()?;
        os::submit_score(leaderboard, score);
        Ok(())
    }

    /// `Ok` when there's a service and the player is signed in.
    fn signed_in(&self) -> Result<(), GameServicesError> {
        if !self.is_available() {
            return Err(os::unavailable());
        }
        if !self.player().authenticated {
            return Err(GameServicesError::NotSignedIn);
        }
        Ok(())
    }
}

// ---- The services' own codes -------------------------------------------------

/// The error for a Game Center (`GKErrorDomain`) error `code`, described by
/// `description` (the `NSError`'s `localizedDescription`).
#[cfg_attr(
    not(any(target_os = "ios", target_os = "macos", test)),
    allow(dead_code)
)]
pub(crate) fn game_center_error(code: isize, description: &str) -> GameServicesError {
    match code {
        // GKErrorCancelled, GKErrorUserDenied.
        2 | 4 => GameServicesError::Cancelled,
        // GKErrorCommunicationsFailure, GKErrorConnectionTimeout.
        3 | 33 => GameServicesError::Network,
        // GKErrorNotAuthenticated.
        6 => GameServicesError::NotSignedIn,
        // GKErrorGameUnrecognized, GKErrorNotSupported,
        // GKErrorParentalControlsBlocked, GKErrorApiNotAvailable,
        // GKErrorNotAuthorized, GKErrorAPIObsolete.
        15 | 16 | 17 | 31 | 32 | 34 => {
            GameServicesError::Unavailable(format!("Game Center: {description} ({code})"))
        }
        _ => GameServicesError::Service(format!("Game Center: {description} ({code})")),
    }
}

/// The error for a Google Play services status `code` (`ApiException`'s
/// `getStatusCode`, from `CommonStatusCodes` and the games' own), described
/// by `message`.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
pub(crate) fn play_games_error(code: i32, message: &str) -> GameServicesError {
    let why = |what: &str| {
        GameServicesError::Unavailable(if message.is_empty() {
            format!("{what} ({code})")
        } else {
            format!("{what} ({code}: {message})")
        })
    };
    match code {
        // SERVICE_MISSING, SERVICE_VERSION_UPDATE_REQUIRED, SERVICE_DISABLED,
        // SERVICE_INVALID.
        1 | 2 | 3 | 9 => why("Google Play services are missing, disabled or out of date"),
        // SIGN_IN_REQUIRED.
        4 => GameServicesError::NotSignedIn,
        // NETWORK_ERROR, TIMEOUT, RECONNECTION_TIMED_OUT(_DURING_UPDATE).
        7 | 15 | 21 | 22 => GameServicesError::Network,
        // DEVELOPER_ERROR: the Play Games project doesn't match the app.
        10 => why(
            "Play Games isn't set up for this app: check its app id and the \
             signing certificate's SHA-1 in the Play Console",
        ),
        // CANCELED.
        16 => GameServicesError::Cancelled,
        // API_NOT_CONNECTED.
        17 => why("the Play Games API isn't available on this device"),
        _ if message.is_empty() => GameServicesError::Service(format!("Play Games: {code}")),
        _ => GameServicesError::Service(format!("Play Games: {code} {message}")),
    }
}

// ---- Per-platform dispatch -------------------------------------------------

#[cfg(any(target_os = "ios", target_os = "macos"))]
mod os {
    pub(super) use super::apple::{
        authenticate, kind, sign_in, submit_score, unavailable, unlock_achievement,
    };
}

#[cfg(target_os = "android")]
mod os {
    pub(super) use crate::platform::backend::android::play_games::{
        authenticate, kind, sign_in, submit_score, unavailable, unlock_achievement,
    };
}

#[cfg(not(any(target_os = "ios", target_os = "macos", target_os = "android")))]
mod os {
    use super::*;

    pub(super) fn kind() -> GameServicesKind {
        GameServicesKind::Unavailable
    }

    pub(super) fn unavailable() -> GameServicesError {
        GameServicesError::Unavailable(if cfg!(target_arch = "wasm32") {
            "no game service on the web".into()
        } else {
            "no game service on this platform".into()
        })
    }

    pub(super) fn authenticate() {
        report(GamePlayer::signed_out(Some(unavailable()), false));
    }

    pub(super) fn sign_in() {
        authenticate();
    }

    pub(super) fn unlock_achievement(_id: &str) {}

    pub(super) fn submit_score(_leaderboard: &str, _score: i64) {}
}

#[cfg(test)]
mod tests;
