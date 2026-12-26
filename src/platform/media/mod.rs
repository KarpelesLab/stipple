//! The system's media controls: what the app is playing, shown where the
//! system shows it (a panel's media widget, the lock screen, Control Center,
//! the volume flyout, the notification shade, the browser's media hub), and
//! the play, pause, skip and seek commands from there, from the keyboard's
//! media keys and from a headset's buttons.
//!
//! A [`MediaSession`] says what plays: [`set_metadata`](MediaSession::set_metadata)
//! (title, artist, album, artwork, duration), [`set_playback`](MediaSession::set_playback)
//! (playing, paused or stopped, the position and the rate) and
//! [`set_commands`](MediaSession::set_commands) (which buttons the controls
//! offer). The commands come back as [`MediaCommand`]s, to
//! [`App::on_media_command`](crate::App::on_media_command) (or as
//! [`Event::MediaCommand`](crate::platform::Event::MediaCommand)), whether or
//! not the app's window has the focus. Dropping the session takes the app out
//! of the controls.
//!
//! The app says what plays: nothing here plays anything, or watches
//! [`audio`](crate::audio) or [`video`](crate::video).
//!
//! | platform | through |
//! |---|---|
//! | Linux | MPRIS: `org.mpris.MediaPlayer2.<app>` on the session bus, the artwork as a file under the app's runtime directory |
//! | Windows | `SystemMediaTransportControls`, for the app's main window |
//! | macOS, iOS | `MPNowPlayingInfoCenter` and `MPRemoteCommandCenter` |
//! | Android | `android.media.session.MediaSession`, its `MediaStyle` notification, and a `mediaPlayback` foreground service while it plays where the manifest declares one |
//! | Web | the Media Session API (`navigator.mediaSession`) |
//!
//! Changes are handed to the system between events, on the UI thread, so a
//! session can be changed from any thread, and before the app runs. See
//! `docs/media-session.md`.

use crate::platform::PlatformError;
use crate::platform::time::Instant;
use crate::render::Pixmap;
use std::sync::Arc;
use std::time::Duration;

#[cfg(any(target_os = "linux", target_os = "fullrust"))]
#[cfg_attr(test, allow(dead_code))]
#[allow(unsafe_code)]
mod mpris;

#[cfg(all(target_os = "windows", not(test)))]
#[allow(unsafe_code)]
mod windows;

#[cfg(all(any(target_os = "macos", target_os = "ios"), not(test)))]
#[allow(unsafe_code)]
mod apple;

#[cfg(target_arch = "wasm32")]
#[cfg_attr(test, allow(dead_code))]
#[allow(unsafe_code)]
pub(crate) mod web;

#[cfg(test)]
mod tests;

/// A command from the system's media controls, a media key or a headset:
/// what [`App::on_media_command`](crate::App::on_media_command) hears, and,
/// in [`MediaSession::set_commands`], what the controls offer.
///
/// A command the app didn't offer may still come (a headset's one button
/// toggles whatever the app says): ignore what makes no sense.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MediaCommand {
    /// Start or resume playing.
    Play,
    /// Pause.
    Pause,
    /// Play if paused, pause if playing: the Play/Pause key, a headset's
    /// button.
    Toggle,
    /// Stop.
    Stop,
    /// Go to the next track (or chapter, or episode).
    Next,
    /// Go to the previous track, or back to the start of this one.
    Previous,
    /// Go to this position from the start (a scrubber dragged in the
    /// controls). In [`set_commands`](MediaSession::set_commands) the
    /// position doesn't matter.
    SeekTo(Duration),
    /// Skip forward by this much. In [`set_commands`](MediaSession::set_commands),
    /// the skip the controls offer (where they say how far, as Apple's
    /// show "10"); a command from a control that doesn't say comes with
    /// that skip.
    SeekForward(Duration),
    /// Skip back by this much (see [`SeekForward`](Self::SeekForward)).
    SeekBackward(Duration),
}

