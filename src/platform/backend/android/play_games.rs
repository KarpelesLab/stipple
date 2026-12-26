//! Play Games Services v2 (`com.google.android.gms:play-services-games-v2`)
//! over JNI, for [`platform::game_services`](crate::platform::game_services).
//!
//! Like In-App Review ([`play`](super::play)), the library must be in the
//! APK, and is called by name through the app's class loader; its `Task`s
//! are heard through [`play::listen`]. Once per process
//! `PlayGamesSdk.initialize(context)`; then
//! `PlayGames.getGamesSignInClient(activity)`: `isAuthenticated()` for
//! [`authenticate`] (the SDK's automatic sign-in at launch, no screen),
//! `signIn()` for [`sign_in`] (its sign-in screen). Signed in, the player
//! comes from `PlayGames.getPlayersClient(activity).getCurrentPlayer()`.
//! Achievements are `getAchievementsClient(activity).unlock(id)`, scores
//! `getLeaderboardsClient(activity).submitScore(id, score)`, both fire and
//! forget (the SDK queues them while offline).
//!
//! The app's manifest needs the game's id as
//! `com.google.android.gms.games.APP_ID` meta-data (cargo-stipple's
//! `play-games-app-id` writes it); without it, or with a project that
//! doesn't match the app's package and signing key, sign-in fails with
//! `DEVELOPER_ERROR`, reported as [`GameServicesError::Unavailable`].

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use super::jni::{JObject, JValue, Jni};
use super::play::{self, Tasks};
use super::{log, run_on_main};
use crate::platform::games::{
    GamePlayer, GameServicesError, GameServicesKind, play_games_error, report,
};

const SDK: &str = "com.google.android.gms.games.PlayGamesSdk";
const GAMES: &str = "com.google.android.gms.games.PlayGames";

/// Whether the library is in the APK: 0 not known yet (no activity to ask
/// with), 1 yes, 2 no.
static PRESENT: AtomicU8 = AtomicU8::new(0);

/// `PlayGamesSdk.initialize` ran.
static INITIALIZED: AtomicBool = AtomicBool::new(false);

pub(crate) fn kind() -> GameServicesKind {
    let known = match PRESENT.load(Ordering::Acquire) {
        0 => match play::has_class(SDK) {
            Some(has) => {
                PRESENT.store(if has { 1 } else { 2 }, Ordering::Release);
                has
            }
            None => false,
        },
        n => n == 1,
    };
    if known {
        GameServicesKind::PlayGames
    } else {
        GameServicesKind::Unavailable
    }
}

pub(crate) fn unavailable() -> GameServicesError {
    GameServicesError::Unavailable(
        "the Play Games Services library isn't in the APK \
         (com.google.android.gms:play-services-games-v2; see docs/game-services.md)"
            .into(),
    )
}

pub(crate) fn authenticate() {
    ask(false);
}

pub(crate) fn sign_in() {
    ask(true);
}

/// `isAuthenticated()`, or `signIn()` when `interactive`, on the main thread.
fn ask(interactive: bool) {
    if kind() != GameServicesKind::PlayGames {
        report(GamePlayer::signed_out(Some(unavailable()), false));
        return;
    }
    let queued = run_on_main(move |jni, activity| {
        if check(jni, activity, interactive).is_none() {
            jni.failed("Play Games sign-in");
            report(GamePlayer::signed_out(
                Some(GameServicesError::Service(
                    "Play Games' sign-in didn't start".into(),
                )),
                true,
            ));
        }
    });
    if !queued {
        report(GamePlayer::signed_out(
            Some(GameServicesError::Unavailable(
                "the app has no activity".into(),
            )),
            false,
        ));
    }
}

/// `PlayGamesSdk.initialize(application context)`, once.
fn init(jni: &Jni, activity: JObject) -> Option<()> {
    if INITIALIZED.load(Ordering::Acquire) {
        return Some(());
    }
    let sdk = play::load(jni, activity, SDK)?;
    let context = jni.call_object(
        activity,
        c"getApplicationContext",
        c"()Landroid/content/Context;",
        &[],
    )?;
    play::call_static_void_on(
        jni,
        sdk,
        c"initialize",
        c"(Landroid/content/Context;)V",
        &[JValue { l: context }],
    )?;
    INITIALIZED.store(true, Ordering::Release);
    log("stipple: Play Games: initialized");
    Some(())
}

/// `PlayGames.<getter>(activity)`: a client, of JNI type `client`
/// (`Lcom/google/android/gms/games/GamesSignInClient;`).
fn client(jni: &Jni, activity: JObject, getter: &std::ffi::CStr, client: &str) -> Option<JObject> {
    init(jni, activity)?;
    let games = play::load(jni, activity, GAMES)?;
    let sig = std::ffi::CString::new(format!("(Landroid/app/Activity;){client}")).ok()?;
    jni.call_static_object_on(games, getter, &sig, &[JValue { l: activity }])
}

