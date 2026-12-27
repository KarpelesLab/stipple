//! ASS and SSA scripts typeset over a video's picture: [`AssSubtitles`],
//! shown with [`Video::set_ass_subtitles`] (the `ass` feature), and a
//! video file's ASS and SSA tracks chosen with
//! [`Video::set_subtitle_track`] (see `track`).
//!
//! Where [`Subtitles`](super::Subtitles) are cues drawn in a
//! [`SubtitleLook`](super::SubtitleLook), a script is drawn as it's
//! written: each event where its tags and style put it, in the script's
//! fonts, sizes, colors, borders and shadows, at the frame showing. Each
//! view of the video lays the events out over its picture and draws them
//! into images at the screen's pixels, kept while the events don't change
//! (see `render`), and gives their text to screen readers as it does cues'.

mod fonts;
mod render;
mod script;
#[cfg(test)]
mod tests;
mod track;

#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
pub(crate) use fonts::attached_font;
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
pub(crate) use track::TrackScript;

use super::overlay;
use super::{Shared, SubtitleError, Video};
use crate::geometry::{PhysicalSize, Rect, Size};
use crate::render::Scene;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

/// An ASS or SSA script, typeset over a video's picture as it's written:
/// shown with [`Video::set_ass_subtitles`] (the `ass` feature). A cheap
/// handle: clones share the script.
///
/// ```no_run
/// use stipple::video::{AssSubtitles, Video, VideoOptions};
///
/// let video = Video::open_file("episode.mkv", VideoOptions::new()).unwrap();
/// let script = AssSubtitles::parse(&std::fs::read("episode.en.ass").unwrap())
///     .unwrap()
///     .font(std::fs::read("Roboto-Medium.ttf").unwrap())
///     .font(std::fs::read("arial.ttf").unwrap());
/// video.set_ass_subtitles(Some(script));
/// ```
///
/// Each event is drawn in the picture's box (the area the frame fills in
/// the view, its letterboxing left out), the script's `PlayResX` ×
/// `PlayResY` stretched over it, at the screen's pixels: where its style's
/// alignment and margins put it, or its `\pos` or `\move`; in its style's
/// font, size, colors, border (or box), shadow, scale, spacing and angle,
/// as its override tags change them (`\fn`, `\fs`, `\b`, `\i`, `\u`, `\s`,
/// `\c` and `\1c` to `\4c`, `\alpha` and `\1a` to `\4a`, `\bord`, `\shad`,
/// `\fscx`, `\fscy`, `\fsp`, `\frz`, `\frx`, `\fry`, `\fax`, `\fay`,
/// `\org`, `\an`, `\q`, `\r`); faded (`\fad`, `\fade`), animated (`\t`),
/// sung (`\k`, `\kf`, `\ko`), clipped (`\clip`, `\iclip`, rectangles or
/// drawings), blurred (`\blur`, `\be`), and its drawings (`\p`) filled.
/// Lines that aren't placed are moved apart where they'd cover each
/// other. See `docs/video.md` for what's approximated.
#[derive(Clone)]
pub struct AssSubtitles {
    script: Arc<script::Script>,
    fonts: Arc<fonts::Fonts>,
}

impl fmt::Debug for AssSubtitles {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AssSubtitles")
            .field("events", &self.script.events.len())
            .field("fonts", &self.fonts.given().len())
            .finish()
    }
}

impl AssSubtitles {
    /// Read an ASS or SSA script (a `.ass` or `.ssa` file): UTF-8 with or
    /// without a byte order mark, or UTF-16 with one. Its `Dialogue` events
    /// are kept (not its `Comment` lines), with its styles and its
    /// `[Script Info]`'s `PlayResX`, `PlayResY`, `WrapStyle` and
    /// `ScaledBorderAndShadow`.
    ///
    /// [`SubtitleError::Invalid`] for bytes with no `[Script Info]` or
    /// `[Events]` section.
    pub fn parse(bytes: &[u8]) -> Result<Self, SubtitleError> {
        Ok(Self {
            script: Arc::new(script::Script::parse(bytes)?),
            fonts: Arc::new(fonts::Fonts::default()),
        })
    }

    /// Draw with the font in `bytes` (a TrueType or OpenType file, or a
    /// collection) where the script names it: by any of its names (its
    /// family, full or PostScript name, case aside), before the system's
    /// fonts of that name. Give a family's other cuts (its bold, its
    /// italic) as fonts of their own. Bytes that aren't a font are left
    /// out.
    pub fn font(self, bytes: impl Into<Vec<u8>>) -> Self {
        let mut given = self.fonts.given().to_vec();
        given.extend(fonts::Given::new(bytes.into()));
        Self {
            script: self.script,
            fonts: Arc::new(fonts::Fonts::new(given)),
        }
    }

    /// How many dialogue events the script has.
    pub fn len(&self) -> usize {
        self.script.events.len()
    }

    /// Whether it has none.
    pub fn is_empty(&self) -> bool {
        self.script.events.is_empty()
    }