impl MediaCommand {
    /// The command's kind, as a bit in a [`Commands`] set.
    fn bit(self) -> u16 {
        1 << match self {
            MediaCommand::Play => 0,
            MediaCommand::Pause => 1,
            MediaCommand::Toggle => 2,
            MediaCommand::Stop => 3,
            MediaCommand::Next => 4,
            MediaCommand::Previous => 5,
            MediaCommand::SeekTo(_) => 6,
            MediaCommand::SeekForward(_) => 7,
            MediaCommand::SeekBackward(_) => 8,
        }
    }
}

/// Whether something plays, as the controls show it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PlaybackState {
    /// Playing: the controls show Pause, and move the position along.
    Playing,
    /// Paused at the position: the controls show Play.
    Paused,
    /// Nothing playing (no position).
    #[default]
    Stopped,
}

/// What plays, as the controls show it: a title, an artist (or a channel,
/// a show), an album, artwork and a duration.
///
/// ```
/// use stipple::platform::MediaMetadata;
/// use std::time::Duration;
/// let track = MediaMetadata::new("Blue in Green")
///     .artist("Miles Davis")
///     .album("Kind of Blue")
///     .duration(Duration::from_secs(337));
/// assert_eq!(track.title, "Blue in Green");
/// assert_eq!(track.artist.as_deref(), Some("Miles Davis"));
/// assert!(track.artwork.is_none());
/// ```
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct MediaMetadata {
    /// The title: a track's, an episode's, a video's.
    pub title: String,
    /// Who it's by: an artist, a channel, a show.
    pub artist: Option<String>,
    /// The album (or the season, the playlist).
    pub album: Option<String>,
    /// The cover, a few hundred pixels square at most (larger ones are
    /// scaled down where the platform asks for it).
    pub artwork: Option<Arc<Pixmap>>,
    /// How long it lasts; `None` for a live stream, which the controls
    /// show without a timeline.
    pub duration: Option<Duration>,
}

impl MediaMetadata {
    /// Metadata titled `title`, with nothing else.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    /// Set the artist (or the channel, the show).
    pub fn artist(mut self, artist: impl Into<String>) -> Self {
        self.artist = Some(artist.into());
        self
    }

    /// Set the album (or the season, the playlist).
    pub fn album(mut self, album: impl Into<String>) -> Self {
        self.album = Some(album.into());
        self
    }

    /// Set the artwork: a [`Pixmap`], or an `Arc` of one to share it.
    pub fn artwork(mut self, artwork: impl Into<Arc<Pixmap>>) -> Self {
        self.artwork = Some(artwork.into());
        self
    }

    /// Set the duration.
    pub fn duration(mut self, duration: Duration) -> Self {
        self.duration = Some(duration);
        self
    }
}

/// The app's entry in the system's media controls, for as long as it lives:
/// dropping it takes the app out of them.
///
/// ```no_run
/// use stipple::platform::{MediaCommand, MediaMetadata, MediaSession, PlaybackState};
/// use std::time::Duration;
///
/// let session = MediaSession::new()?;
/// session.set_metadata(
///     MediaMetadata::new("Episode 12")
///         .artist("The Podcast")
///         .duration(Duration::from_secs(1800)),
/// );
/// session.set_commands(&[
///     MediaCommand::Toggle,
///     MediaCommand::Next,
///     MediaCommand::SeekTo(Duration::ZERO),
///     MediaCommand::SeekForward(Duration::from_secs(30)),
/// ]);
/// session.set_playback(PlaybackState::Playing, Duration::from_secs(95), 1.0);
/// # Ok::<(), stipple::platform::PlatformError>(())
/// ```
///
/// The commands come to [`App::on_media_command`](crate::App::on_media_command).
/// An app has one session: a new one takes over from the one before (whose
/// changes then go nowhere). A session can be changed from any thread, and
/// before the app runs: the changes reach the system between events, on the
/// UI thread. See `docs/media-session.md`.
#[derive(Debug)]
pub struct MediaSession {
    id: u64,
}

