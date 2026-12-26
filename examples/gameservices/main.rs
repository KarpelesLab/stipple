//! A game's online corner: the player signed in to Game Center or Play Games
//! (`platform::game_services`, `App::on_game_player`), a "Sign in" button
//! while they aren't, an achievement to unlock, a score to submit, and the
//! store's review prompt (`platform::request_review`).
//!
//! On iOS and macOS it's Game Center; on Android, Play Games when the APK has
//! its library (cargo-stipple's `play-games`), and the review prompt is
//! Google Play's In-App Review when the APK has that library
//! (`play-review`), the app's Play Store page otherwise. Elsewhere there's no
//! game service, which it says.
//!
//! A game unrecognized by Game Center (no App Store Connect record, as
//! here) answers "not recognized"; the screen shows the answer either way.
//!
//! **Self-test.** With `GAMESERVICES_SELFTEST` set
//! (`SIMCTL_CHILD_GAMESERVICES_SELFTEST=1` on the iOS simulator), it asks
//! for a review, starts signing in, and waits for the game service's first
//! answer: `gameservices: selftest passed (...)` once it came (signed in
//! or not, and why), `gameservices: selftest FAILED: ...` after 30 seconds
//! without one. It logs to stdout and, on iOS, to `gameservices.log` in the
//! app's tmp directory.

use std::time::{Duration, Instant};
use stipple::platform::{
    GamePlayer, GameServicesKind, ReviewRequest, game_services, request_review,
};
use stipple::prelude::*;

const ACHIEVEMENT: &str = "first_win";
const LEADERBOARD: &str = "high_scores";

#[derive(Default)]
struct State {
    /// The service's last answer, once it came.
    player: Option<GamePlayer>,
    score: i64,
    /// What the last button did.
    status: String,
}

fn log(line: &str) {
    println!("{line}");
    if cfg!(target_os = "ios") {
        use std::io::Write;
        let path = std::env::temp_dir().join("gameservices.log");
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(f, "{line}");
        }
    }
}

fn selftest() -> bool {
    !cfg!(target_arch = "wasm32") && std::env::var_os("GAMESERVICES_SELFTEST").is_some()
}

fn service_name(kind: GameServicesKind) -> &'static str {
    match kind {
        GameServicesKind::GameCenter => "Game Center",
        GameServicesKind::PlayGames => "Play Games",
        _ => "No game service",
    }
}

/// The player in a line.
fn describe(player: Option<&GamePlayer>) -> String {
    match player {
        None => "Signing in…".into(),
        Some(p) if p.authenticated => {
            let name = if p.display_name.is_empty() {
                "a player"
            } else {
                p.display_name.as_str()
            };
            format!("Signed in as {name} ({})", p.id)
        }
        Some(p) => match &p.error {
            Some(e) => format!("Not signed in: {e}"),
            None => "Not signed in".into(),
        },
    }
}

fn review_text(r: ReviewRequest) -> &'static str {
    match r {
        ReviewRequest::Requested => "Review requested (the store decides whether it shows)",
        ReviewRequest::StorePage => "Opened the store page",
        _ => "No store to review in here",
    }
}

fn view(state: &State, cx: &mut Cx<State>) -> Element {
    let games = game_services();
    let signed_in = state.player.as_ref().is_some_and(|p| p.authenticated);
    let mut items = vec![
        heading(cx, service_name(games.kind())),
        label(cx, describe(state.player.as_ref())),
        divider(cx),
    ];
    if state
        .player
        .as_ref()
        .is_some_and(|p| !p.authenticated && p.can_sign_in)
    {
        items.push(button(cx, "Sign in").on_tap(cx, |s| {
            s.status = "Signing in…".into();
            game_services().sign_in();
        }));
    }
    if signed_in {
        items.push(button(cx, "Unlock \"First win\"").on_tap(cx, |s| {
            s.status = match game_services().unlock_achievement(ACHIEVEMENT) {
                Ok(()) => "Achievement sent".into(),
                Err(e) => e.to_string(),
            };
        }));
        items.push(
            button(cx, format!("Submit {} points", state.score + 100)).on_tap(cx, |s| {
                s.score += 100;
                s.status = match game_services().submit_score(LEADERBOARD, s.score) {
                    Ok(()) => format!("Submitted {}", s.score),
                    Err(e) => e.to_string(),
                };
            }),
        );
    }
    items.push(button(cx, "Rate the game").on_tap(cx, |s| {
        s.status = review_text(request_review()).into();
    }));
    items.push(label(cx, state.status.as_str()));
    panel(cx)
        .children(vec![column(items).gap(10.0)])
        .padding(Insets::uniform(16.0))
        .grow(1.0)
}

fn main() {
    let app = App::new(State::default(), view)
        .title("Game services")
        .logical_size(Size::new(420.0, 480.0))
        .on_game_player(|s: &mut State, p| {
            log(&format!(
                "gameservices: player authenticated={} id={:?} name={:?} can_sign_in={} error={:?}",
                p.authenticated, p.id, p.display_name, p.can_sign_in, p.error
            ));
            s.player = Some(p.clone());
        });
    let handle = app.handle();
    if selftest() {
        let review = request_review();
        log(&format!("gameservices: review {review:?}"));
        let started = Instant::now();
        let h = handle.clone();
        handle.every(Duration::from_millis(250), move |s: &mut State| {
            let verdict = match &s.player {
                Some(p) => Some(Ok(describe(Some(p)))),
                None if started.elapsed() > Duration::from_secs(30) => {
                    Some(Err("no answer from the game service in 30 s".to_string()))
                }
                None => None,
            };
            match verdict {
                Some(Ok(why)) => {
                    log(&format!("gameservices: selftest passed ({why})"));
                    h.exit();
                }
                Some(Err(why)) => {
                    log(&format!("gameservices: selftest FAILED: {why}"));
                    h.exit();
                }
                None => {}
            }
        });
    }
    // Apple asks for it as soon as the game can show the sign-in sheet.
    game_services().authenticate();
    app.run();
}