    /// What a screen reader is to read of the events showing at `at`:
    /// their text, a line each (an event's own lines joined by spaces), in
    /// order of their start; an event with the text of one before it (a
    /// sign drawn in layers) once.
    pub(crate) fn spoken_at(&self, at: Duration) -> String {
        let mut lines: Vec<String> = Vec::new();
        for i in self.script.active(at) {
            let text = self.script.events[i].text.replace('\n', " ");
            let text = text.trim();
            if !text.is_empty() && !lines.iter().any(|l| l == text) {
                lines.push(text.to_string());
            }
        }
        lines.join("\n")
    }
}

/// A video's script: the one shown, what its views drew of it, and its
/// file's tracks typeset.
#[derive(Default)]
pub(crate) struct Slot {
    state: Mutex<SlotState>,
    /// The font files attached to the video's file: read once, by the
    /// first of its tracks typeset.
    attached: OnceLock<Vec<fonts::Given>>,
}

struct SlotState {
    shown: Option<AssSubtitles>,
    /// What the views last built into the accessibility tree.
    spoken: String,
    /// The events' images the views drew.
    cache: render::Cache,
    /// The flag that stops the reading of the file's track shown, when
    /// the script is one.
    feed: Option<Arc<AtomicBool>>,
    /// Each of the file's tracks typeset and read whole: its index and its
    /// script.
    #[cfg_attr(
        not(all(feature = "video", not(target_arch = "wasm32"))),
        allow(dead_code)
    )]
    loaded: Vec<(usize, Arc<script::Script>)>,
    /// Whether the file's ASS and SSA tracks are typeset (else read as
    /// cues).
    typeset_tracks: bool,
    /// The font files the app gave for the file's tracks.
    fonts: Vec<fonts::Given>,
    /// The fonts the file's tracks are typeset in (those attached to it,
    /// then the app's), once made.
    track_fonts: Option<Arc<fonts::Fonts>>,
}

impl Default for SlotState {
    fn default() -> Self {
        Self {
            shown: None,
            spoken: String::new(),
            cache: render::Cache::default(),
            feed: None,
            loaded: Vec::new(),
            typeset_tracks: true,
            fonts: Vec::new(),
            track_fonts: None,
        }
    }
}

impl SlotState {
    /// Stop the reading of the file's track shown, if one is.
    fn stop_feed(&mut self) {
        if let Some(stop) = self.feed.take() {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

impl Slot {
    fn lock(&self) -> MutexGuard<'_, SlotState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Show `script` (`None`: none), the images of another let go, and
    /// the reading of the file's track shown stopped.
    pub(crate) fn show(&self, script: Option<AssSubtitles>) {
        let mut slot = self.lock();
        slot.stop_feed();
        slot.shown = script;
        slot.cache = render::Cache::default();
    }
}

/// The text of the events showing at `at`, for a view's accessibility
/// tree (empty: none), which the view's paint holds its events against.
pub(crate) fn for_tree(shared: &Shared, at: Duration) -> String {
    let mut slot = shared.typeset.lock();
    let text = slot
        .shown
        .as_ref()
        .map_or_else(String::new, |s| s.spoken_at(at));
    slot.spoken.clone_from(&text);
    text
}

/// Draw the events of the script shown at `at` over `picture` (the
/// frame's area in the view, in its logical pixels), at `scene`'s device
/// pixels; `video` is the frame's size, where there's one. Whether the
/// accessibility tree has other events' text, so the view is to be
/// rebuilt (said once per change).
pub(crate) fn paint(
    scene: &mut Scene,
    shared: &Shared,
    picture: Rect,
    at: Duration,
    video: Option<PhysicalSize>,
) -> bool {
    let mut slot = shared.typeset.lock();
    let Some(script) = slot.shown.clone() else {
        let stale = !slot.spoken.is_empty();
        slot.spoken.clear();
        return stale;
    };
    let size = overlay::device_size(picture, scene.scale());
    let target = render::Target { size, video };
    let images = render::overlay(&script.script, &script.fonts, at, target, &mut slot.cache);
    let text = script.spoken_at(at);
    let stale = text != slot.spoken;
    if stale {
        slot.spoken = text;
    }
    drop(slot);
    let space = Size::new(f64::from(size.width), f64::from(size.height));
    overlay::draw(scene, picture, space, &images);
    stale
}

impl Video {
    /// Typeset `script` over the video's views (`None`: none), in place of
    /// any subtitles shown before: a video shows one kind at a time, so
    /// this lets go of cues given to [`set_subtitles`](Self::set_subtitles)
    /// and of the file's track chosen with
    /// [`set_subtitle_track`](Self::set_subtitle_track), as they let go of
    /// a script. Each view draws the events showing at the frame it shows,
    /// so they follow a pause, a seek and the playback rate, and gives
    /// their text to screen readers.
    pub fn set_ass_subtitles(&self, script: Option<AssSubtitles>) {
        // Lets go of the cues, the track and the script before.
        self.set_subtitles(None);
        self.shared().typeset.show(script);
        let st = self.shared().lock();
        for (_, wake) in &st.wakes {
            wake();
        }
    }

    /// The script shown: given to
    /// [`set_ass_subtitles`](Self::set_ass_subtitles), or the file's ASS or
    /// SSA track typeset ([`set_subtitle_track`](Self::set_subtitle_track)),
    /// as far as it's read (its header and the events read so far; `None`
    /// until its reading starts).
    pub fn ass_subtitles(&self) -> Option<AssSubtitles> {
        self.shared().typeset.lock().shown.clone()
    }
}