impl MediaSession {
    /// Put the app in the system's media controls, with no title yet,
    /// stopped, offering Play, Pause and Toggle.
    ///
    /// Fails where the platform has no media controls (a target with no
    /// backend). Where the system turns out to be unreachable (no session
    /// bus), the session still works, showing nowhere.
    pub fn new() -> Result<MediaSession, PlatformError> {
        if !SUPPORTED {
            return Err(PlatformError::NoBackend("media controls"));
        }
        let id = with_global(|g| {
            g.next_id += 1;
            let id = g.next_id;
            g.live = Some(Live {
                id,
                state: SessionState::default(),
            });
            g.changed = Changed::ALL;
            id
        });
        crate::platform::wake::wake();
        Ok(MediaSession { id })
    }

    /// Show what plays. The artwork, if any, is handed to the system once
    /// per change (encoded, copied or written to a file), not on every call
    /// with the same metadata.
    pub fn set_metadata(&self, metadata: MediaMetadata) {
        self.change(|s, c| {
            if s.metadata != metadata {
                s.metadata = metadata;
                c.metadata = true;
            }
        });
    }

    /// Say whether something plays, at what position (from the start, as of
    /// now) and at what rate (1.0 normal speed; ignored unless playing).
    ///
    /// Call it when playback starts, pauses, stops or seeks, or the rate
    /// changes: while playing, the controls move the position along on their
    /// own. A position that only follows that course changes nothing.
    pub fn set_playback(&self, state: PlaybackState, position: Duration, rate: f64) {
        let rate = if rate.is_finite() && rate > 0.0 {
            rate
        } else {
            1.0
        };
        let now = crate::platform::time::now();
        self.change(|s, c| {
            let new = Playback {
                state,
                position,
                rate,
                at: Some(now),
            };
            if !s.playback.same_course(&new, now) {
                c.playback = true;
            }
            s.playback = new;
        });
    }

    /// Say which commands the controls offer, the others greyed out or
    /// hidden: Play, Pause and [`Toggle`](MediaCommand::Toggle) (any of the
    /// three offers both), [`Stop`](MediaCommand::Stop),
    /// [`Next`](MediaCommand::Next), [`Previous`](MediaCommand::Previous),
    /// seeking to a position ([`SeekTo`](MediaCommand::SeekTo), whatever its
    /// value) and skipping ([`SeekForward`](MediaCommand::SeekForward),
    /// [`SeekBackward`](MediaCommand::SeekBackward), by their values).
    pub fn set_commands(&self, commands: &[MediaCommand]) {
        let set = Commands::of(commands);
        self.change(|s, c| {
            if s.commands != set {
                s.commands = set;
                c.commands = true;
            }
        });
    }

    /// Apply `f` to the session's state, if it's still the app's, and wake
    /// the loop to hand what changed to the system.
    fn change(&self, f: impl FnOnce(&mut SessionState, &mut Changed)) {
        let changed = with_global(|g| {
            let Some(live) = g.live.as_mut().filter(|l| l.id == self.id) else {
                return false;
            };
            let mut c = Changed::default();
            f(&mut live.state, &mut c);
            g.changed = g.changed.merge(c);
            c.any()
        });
        if changed {
            crate::platform::wake::wake();
        }
    }
}

impl Drop for MediaSession {
    fn drop(&mut self) {
        let ended = with_global(|g| {
            if g.live.as_ref().is_some_and(|l| l.id == self.id) {
                g.live = None;
                g.changed = Changed::ALL;
                true
            } else {
                false
            }
        });
        if ended {
            crate::platform::wake::wake();
        }
    }
}

// ---- The session's state -----------------------------------------------------

/// What a session says, as handed to the platform.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SessionState {
    pub(crate) metadata: MediaMetadata,
    pub(crate) playback: Playback,
    pub(crate) commands: Commands,
}

/// Playing or not, where, at what rate, as of when.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Playback {
    pub(crate) state: PlaybackState,
    pub(crate) position: Duration,
    pub(crate) rate: f64,
    /// When `position` was true (`None`: never set).
    pub(crate) at: Option<Instant>,
}

