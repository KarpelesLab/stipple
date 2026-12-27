//! A video file's ASS and SSA tracks typeset: a Matroska track's script is
//! its `CodecPrivate` (the script's header: `[Script Info]` and the
//! styles) and its blocks (each an event's line with the block's times),
//! drawn in the fonts attached to the file, then those the app gives
//! ([`Video::set_subtitle_fonts`]).
//!
//! The track is read on the subtitles' thread (`subtitles::file`), which
//! hands each block to a [`TrackScript`] and now and then shows the script
//! read so far ([`Slot::grow`]): a script of its own each time, made off
//! the lock the views' paints take, sharing the events of the one before,
//! so the images the views drew of those are kept.

#![cfg_attr(
    not(all(feature = "video", not(target_arch = "wasm32"))),
    allow(dead_code)
)]

use super::fonts::{Fonts, Given};
use super::script::{Event, Header, Script};
use super::{AssSubtitles, Slot, SlotState, render};
use crate::video::Video;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// A track's script as its blocks are read: the events so far, and those
/// read since it was last shown.
pub(crate) struct TrackScript {
    script: Arc<Script>,
    added: Vec<Event>,
}

impl TrackScript {
    /// The script of a track whose header is `private` (its
    /// `CodecPrivate`), no events yet.
    pub(crate) fn new(private: &[u8]) -> Self {
        Self {
            script: Arc::new(Script::empty(Arc::new(Header::parse(private)))),
            added: Vec::new(),
        }
    }

    /// Add the event of a block whose bytes are `data`, from `start` to
    /// `end` (a block that isn't one is left out).
    pub(crate) fn block(&mut self, data: &[u8], start: Duration, end: Duration) {
        let order = self.script.events.len() + self.added.len();
        let text = String::from_utf8_lossy(data);
        self.added
            .extend(self.script.header.block(&text, start, end, order));
    }

    /// Whether events were added since the script was last made.
    pub(crate) fn has_added(&self) -> bool {
        !self.added.is_empty()
    }

    /// The script with every event added so far.
    pub(super) fn script(&mut self) -> Arc<Script> {
        if !self.added.is_empty() {
            self.script = Arc::new(self.script.with_events(self.added.drain(..)));
        }
        self.script.clone()
    }
}

impl Slot {
    /// Whether the file's ASS and SSA tracks are typeset.
    pub(crate) fn typesets_tracks(&self) -> bool {
        self.lock().typeset_tracks
    }

    /// Show the file's track `index`, whose reading `stop` stops: its
    /// script, if it was read whole before (`true`: there's nothing to
    /// read), else none until its reader's first [`grow`](Self::grow).
    pub(crate) fn feed(&self, index: usize, stop: Arc<AtomicBool>) -> bool {
        let mut slot = self.lock();
        slot.stop_feed();
        slot.cache = render::Cache::default();
        slot.shown = None;
        if stop.load(Ordering::Relaxed) {
            // Another chosen meanwhile.
            return true;
        }
        let loaded = slot
            .loaded
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, s)| s.clone());
        if let Some(script) = loaded {
            let fonts = self.track_fonts(&mut slot);
            slot.shown = Some(AssSubtitles { script, fonts });
        }
        slot.feed = Some(stop);
        slot.shown.is_some()
    }

    /// Show what the reader `stop` stops has read of the file's track
    /// `index` (`whole`: all of it, kept for when it's chosen again), the
    /// images of the events shown before kept; `false` once the track
    /// isn't shown (the reader stops).
    pub(crate) fn grow(
        &self,
        stop: &AtomicBool,
        index: usize,
        track: &mut TrackScript,
        whole: bool,
    ) -> bool {
        // Made before the lock is taken: the views' paints, which hold it,
        // don't wait for the events to be put in order.
        let script = track.script();
        let mut slot = self.lock();
        let ours = slot.feed.as_deref().is_some_and(|f| std::ptr::eq(f, stop));
        if !ours || stop.load(Ordering::Relaxed) {
            return false;
        }
        let fonts = self.track_fonts(&mut slot);
        slot.shown = Some(AssSubtitles {
            script: script.clone(),
            fonts,
        });
        if whole {
            slot.loaded.push((index, script));
        }
        true
    }

    /// Keep the fonts attached to the video's file: the files `read` gives
    /// (those that aren't a font left out), called once per file.
    pub(crate) fn attach(&self, read: impl FnOnce() -> Vec<Vec<u8>>) {
        self.attached
            .get_or_init(|| read().into_iter().filter_map(Given::new).collect());
    }

    /// The fonts the file's tracks are typeset in: those attached to it,
    /// then the app's.
    pub(super) fn track_fonts(&self, slot: &mut SlotState) -> Arc<Fonts> {
        let attached = self.attached.get();
        slot.track_fonts
            .get_or_insert_with(|| {
                let given = attached
                    .into_iter()
                    .flatten()
                    .chain(&slot.fonts)
                    .cloned()
                    .collect();
                Arc::new(Fonts::new(given))
            })
            .clone()
    }
}

