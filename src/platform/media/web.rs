//! The web: the session as the page's Media Session (`navigator.mediaSession`),
//! through `web/stipple.js`.
//!
//! The page gets the metadata (the artwork as a PNG, which it serves from a
//! Blob URL), the playback state with `setPositionState`, and an action
//! handler for each command offered; a handler calls the module's
//! `stipple_media_command(kind, seconds)`, which the running app hears as
//! [`Event::MediaCommand`](crate::platform::Event::MediaCommand).
//!
//! | import | does |
//! |---|---|
//! | `media_session(active)` | 0: clears `metadata`, `playbackState`, the position and every action handler |
//! | `media_metadata(title, title_len, artist, artist_len, album, album_len, png, png_len, width, height)` | `metadata = new MediaMetadata(…)`, the artwork from the PNG's Blob URL |
//! | `media_playback(state, position, duration, rate)` | `playbackState` (0 none, 1 playing, 2 paused) and `setPositionState` (seconds; a negative duration: a live stream) |
//! | `media_actions(bits, forward, backward)` | `setActionHandler` for each action whose bit is set: 0 `play`, 1 `pause`, 2 `stop`, 3 `nexttrack`, 4 `previoustrack`, 5 `seekto`, 6 `seekforward`, 7 `seekbackward` (the skips' seconds as the page's default offsets) |

use super::{Changed, MediaCommand, PlaybackState, SessionState};
use std::cell::Cell;
use std::time::Duration;

mod js {
    #[link(wasm_import_module = "stipple")]
    unsafe extern "C" {
        pub fn media_session(active: u32);
        pub fn media_metadata(
            title: *const u8,
            title_len: usize,
            artist: *const u8,
            artist_len: usize,
            album: *const u8,
            album_len: usize,
            png: *const u8,
            png_len: usize,
            width: u32,
            height: u32,
        );
        pub fn media_playback(state: u32, position: f64, duration: f64, rate: f64);
        pub fn media_actions(bits: u32, forward: f64, backward: f64);
    }
}

thread_local! {
    /// The skips offered, for an action that doesn't say how far.
    static SKIPS: Cell<(Duration, Duration)> =
        const { Cell::new((super::DEFAULT_SKIP, super::DEFAULT_SKIP)) };
}

pub(super) fn apply(state: Option<&SessionState>, changed: Changed) -> bool {
    let Some(state) = state else {
        unsafe { js::media_session(0) };
        return true;
    };
    if changed.commands {
        let c = &state.commands;
        let bits = [
            c.play_pause(),
            c.play_pause(),
            c.has(MediaCommand::Stop),
            c.has(MediaCommand::Next),
            c.has(MediaCommand::Previous),
            c.has(MediaCommand::SeekTo(Duration::ZERO)),
            c.has(c.skip_forward()),
            c.has(c.skip_backward()),
        ]
        .iter()
        .enumerate()
        .fold(0u32, |bits, (i, on)| bits | (u32::from(*on) << i));
        SKIPS.with(|s| s.set((c.forward, c.backward)));
        unsafe { js::media_actions(bits, c.forward.as_secs_f64(), c.backward.as_secs_f64()) };
    }
    if changed.metadata {
        let m = &state.metadata;
        let artist = m.artist.as_deref().unwrap_or("");
        let album = m.album.as_deref().unwrap_or("");
        let (png, size) = match &m.artwork {
            Some(art) => (art.encode_png(), art.size()),
            None => (Vec::new(), crate::geometry::PhysicalSize::new(0, 0)),
        };
        unsafe {
            js::media_metadata(
                m.title.as_ptr(),
                m.title.len(),
                artist.as_ptr(),
                artist.len(),
                album.as_ptr(),
                album.len(),
                png.as_ptr(),
                png.len(),
                size.width,
                size.height,
            )
        };
    }
    if changed.playback || changed.metadata {
        let p = &state.playback;
        let code = match p.state {
            PlaybackState::Playing => 1,
            PlaybackState::Paused => 2,
            _ => 0,
        };
        let mut at = p.position_at(crate::platform::time::now());
        if let Some(d) = state.metadata.duration {
            at = at.min(d);
        }
        let duration = state.metadata.duration.map_or(-1.0, |d| d.as_secs_f64());
        unsafe { js::media_playback(code, at.as_secs_f64(), duration, p.rate) };
    }
    true
}

/// The command for the page's action `kind` (see the table above), with
/// its `seconds` (the position for `seekto`, the offset for the skips;
/// negative where the browser gave none).
pub(crate) fn command(kind: u32, seconds: f64) -> Option<MediaCommand> {
    let given = (seconds.is_finite() && seconds >= 0.0).then(|| Duration::from_secs_f64(seconds));
    let (forward, backward) = SKIPS.with(Cell::get);
    Some(match kind {
        0 => MediaCommand::Play,
        1 => MediaCommand::Pause,
        2 => MediaCommand::Stop,
        3 => MediaCommand::Next,
        4 => MediaCommand::Previous,
        5 => MediaCommand::SeekTo(given?),
        6 => MediaCommand::SeekForward(given.filter(|d| !d.is_zero()).unwrap_or(forward)),
        7 => MediaCommand::SeekBackward(given.filter(|d| !d.is_zero()).unwrap_or(backward)),
        _ => return None,
    })
}