impl Playback {
    /// The position at `now`: moved along at the rate while playing.
    pub(crate) fn position_at(&self, now: Instant) -> Duration {
        match (self.state, self.at) {
            (PlaybackState::Playing, Some(at)) => {
                let elapsed = now.saturating_duration_since(at).as_secs_f64() * self.rate;
                self.position + Duration::from_secs_f64(elapsed.max(0.0))
            }
            _ => self.position,
        }
    }

    /// Whether `new` (taken at `now`) only continues this: the same state
    /// and rate, and a position within a quarter second of where this one
    /// has got to.
    fn same_course(&self, new: &Playback, now: Instant) -> bool {
        if self.at.is_none() || self.state != new.state || self.rate != new.rate {
            return false;
        }
        let here = self.position_at(now).as_secs_f64();
        (here - new.position.as_secs_f64()).abs() < 0.25
    }

    /// Whether `new` jumps away from where this one has got to by more than
    /// a second (a seek), rather than going on.
    #[cfg_attr(
        not(any(target_os = "linux", target_os = "fullrust", test)),
        allow(dead_code)
    )]
    pub(crate) fn jumps_to(&self, new: &Playback) -> bool {
        let Some(at) = new.at else {
            return false;
        };
        let here = self.position_at(at).as_secs_f64();
        (here - new.position.as_secs_f64()).abs() > 1.0
    }
}

/// The commands the controls offer, and the skips they offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Commands {
    bits: u16,
    pub(crate) forward: Duration,
    pub(crate) backward: Duration,
}

/// The skip offered when the app gives none.
const DEFAULT_SKIP: Duration = Duration::from_secs(10);

impl Default for Commands {
    /// Play, Pause and Toggle.
    fn default() -> Self {
        Commands::of(&[
            MediaCommand::Play,
            MediaCommand::Pause,
            MediaCommand::Toggle,
        ])
    }
}

impl Commands {
    pub(crate) fn of(commands: &[MediaCommand]) -> Commands {
        let mut set = Commands {
            bits: 0,
            forward: DEFAULT_SKIP,
            backward: DEFAULT_SKIP,
        };
        for &c in commands {
            set.bits |= c.bit();
            match c {
                MediaCommand::SeekForward(by) if !by.is_zero() => set.forward = by,
                MediaCommand::SeekBackward(by) if !by.is_zero() => set.backward = by,
                _ => {}
            }
        }
        set
    }

    /// Whether `command`'s kind is offered (whatever its value).
    pub(crate) fn has(&self, command: MediaCommand) -> bool {
        self.bits & command.bit() != 0
    }

    /// Whether play and pause are offered: any of Play, Pause and Toggle.
    pub(crate) fn play_pause(&self) -> bool {
        self.has(MediaCommand::Play)
            || self.has(MediaCommand::Pause)
            || self.has(MediaCommand::Toggle)
    }

    /// A skip forward by the offered amount.
    pub(crate) fn skip_forward(&self) -> MediaCommand {
        MediaCommand::SeekForward(self.forward)
    }

    /// A skip back by the offered amount.
    pub(crate) fn skip_backward(&self) -> MediaCommand {
        MediaCommand::SeekBackward(self.backward)
    }
}

/// What changed since the platform was last told.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Changed {
    pub(crate) metadata: bool,
    pub(crate) playback: bool,
    pub(crate) commands: bool,
}

impl Changed {
    pub(crate) const ALL: Changed = Changed {
        metadata: true,
        playback: true,
        commands: true,
    };

    pub(crate) fn any(self) -> bool {
        self.metadata || self.playback || self.commands
    }

    fn merge(self, other: Changed) -> Changed {
        Changed {
            metadata: self.metadata || other.metadata,
            playback: self.playback || other.playback,
            commands: self.commands || other.commands,
        }
    }
}

/// The live session.
struct Live {
    id: u64,
    state: SessionState,
}

#[derive(Default)]
struct Global {
    live: Option<Live>,
    next_id: u64,
    /// What changed since [`sync`] last handed the session over; anything
    /// at all once the session started or ended.
    changed: Changed,
}