impl Video {
    /// Typeset the ASS and SSA subtitle tracks of the video's file over
    /// the picture as their scripts are written (`true`, as without this
    /// call), in the fonts attached to the file and those of
    /// [`set_subtitle_fonts`](Self::set_subtitle_fonts), as
    /// [`set_ass_subtitles`](Self::set_ass_subtitles) draws a script; or
    /// read them as plain cues (`false`), in the styles of their header
    /// with the lines typeset onto the picture left out, as
    /// [`Subtitles::parse_ass`](super::super::Subtitles::parse_ass) reads a
    /// file. A track shown that can be typeset
    /// ([`SubtitleTrack::typeset`]) is chosen again, the other way: read
    /// again, or shown at once where it was read whole that way before.
    ///
    /// [`SubtitleTrack::typeset`]: super::super::SubtitleTrack::typeset
    pub fn set_typeset_tracks(&self, typeset: bool) {
        let was = std::mem::replace(&mut self.shared().typeset.lock().typeset_tracks, typeset);
        if was != typeset
            && let Some(i) = self.subtitle_track()
            && self.subtitle_tracks().get(i).is_some_and(|t| t.typeset)
        {
            // Fails only for a file gone with the video: nothing to show.
            let _ = self.set_subtitle_track(Some(i));
        }
    }

    /// Whether the file's ASS and SSA tracks are typeset (see
    /// [`set_typeset_tracks`](Self::set_typeset_tracks)).
    pub fn typesets_tracks(&self) -> bool {
        self.shared().typeset.typesets_tracks()
    }

    /// Typeset the file's ASS and SSA tracks in `fonts` too (font files:
    /// TrueType or OpenType, or collections; those that aren't a font are
    /// left out), in place of those given before: where a script names
    /// one by any of its names, after the fonts attached to the file and
    /// before the system's, as [`AssSubtitles::font`] gives a script its
    /// fonts. A track shown is drawn in them from the next frame.
    pub fn set_subtitle_fonts<I>(&self, fonts: I)
    where
        I: IntoIterator,
        I::Item: Into<Vec<u8>>,
    {
        let given = fonts
            .into_iter()
            .filter_map(|f| Given::new(f.into()))
            .collect();
        let typeset = &self.shared().typeset;
        {
            let mut slot = typeset.lock();
            slot.fonts = given;
            slot.track_fonts = None;
            if slot.feed.is_some()
                && let Some(shown) = slot.shown.clone()
            {
                let fonts = typeset.track_fonts(&mut slot);
                slot.shown = Some(AssSubtitles {
                    script: shown.script,
                    fonts,
                });
                slot.cache = render::Cache::default();
            }
        }
        let st = self.shared().lock();
        for (_, wake) in &st.wakes {
            wake();
        }
    }
}
