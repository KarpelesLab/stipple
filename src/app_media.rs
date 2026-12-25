//! The system's media controls in the [`App`]: [`App::on_media_command`].
//! See `docs/media-session.md`.

use crate::App;
use crate::platform::MediaCommand;

/// Hears media commands (see [`App::on_media_command`]).
pub(crate) type MediaFn<S> = Box<dyn FnMut(&mut S, MediaCommand)>;

impl<S: 'static> App<S> {
    /// Call `hook` with each [`MediaCommand`] for the app's
    /// [`MediaSession`](crate::platform::MediaSession): play, pause, skip
    /// and seek, from the system's media controls, the keyboard's media keys
    /// or a headset, whether or not the app's window has the focus. The
    /// views are built again after each.
    ///
    /// The commands come only while the app has a session; without one, a
    /// focused window gets the media keys as keys
    /// ([`KeyCode::MediaPlayPause`](crate::platform::KeyCode::MediaPlayPause)
    /// and the others). Tell the session what changed after acting on one
    /// (a new title, the new position), as the controls show what it says,
    /// not what they asked for. See `docs/media-session.md`.
    ///
    /// ```no_run
    /// # use stipple::prelude::*;
    /// use stipple::platform::{MediaCommand, MediaMetadata, MediaSession, PlaybackState};
    ///
    /// struct Player {
    ///     session: Option<MediaSession>,
    ///     playing: bool,
    ///     at: Duration,
    ///     track: usize,
    /// }
    ///
    /// impl Player {
    ///     /// Tell the controls where the player is.
    ///     fn show(&self) {
    ///         if let Some(session) = &self.session {
    ///             let state = if self.playing { PlaybackState::Playing } else { PlaybackState::Paused };
    ///             session.set_playback(state, self.at, 1.0);
    ///         }
    ///     }
    /// }
    /// # fn view(_: &Player, _: &mut Cx<Player>) -> Element { spacer() }
    ///
    /// let session = MediaSession::new().ok();
    /// if let Some(session) = &session {
    ///     session.set_metadata(MediaMetadata::new("Track 1").artist("The Band"));
    ///     session.set_commands(&[MediaCommand::Toggle, MediaCommand::Next, MediaCommand::Previous]);
    /// }
    /// let player = Player { session, playing: false, at: Duration::ZERO, track: 0 };
    /// App::new(player, view)
    ///     .on_media_command(|p, command| {
    ///         match command {
    ///             MediaCommand::Play => p.playing = true,
    ///             MediaCommand::Pause | MediaCommand::Stop => p.playing = false,
    ///             MediaCommand::Toggle => p.playing = !p.playing,
    ///             MediaCommand::Next => p.track += 1,
    ///             MediaCommand::Previous => p.track = p.track.saturating_sub(1),
    ///             MediaCommand::SeekTo(at) => p.at = at,
    ///             MediaCommand::SeekForward(by) => p.at += by,
    ///             MediaCommand::SeekBackward(by) => p.at = p.at.saturating_sub(by),
    ///             _ => {}
    ///         }
    ///         p.show();
    ///     })
    ///     .run();
    /// ```
    pub fn on_media_command(mut self, hook: impl FnMut(&mut S, MediaCommand) + 'static) -> Self {
        self.media = Some(Box::new(hook));
        self
    }

    /// Deliver `command` as the system's media controls do (for tests, which
    /// have no system to press them): the hook hears it and the views are
    /// built again. Returns whether a hook heard it.
    pub fn media_command(&mut self, command: MediaCommand) -> bool {
        let Some(hook) = self.media.as_mut() else {
            return false;
        };
        hook(&mut self.state, command);
        for pane in &mut self.panes {
            pane.dirty = true;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use crate::platform::MediaCommand;
    use crate::prelude::*;

    #[derive(Default)]
    struct State {
        heard: Vec<MediaCommand>,
    }

    fn view(_: &State, _: &mut Cx<State>) -> Element {
        spacer()
    }

    #[test]
    fn the_hook_hears_each_command() {
        let mut app = App::new(State::default(), view).on_media_command(|s, c| s.heard.push(c));
        for pane in &mut app.panes {
            pane.dirty = false;
        }
        assert!(app.media_command(MediaCommand::Toggle));
        assert!(app.media_command(MediaCommand::SeekTo(Duration::from_secs(4))));
        assert_eq!(
            app.state.heard,
            [
                MediaCommand::Toggle,
                MediaCommand::SeekTo(Duration::from_secs(4))
            ]
        );
        assert!(app.panes.iter().all(|p| p.dirty));
    }

    #[test]
    fn without_a_hook_nothing_hears() {
        let mut app = App::new(State::default(), view);
        assert!(!app.media_command(MediaCommand::Next));
        assert!(app.state.heard.is_empty());
    }
}