#[cfg(not(test))]
static GLOBAL: std::sync::Mutex<Global> = std::sync::Mutex::new(Global {
    live: None,
    next_id: 0,
    changed: Changed {
        metadata: false,
        playback: false,
        commands: false,
    },
});

#[cfg(test)]
thread_local! {
    /// One per thread in the crate's tests, which run side by side.
    static GLOBAL: std::cell::RefCell<Global> = std::cell::RefCell::new(Global::default());
}

fn with_global<R>(f: impl FnOnce(&mut Global) -> R) -> R {
    #[cfg(not(test))]
    {
        f(&mut GLOBAL.lock().unwrap_or_else(|e| e.into_inner()))
    }
    #[cfg(test)]
    {
        GLOBAL.with(|g| f(&mut g.borrow_mut()))
    }
}

/// Whether the app has a media session: then the media keys go to the
/// system, which hands them to it as commands, rather than to the focused
/// window as keys.
#[allow(dead_code)]
pub(crate) fn session_live() -> bool {
    with_global(|g| g.live.is_some())
}

/// Hand what changed in the session to the system (or take the app out of
/// its controls). Called by the event loop on each wake, on the UI thread;
/// cheap when nothing changed. A platform that can't take it yet (Windows
/// before the app's window exists) has it again on a later wake.
pub(crate) fn sync() {
    let Some((state, changed)) = with_global(|g| {
        if !g.changed.any() {
            return None;
        }
        let changed = std::mem::take(&mut g.changed);
        Some((g.live.as_ref().map(|l| l.state.clone()), changed))
    }) else {
        return;
    };
    if !os::apply(state.as_ref(), changed) {
        with_global(|g| g.changed = g.changed.merge(changed));
    }
}

/// Have [`sync`] hand the whole session over again, at the next wake: the
/// platform lost it (a window it was tied to closed) or can take it now.
#[allow(dead_code)]
pub(crate) fn resend() {
    with_global(|g| {
        if g.live.is_some() {
            g.changed = Changed::ALL;
        }
    });
    crate::platform::wake::wake();
}

/// A command heard from the system, for the event loop (from any thread).
#[allow(dead_code)]
pub(crate) fn post(command: MediaCommand) {
    crate::platform::shell::post(crate::platform::Event::MediaCommand(command));
}

/// Whether the target has media controls to put a session in.
const SUPPORTED: bool = cfg!(any(
    test,
    target_os = "linux",
    target_os = "fullrust",
    target_os = "windows",
    target_os = "macos",
    target_os = "ios",
    target_os = "android",
    target_arch = "wasm32"
));

// ---- Per-platform -------------------------------------------------------------

/// The platform's side: `apply(state, changed)` hands the session over
/// (`None`: take the app out of the controls) and returns whether it could.
mod os {
    #[cfg(all(any(target_os = "linux", target_os = "fullrust"), not(test)))]
    pub(super) use super::mpris::apply;

    #[cfg(all(target_os = "windows", not(test)))]
    pub(super) use super::windows::apply;

    #[cfg(all(any(target_os = "macos", target_os = "ios"), not(test)))]
    pub(super) use super::apple::apply;

    #[cfg(all(target_os = "android", not(test)))]
    pub(super) use crate::platform::backend::android::media_session::apply;

    #[cfg(all(target_arch = "wasm32", not(test)))]
    pub(super) use super::web::apply;

    /// The tests keep what each sync handed over.
    #[cfg(test)]
    pub(super) fn apply(state: Option<&super::SessionState>, changed: super::Changed) -> bool {
        super::tests::applied(state, changed)
    }

    #[cfg(not(any(
        test,
        target_os = "linux",
        target_os = "fullrust",
        target_os = "windows",
        target_os = "macos",
        target_os = "ios",
        target_os = "android",
        target_arch = "wasm32"
    )))]
    pub(super) fn apply(_: Option<&super::SessionState>, _: super::Changed) -> bool {
        true
    }
}