fn check(jni: &Jni, activity: JObject, interactive: bool) -> Option<()> {
    let sign_in = client(
        jni,
        activity,
        c"getGamesSignInClient",
        "Lcom/google/android/gms/games/GamesSignInClient;",
    )?;
    let method = if interactive {
        c"signIn"
    } else {
        c"isAuthenticated"
    };
    let task = jni.call_object(
        sign_in,
        method,
        c"()Lcom/google/android/gms/tasks/Task;",
        &[],
    )?;
    play::listen(jni, activity, task, Tasks::Gms, move |jni, outcome| {
        match outcome {
            Ok(result) => {
                let yes = !result.is_null()
                    && jni
                        .call_bool(result, c"isAuthenticated", c"()Z", &[])
                        .unwrap_or(false);
                if yes {
                    // With the activity, which a listener call doesn't have.
                    let queued = run_on_main(|jni, activity| {
                        if current_player(jni, activity).is_none() {
                            jni.failed("getCurrentPlayer");
                            report(GamePlayer::signed_in("", ""));
                        }
                    });
                    if !queued {
                        report(GamePlayer::signed_in("", ""));
                    }
                } else {
                    // A sign-in screen closed without signing in.
                    let why = interactive.then_some(GameServicesError::Cancelled);
                    report(GamePlayer::signed_out(why, true));
                }
            }
            Err(f) => {
                log(&format!(
                    "stipple: Play Games: sign-in failed: {:?} {}",
                    f.code, f.message
                ));
                let error = play_games_error(f.code.unwrap_or(8), &f.message);
                let retry = !matches!(error, GameServicesError::Unavailable(_));
                report(GamePlayer::signed_out(Some(error), retry));
            }
        }
    })
}

/// The signed-in player: `getCurrentPlayer()`'s id and name.
fn current_player(jni: &Jni, activity: JObject) -> Option<()> {
    let players = client(
        jni,
        activity,
        c"getPlayersClient",
        "Lcom/google/android/gms/games/PlayersClient;",
    )?;
    let task = jni.call_object(
        players,
        c"getCurrentPlayer",
        c"()Lcom/google/android/gms/tasks/Task;",
        &[],
    )?;
    play::listen(jni, activity, task, Tasks::Gms, |jni, outcome| {
        let text = |obj: JObject, getter: &std::ffi::CStr| {
            jni.call_object(obj, getter, c"()Ljava/lang/String;", &[])
                .and_then(|s| jni.to_rust16(s))
                .unwrap_or_default()
        };
        match outcome {
            Ok(player) if !player.is_null() => {
                let p = GamePlayer::signed_in(
                    text(player, c"getPlayerId"),
                    text(player, c"getDisplayName"),
                );
                log("stipple: Play Games: signed in");
                report(p);
            }
            Ok(_) => report(GamePlayer::signed_in("", "")),
            Err(f) => {
                // Signed in, but who isn't known.
                let mut p = GamePlayer::signed_in("", "");
                p.error = Some(play_games_error(f.code.unwrap_or(8), &f.message));
                report(p);
            }
        }
    })
}

pub(crate) fn unlock_achievement(id: &str) {
    let id = id.to_string();
    run_on_main(move |jni, activity| {
        let done = client(
            jni,
            activity,
            c"getAchievementsClient",
            "Lcom/google/android/gms/games/AchievementsClient;",
        )
        .and_then(|achievements| {
            let jid = jni.string(&id)?;
            jni.call_void(
                achievements,
                c"unlock",
                c"(Ljava/lang/String;)V",
                &[JValue { l: jid }],
            )
        });
        if done.is_none() {
            jni.failed("unlock");
            log(&format!("stipple: Play Games: unlocking {id:?} failed"));
        }
    });
}

pub(crate) fn submit_score(leaderboard: &str, score: i64) {
    let board = leaderboard.to_string();
    run_on_main(move |jni, activity| {
        let done = client(
            jni,
            activity,
            c"getLeaderboardsClient",
            "Lcom/google/android/gms/games/LeaderboardsClient;",
        )
        .and_then(|leaderboards| {
            let jid = jni.string(&board)?;
            jni.call_void(
                leaderboards,
                c"submitScore",
                c"(Ljava/lang/String;J)V",
                &[JValue { l: jid }, JValue { j: score }],
            )
        });
        if done.is_none() {
            jni.failed("submitScore");
            log(&format!(
                "stipple: Play Games: submitting to {board:?} failed"
            ));
        }
    });
}
