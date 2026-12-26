use super::*;

#[test]
fn the_first_answer_is_news_then_only_changes_are() {
    let out = GamePlayer::signed_out(None, true);
    assert!(is_change(None, &out));
    assert!(!is_change(Some(&out), &out.clone()));
    let mut cancelled = out.clone();
    cancelled.error = Some(GameServicesError::Cancelled);
    assert!(is_change(Some(&out), &cancelled));
    let alice = GamePlayer::signed_in("A:123", "Alice").team_id("T:9");
    assert!(is_change(Some(&cancelled), &alice));
    // Another name for the same player is news too (the view shows it).
    let renamed = GamePlayer::signed_in("A:123", "Alice B.").team_id("T:9");
    assert!(is_change(Some(&alice), &renamed));
}

#[test]
fn players_are_built_signed_in_or_out() {
    let p = GamePlayer::signed_in("G:1", "Bo").team_id("T:1");
    assert!(p.authenticated);
    assert_eq!((p.id.as_str(), p.team_id.as_str()), ("G:1", "T:1"));
    assert_eq!(p.display_name, "Bo");
    assert!(!p.can_sign_in);
    assert_eq!(p.error, None);
    let p = GamePlayer::signed_out(Some(GameServicesError::Network), true);
    assert!(!p.authenticated && p.can_sign_in);
    assert!(p.id.is_empty() && p.display_name.is_empty());
    assert_eq!(p.error, Some(GameServicesError::Network));
    assert_eq!(GamePlayer::default(), GamePlayer::signed_out(None, false));
}

#[test]
fn game_center_codes() {
    assert_eq!(game_center_error(2, "x"), GameServicesError::Cancelled);
    assert_eq!(game_center_error(4, "x"), GameServicesError::Cancelled);
    assert_eq!(game_center_error(3, "x"), GameServicesError::Network);
    assert_eq!(game_center_error(33, "x"), GameServicesError::Network);
    assert_eq!(game_center_error(6, "x"), GameServicesError::NotSignedIn);
    assert_eq!(
        game_center_error(15, "not recognized"),
        GameServicesError::Unavailable("Game Center: not recognized (15)".into())
    );
    assert!(matches!(
        game_center_error(17, "parental controls"),
        GameServicesError::Unavailable(_)
    ));
    assert_eq!(
        game_center_error(1, "unknown"),
        GameServicesError::Service("Game Center: unknown (1)".into())
    );
}

#[test]
fn play_games_codes() {
    assert_eq!(play_games_error(4, ""), GameServicesError::NotSignedIn);
    assert_eq!(play_games_error(7, ""), GameServicesError::Network);
    assert_eq!(play_games_error(15, ""), GameServicesError::Network);
    assert_eq!(play_games_error(16, ""), GameServicesError::Cancelled);
    let GameServicesError::Unavailable(why) = play_games_error(10, "") else {
        panic!("a developer error is a setup problem");
    };
    assert!(why.contains("SHA-1") && why.ends_with("(10)"), "{why}");
    let GameServicesError::Unavailable(why) = play_games_error(2, "update") else {
        panic!("Google Play services out of date");
    };
    assert!(why.ends_with("(2: update)"), "{why}");
    assert_eq!(
        play_games_error(26_502, "reconnect"),
        GameServicesError::Service("Play Games: 26502 reconnect".into())
    );
    assert_eq!(
        play_games_error(8, ""),
        GameServicesError::Service("Play Games: 8".into())
    );
}

#[test]
fn errors_read_as_sentences() {
    assert_eq!(
        GameServicesError::Unavailable("no game service on this platform".into()).to_string(),
        "no game service: no game service on this platform"
    );
    assert_eq!(
        GameServicesError::NotSignedIn.to_string(),
        "the player isn't signed in"
    );
    assert_eq!(
        GameServicesError::Cancelled.to_string(),
        "sign-in cancelled"
    );
}

#[cfg(not(any(target_os = "ios", target_os = "macos", target_os = "android")))]
#[test]
fn nothing_to_sign_in_to_without_a_service() {
    let games = game_services();
    assert_eq!(games.kind(), GameServicesKind::Unavailable);
    assert!(!games.is_available());
    assert!(matches!(
        games.unlock_achievement("first_win"),
        Err(GameServicesError::Unavailable(_))
    ));
    assert!(matches!(
        games.submit_score("high_scores", 1200),
        Err(GameServicesError::Unavailable(_))
    ));
}
