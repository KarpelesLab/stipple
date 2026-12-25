use super::*;
use std::cell::RefCell;

thread_local! {
    /// What each sync on this thread handed over.
    static APPLIED: RefCell<Vec<(Option<SessionState>, Changed)>> = const { RefCell::new(Vec::new()) };
    /// Whether the platform takes it (`false`: not yet, as Windows without
    /// its window).
    static TAKES: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

pub(super) fn applied(state: Option<&SessionState>, changed: Changed) -> bool {
    APPLIED.with(|a| a.borrow_mut().push((state.cloned(), changed)));
    TAKES.with(|t| t.get())
}

fn take_applied() -> Vec<(Option<SessionState>, Changed)> {
    APPLIED.with(|a| std::mem::take(&mut *a.borrow_mut()))
}

#[test]
fn a_session_is_handed_over_once_per_change() {
    let session = MediaSession::new().unwrap();
    assert!(session_live());
    sync();
    let got = take_applied();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].1, Changed::ALL);
    let state = got[0].0.as_ref().unwrap();
    assert_eq!(state.metadata, MediaMetadata::default());
    assert_eq!(state.playback.state, PlaybackState::Stopped);
    assert!(state.commands.play_pause());
    assert!(!state.commands.has(MediaCommand::Next));

    // Nothing changed: nothing handed over.
    sync();
    assert!(take_applied().is_empty());

    session.set_metadata(MediaMetadata::new("One").artist("Someone"));
    // The same again changes nothing.
    session.set_metadata(MediaMetadata::new("One").artist("Someone"));
    sync();
    let got = take_applied();
    assert_eq!(got.len(), 1);
    assert_eq!(
        got[0].1,
        Changed {
            metadata: true,
            ..Changed::default()
        }
    );
    assert_eq!(got[0].0.as_ref().unwrap().metadata.title, "One");

    session.set_commands(&[
        MediaCommand::Next,
        MediaCommand::SeekForward(Duration::from_secs(30)),
    ]);
    sync();
    let got = take_applied();
    let commands = got[0].0.as_ref().unwrap().commands;
    assert!(commands.has(MediaCommand::Next));
    assert!(!commands.play_pause());
    assert_eq!(
        commands.skip_forward(),
        MediaCommand::SeekForward(Duration::from_secs(30))
    );
    assert_eq!(
        commands.skip_backward(),
        MediaCommand::SeekBackward(DEFAULT_SKIP)
    );

    drop(session);
    assert!(!session_live());
    sync();
    let got = take_applied();
    assert_eq!(got.len(), 1);
    assert!(got[0].0.is_none(), "dropping the session takes it out");
}

#[test]
fn a_position_that_follows_its_course_changes_nothing() {
    use crate::platform::time::test_clock::advance;
    let session = MediaSession::new().unwrap();
    session.set_playback(PlaybackState::Playing, Duration::from_secs(10), 1.0);
    sync();
    take_applied();
    advance(Duration::from_secs(2));
    // Where playing has taken it: no change.
    session.set_playback(PlaybackState::Playing, Duration::from_millis(12_100), 1.0);
    sync();
    assert!(take_applied().is_empty());
    // A seek is one.
    session.set_playback(PlaybackState::Playing, Duration::from_secs(60), 1.0);
    sync();
    let got = take_applied();
    assert_eq!(got.len(), 1);
    assert!(got[0].1.playback);
    // So is a pause where it is.
    session.set_playback(PlaybackState::Paused, Duration::from_secs(60), 1.0);
    sync();
    assert_eq!(take_applied().len(), 1);
}

#[test]
fn playback_moves_along_and_jumps_are_seen() {
    let at = crate::platform::time::now();
    let p = Playback {
        state: PlaybackState::Playing,
        position: Duration::from_secs(5),
        rate: 2.0,
        at: Some(at),
    };
    assert_eq!(
        p.position_at(at + Duration::from_secs(3)),
        Duration::from_secs(11)
    );
    let paused = Playback {
        state: PlaybackState::Paused,
        ..p
    };
    assert_eq!(
        paused.position_at(at + Duration::from_secs(3)),
        Duration::from_secs(5)
    );
    let later = Playback {
        position: Duration::from_millis(11_200),
        at: Some(at + Duration::from_secs(3)),
        ..p
    };
    assert!(!p.jumps_to(&later));
    let seek = Playback {
        position: Duration::from_secs(40),
        ..later
    };
    assert!(p.jumps_to(&seek));
}

#[test]
fn a_new_session_takes_over() {
    let first = MediaSession::new().unwrap();
    let second = MediaSession::new().unwrap();
    // The first one's changes go nowhere, and dropping it ends nothing.
    first.set_metadata(MediaMetadata::new("Old"));
    sync();
    let got = take_applied();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0.as_ref().unwrap().metadata.title, "");
    drop(first);
    assert!(session_live());
    sync();
    assert!(take_applied().is_empty());
    second.set_metadata(MediaMetadata::new("New"));
    sync();
    assert_eq!(take_applied()[0].0.as_ref().unwrap().metadata.title, "New");
}

#[test]
fn what_the_platform_couldnt_take_is_handed_over_again() {
    let session = MediaSession::new().unwrap();
    TAKES.with(|t| t.set(false));
    session.set_metadata(MediaMetadata::new("Waiting"));
    sync();
    assert_eq!(take_applied().len(), 1);
    TAKES.with(|t| t.set(true));
    sync();
    let got = take_applied();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].1, Changed::ALL);
    assert_eq!(got[0].0.as_ref().unwrap().metadata.title, "Waiting");
}

#[test]
fn commands_are_posted_for_the_loop() {
    post(MediaCommand::SeekTo(Duration::from_secs(3)));
    let posted = crate::platform::shell::take_posted();
    assert!(
        posted.contains(&crate::platform::Event::MediaCommand(MediaCommand::SeekTo(
            Duration::from_secs(3)
        )))
    );
}

#[test]
fn metadata_builds() {
    let art = Pixmap::new(crate::geometry::PhysicalSize::new(2, 2));
    let m = MediaMetadata::new("T")
        .artist("A")
        .album("B")
        .artwork(art.clone())
        .duration(Duration::from_secs(1));
    assert_eq!(m.album.as_deref(), Some("B"));
    assert_eq!(m.artwork.as_deref(), Some(&art));
    assert_eq!(m.duration, Some(Duration::from_secs(1)));
}
