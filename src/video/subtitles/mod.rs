//! Subtitles: [`Subtitles`], the cues of an SRT, WebVTT, ASS or SSA file,
//! of a video file's subtitle track, or made by the app, shown over a
//! [`video_view`](super::video_view) at the video's position.
//!
//! A [`Video`] shows the subtitles it's given with
//! [`Video::set_subtitles`], or its file's own track chosen with
//! [`Video::set_subtitle_track`]; each view of it draws the cues active at
//! the frame showing (in a [`SubtitleLook`]), and gives them to screen
//! readers as a live region.

#[cfg(feature = "subtitles")]
mod ass;
#[cfg(all(test, feature = "subtitles"))]
mod ass_tests;
mod draw;
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
mod file;
#[cfg(feature = "subtitles")]
mod parse;
#[cfg(test)]
mod tests;

pub(crate) use draw::draw;

use super::{Shared, Source, Video, VideoError};
use crate::render::{Color, Font, SpanStyle};
use std::fmt;
use std::ops::Range;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// One cue: text shown from `start` to `end` (`end` excluded).
///
/// ```
/// use std::time::Duration;
/// use stipple::render::SpanStyle;
/// use stipple::video::{Cue, CueLine, CuePlacement};
///
/// let cue = Cue::new(Duration::from_secs(1), Duration::from_secs(3), "Hello\nthere")
///     .span(0..5, SpanStyle::new().italic())
///     .placement(CuePlacement::new().line(CueLine::Number(0)));
/// assert!(cue.is_active_at(Duration::from_secs(2)));
/// assert!(!cue.is_active_at(Duration::from_secs(3)));
/// ```
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    /// When it shows, from the start of the video.
    pub start: Duration,
    /// When it goes.
    pub end: Duration,
    /// Its text without markup, its lines separated by `\n`: what's drawn,
    /// and what a screen reader reads.
    pub text: String,
    /// The stretches of [`text`](Self::text) styled otherwise than the
    /// [`SubtitleLook`] (bold, italic, underlined, struck through, in a
    /// color or on a background), as byte ranges into it, in order.
    pub spans: Vec<(Range<usize>, SpanStyle)>,
    /// Where it's drawn (bottom-centred by default).
    pub placement: CuePlacement,
}

impl Cue {
    /// `text` (lines separated by `\n`) from `start` to `end`, plain,
    /// bottom-centred.
    pub fn new(start: Duration, end: Duration, text: impl Into<String>) -> Self {
        Self {
            start,
            end,
            text: text.into(),
            spans: Vec::new(),
            placement: CuePlacement::default(),
        }
    }

    /// Style the bytes `range` of its text as `style` says.
    pub fn span(mut self, range: Range<usize>, style: SpanStyle) -> Self {
        self.spans.push((range, style));
        self
    }

    /// Place it as `placement` says.
    pub fn placement(mut self, placement: CuePlacement) -> Self {
        self.placement = placement;
        self
    }

    /// Whether it shows at `at`: from its start, until (not at) its end.
    pub fn is_active_at(&self, at: Duration) -> bool {
        self.start <= at && at < self.end
    }
}

/// Where a [`Cue`] is drawn over the picture: WebVTT's cue settings
/// (`line`, `position`, `size`, `align`). Everything unset is the default:
/// the cue at the bottom (above the others showing with it), centred, as
/// wide as the [`SubtitleLook`] lets text run.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CuePlacement {
    /// Where it sits down the picture; `None` at the bottom.
    pub line: Option<CueLine>,
    /// Where its box is anchored across, in percent of the picture's width
    /// (WebVTT's `position`): its left edge for a cue aligned to the start
    /// or the left, its right edge for the end or the right, its middle for
    /// the centre. `None`: 0, 100 and 50 percent.
    pub position: Option<f32>,
    /// Its box's width, in percent of the picture's (WebVTT's `size`);
    /// `None`: as wide as the look lets text run.
    pub size: Option<f32>,
    /// How its lines line up in its box.
    pub align: CueAlign,
}

impl CuePlacement {
    /// At the bottom, centred.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sit at `line` down the picture.
    pub fn line(mut self, line: CueLine) -> Self {
        self.line = Some(line);
        self
    }

    /// Anchor the box `percent` of the way across.
    pub fn position(mut self, percent: f32) -> Self {
        self.position = Some(percent);
        self
    }

    /// Make the box `percent` of the picture's width.
    pub fn size(mut self, percent: f32) -> Self {
        self.size = Some(percent);
        self
    }

    /// Line the text up as `align` says.
    pub fn align(mut self, align: CueAlign) -> Self {
        self.align = align;
        self
    }
}

/// Where a [`Cue`] sits down the picture (WebVTT's `line` setting).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CueLine {
    /// Its top `percent` of the way down (`line:10%`).
    Percent(f32),
    /// A line of text's height at a time: 0 the top line, 1 the next; -1
    /// the bottom line, -2 the one above (`line:0`, `line:-1`).
    Number(i32),
}

/// How a [`Cue`]'s lines line up in its box (WebVTT's `align` setting).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CueAlign {
    /// Where its text starts: the left for left-to-right text, the right
    /// for right-to-left.
    Start,
    /// In the middle (SRT's and WebVTT's default).
    #[default]
    Center,
    /// Where its text ends.
    End,
    /// On the left, whatever the text's direction.
    Left,
    /// On the right, whatever the text's direction.
    Right,
}

/// Why subtitles couldn't be read.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubtitleError {
    /// This build doesn't read them: parsing needs Stipple's `subtitles`
    /// feature (which `video` turns on).
    Unsupported(String),
    /// Not a file of the format, or a damaged one.
    Invalid(String),
}

impl fmt::Display for SubtitleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(m) => write!(f, "unsupported subtitles: {m}"),
            Self::Invalid(m) => write!(f, "invalid subtitles: {m}"),
        }
    }
}

impl std::error::Error for SubtitleError {}

/// A set of [`Cue`]s, in order of their start: an SRT, WebVTT, ASS or SSA
/// file read with [`parse`](Self::parse), a video file's subtitle track
/// ([`Video::set_subtitle_track`]), or the app's own
/// ([`from_cues`](Self::from_cues)). A cheap handle: clones share the cues.
///
/// ```
/// # #[cfg(feature = "subtitles")] {
/// use std::time::Duration;
/// use stipple::video::Subtitles;
///
/// let srt = "1\n00:00:01,000 --> 00:00:03,000\n<i>Hello</i> there\n";
/// let subs = Subtitles::parse(srt.as_bytes()).unwrap();
/// let now = subs.active_at(Duration::from_secs(2));
/// assert_eq!(now[0].text, "Hello there");
/// # }
/// ```
#[derive(Clone, Default)]
pub struct Subtitles {
    inner: Arc<Track>,
}

#[derive(Default)]
struct Track {
    cues: Vec<Cue>,
    /// The latest end of the cues up to each one: where looking back for
    /// the cues still showing can stop.
    ends: Vec<Duration>,
}

impl fmt::Debug for Subtitles {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Subtitles")
            .field("cues", &self.inner.cues.len())
            .finish()
    }
}

impl PartialEq for Subtitles {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner) || self.inner.cues == other.inner.cues
    }
}

impl Subtitles {
    /// Read an ASS or SSA file (one that starts `[Script Info]`, as
    /// [`parse_ass`](Self::parse_ass) does), a WebVTT file (one that
    /// starts `WEBVTT`) or else an SRT one: UTF-8 with or without a byte
    /// order mark, UTF-16 with one; lines ending in LF, CRLF or CR.
    ///
    /// The tags SRT and WebVTT share come through as [`Cue::spans`]: `<b>`,
    /// `<i>`, `<u>`, SRT's `<s>` and `<font color>`, WebVTT's `<c.yellow>`
    /// and the other color classes; WebVTT's `<v>` and `<lang>` keep their
    /// text. WebVTT's `line`, `position`, `size` and `align` cue settings,
    /// and SRT's `{\an8}` (and the other `\an` positions), are the
    /// [`Cue::placement`]. WebVTT's `STYLE` and `REGION` blocks are not read.
    ///
    /// [`SubtitleError::Unsupported`] without the `subtitles` feature.
    pub fn parse(bytes: &[u8]) -> Result<Self, SubtitleError> {
        #[cfg(feature = "subtitles")]
        if ass::is_script(bytes) {
            return Self::parse_ass(bytes);
        }
        Self::parse_webvtt(bytes).or_else(|_| Self::parse_srt(bytes))
    }

    /// Read an SRT file (SubRip).
    pub fn parse_srt(bytes: &[u8]) -> Result<Self, SubtitleError> {
        #[cfg(feature = "subtitles")]
        {
            parse::srt(bytes).map(Self::from_cues)
        }
        #[cfg(not(feature = "subtitles"))]
        {
            let _ = bytes;
            Err(unsupported())
        }
    }

    /// Read a WebVTT file.
    pub fn parse_webvtt(bytes: &[u8]) -> Result<Self, SubtitleError> {
        #[cfg(feature = "subtitles")]
        {
            parse::webvtt(bytes).map(Self::from_cues)
        }
        #[cfg(not(feature = "subtitles"))]
        {
            let _ = bytes;
            Err(unsupported())
        }
    }

    /// Read an ASS or SSA file (Advanced SubStation Alpha, and SubStation
    /// Alpha v4 before it) as plain cues, leaving out the lines typeset
    /// onto the picture: [`parse_ass_with`](Self::parse_ass_with) with
    /// [`AssOptions::new`].
    ///
    /// ```
    /// # #[cfg(feature = "subtitles")] {
    /// use stipple::render::SpanStyle;
    /// use stipple::video::{CueLine, Subtitles};
    ///
    /// let ass = "[Script Info]\nScriptType: v4.00+\n\n\
    ///     [V4+ Styles]\n\
    ///     Format: Name, Fontname, Fontsize, PrimaryColour, Italic, Alignment\n\
    ///     Style: Default,Arial,20,&H00FFFFFF,0,2\n\
    ///     Style: Sign,Arial,20,&H00FFFFFF,-1,8\n\n\
    ///     [Events]\n\
    ///     Format: Layer, Start, End, Style, Text\n\
    ///     Dialogue: 0,0:00:01.00,0:00:03.00,Sign,A {\\i0}sign\n\
    ///     Dialogue: 0,0:00:02.00,0:00:04.00,Default,{\\pos(20,30)}Placed\n";
    /// let subs = Subtitles::parse_ass(ass.as_bytes()).unwrap();
    /// assert_eq!(subs.len(), 1, "the placed line is left out");
    /// let cue = &subs.cues()[0];
    /// assert_eq!(cue.text, "A sign");
    /// assert_eq!(cue.spans, [(0..2, SpanStyle::new().italic())]);
    /// assert_eq!(cue.placement.line, Some(CueLine::Number(0)));
    /// # }
    /// ```
    pub fn parse_ass(bytes: &[u8]) -> Result<Self, SubtitleError> {
        Self::parse_ass_with(bytes, AssOptions::new())
    }

    /// Read an ASS or SSA file as plain cues, as `options` say: UTF-8 with
    /// or without a byte order mark, UTF-16 with one.
    ///
    /// The cues are its `[Events]`' `Dialogue` lines, their columns as its
    /// `Format` line orders them (`Comment` lines left out), in order of
    /// their start. Each line's style gives its text's bold, italic,
    /// underline, strikeout and primary color, as [`Cue::spans`] (a color
    /// other than opaque white, which is left to the [`SubtitleLook`]'s),
    /// and its `Alignment` the [`Cue::placement`]: as a numeric keypad's
    /// keys sit (SSA's `[V4 Styles]`: 1 to 3, plus 4 at the top, plus 8 in
    /// the middle), the bottom, middle or top line, aligned left, centred
    /// or right. In the text, `\N` breaks the line (`\n` too in a script
    /// whose `WrapStyle` is 2, a space otherwise) and `\h` is a no-break
    /// space; the override tags `\b`, `\i`, `\u`, `\s` and `\c` (`\1c`)
    /// restyle what follows (left empty, back to the style's), `\r` goes
    /// back to the line's style (`\rName` to the style `Name`), and the
    /// line's first `\an` (or `\a`, SSA's numbering) places it. Drawings
    /// (`\p1` and up, until `\p0`) are left out, and a line with nothing
    /// else gives no cue. Not read: fonts and sizes, outlines, shadows,
    /// fades, karaoke, transparency (`\alpha`), the margins, and the
    /// script's `PlayResX` and `PlayResY`.
    ///
    /// Lines typeset onto the picture (see [`AssOptions::keep_typeset`])
    /// are left out unless `options` keep them.
    ///
    /// [`SubtitleError::Invalid`] for a file with neither a `[Script
    /// Info]` nor an `[Events]` section; [`SubtitleError::Unsupported`]
    /// without the `subtitles` feature.
    pub fn parse_ass_with(bytes: &[u8], options: AssOptions) -> Result<Self, SubtitleError> {
        #[cfg(feature = "subtitles")]
        {
            ass::script(bytes, options).map(Self::from_cues)
        }
        #[cfg(not(feature = "subtitles"))]
        {
            let _ = (bytes, options);
            Err(unsupported())
        }
    }

    /// Subtitles of `cues`, put in order of their start (those starting
    /// together kept in the order given). To join several (a stream's
    /// WebVTT segments), chain their [`cues`](Self::cues).
    pub fn from_cues(cues: impl IntoIterator<Item = Cue>) -> Self {
        let mut cues: Vec<Cue> = cues.into_iter().collect();
        cues.sort_by_key(|c| c.start);
        let mut latest = Duration::ZERO;
        let ends = cues
            .iter()
            .map(|c| {
                latest = latest.max(c.end);
                latest
            })
            .collect();
        Self {
            inner: Arc::new(Track { cues, ends }),
        }
    }

    /// The cues, in order of their start.
    pub fn cues(&self) -> &[Cue] {
        &self.inner.cues
    }

    /// How many cues there are.
    pub fn len(&self) -> usize {
        self.inner.cues.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.inner.cues.is_empty()
    }

    /// The cues showing at `at`, in order of their start (the order they
    /// stack in, from the bottom up).
    pub fn active_at(&self, at: Duration) -> Vec<&Cue> {
        self.active_indices(at)
            .into_iter()
            .map(|i| &self.inner.cues[i])
            .collect()
    }

    /// The indices of [`active_at`](Self::active_at)'s cues.
    pub(crate) fn active_indices(&self, at: Duration) -> Vec<usize> {
        let track = &*self.inner;
        let started = track.cues.partition_point(|c| c.start <= at);
        let mut out = Vec::new();
        for i in (0..started).rev() {
            if track.ends[i] <= at {
                break;
            }
            if track.cues[i].end > at {
                out.push(i);
            }
        }
        out.reverse();
        out
    }
}

/// How [`Subtitles::parse_ass_with`] reads an ASS or SSA file.
///
/// ```
/// use stipple::video::AssOptions;
///
/// // Signs and other lines placed on the picture, kept as plain cues.
/// let options = AssOptions::new().keep_typeset(true);
/// assert!(options.keep_typeset);
/// ```
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AssOptions {
    /// Keep the lines typeset onto the picture, as plain cues placed by
    /// their style's alignment: those placed with `\pos` or `\move`, those
    /// turned (`\frz`, `\fr`, `\frx` or `\fry` other than 0, in a `\t`
    /// too, or their style's `Angle`), and those an `Effect` of `Banner`,
    /// `Scroll up` or `Scroll down` moves. `false` (the default) leaves
    /// them out: a cue can't be drawn where they go, and a sign's
    /// translation at the bottom would cover the line being spoken. (A
    /// `\org` alone, which only moves the centre of a turn, doesn't make a
    /// line typeset.)
    pub keep_typeset: bool,
}

impl AssOptions {
    /// Lines typeset onto the picture left out.
    pub fn new() -> Self {
        Self::default()
    }

    /// Keep the lines typeset onto the picture as plain cues, or not.
    pub fn keep_typeset(mut self, keep: bool) -> Self {
        self.keep_typeset = keep;
        self
    }
}

#[cfg(not(feature = "subtitles"))]
fn unsupported() -> SubtitleError {
    SubtitleError::Unsupported("reading subtitles needs stipple's `subtitles` feature".into())
}

/// How a [`video_view`](super::video_view) draws subtitles: given to
/// [`VideoView::subtitle_look`](super::VideoView::subtitle_look).
///
/// By default, white text on a translucent black box behind each line, its
/// size a twentieth of the picture's height, wrapping within 80 % of its
/// width, the bottom cue a twentieth of its height above its bottom edge.
/// The picture is the area the frame fills in the view (its letterboxing
/// left out), the whole view before the first frame.
///
/// ```
/// use stipple::render::Color;
/// use stipple::video::SubtitleLook;
///
/// // Yellow text with a black outline and no box, a little larger.
/// let look = SubtitleLook::new()
///     .color(Color::rgb(255, 235, 59))
///     .background(None)
///     .outline(Some(Color::BLACK))
///     .size(0.06);
/// # let _ = look;
/// ```
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct SubtitleLook {
    /// The font; `None` for the system's default.
    pub font: Option<Font>,
    /// The text's size, as a fraction of the picture's height (never under
    /// 10 logical pixels).
    pub size: f64,
    /// The text's color, where a cue's span sets none.
    pub color: Color,
    /// A box filled behind each line, `None` for none.
    pub background: Option<Color>,
    /// An outline around the glyphs, `None` for none.
    pub outline: Option<Color>,
    /// How wide a cue's text may run before it wraps, as a fraction of the
    /// picture's width (where the cue sets no size of its own).
    pub width: f64,
    /// How far the bottom cue sits above the picture's bottom edge, and the
    /// least room kept from its sides, as a fraction of its height.
    pub margin: f64,
}

impl Default for SubtitleLook {
    fn default() -> Self {
        Self {
            font: None,
            size: 0.05,
            color: Color::WHITE,
            background: Some(Color::rgba(0, 0, 0, 191)),
            outline: None,
            width: 0.8,
            margin: 0.05,
        }
    }
}

impl SubtitleLook {
    /// White on a translucent black box, a twentieth of the picture's height.
    pub fn new() -> Self {
        Self::default()
    }

    /// Draw in `font`.
    pub fn font(mut self, font: Font) -> Self {
        self.font = Some(font);
        self
    }

    /// Size the text `fraction` of the picture's height.
    pub fn size(mut self, fraction: f64) -> Self {
        self.size = fraction;
        self
    }

    /// Draw the text in `color`.
    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    /// Fill a box behind each line in `color`, or none.
    pub fn background(mut self, color: Option<Color>) -> Self {
        self.background = color;
        self
    }

    /// Outline the glyphs in `color`, or not.
    pub fn outline(mut self, color: Option<Color>) -> Self {
        self.outline = color;
        self
    }

    /// Wrap text at `fraction` of the picture's width.
    pub fn width(mut self, fraction: f64) -> Self {
        self.width = fraction;
        self
    }

    /// Keep cues `fraction` of the picture's height from its bottom edge.
    pub fn margin(mut self, fraction: f64) -> Self {
        self.margin = fraction;
        self
    }
}

/// A subtitle track in a video's file ([`Video::subtitle_tracks`]): MP4's
/// timed text (`tx3g`) and WebVTT (`wvtt`), Matroska's SRT
/// (`S_TEXT/UTF8`), WebVTT (`S_TEXT/WEBVTT`) and ASS or SSA (typeset over
/// the picture with the `ass` feature, else in the styles its header
/// gives, as [`Subtitles::parse_ass`] reads a file).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubtitleTrack {
    /// What it's in: `"mov_text"` (MP4's `tx3g`), `"webvtt"`, `"subrip"`,
    /// `"ass"` or `"ssa"`.
    pub codec: String,
    /// Its language, as the file names it (ISO 639-2 such as `"eng"`, or a
    /// BCP 47 tag), where it does.
    pub language: Option<String>,
    /// Its name, where the file gives one (Matroska's track name).
    pub name: Option<String>,
    /// Whether it can be typeset over the picture as its script is
    /// written: an ASS or SSA track, with the `ass` feature. It is when
    /// chosen, unless `Video::set_typeset_tracks(false)` has it read as
    /// cues.
    pub typeset: bool,
}

/// A video's subtitles: what it shows, and its file's tracks.
#[derive(Default)]
pub(crate) struct Slot(Mutex<SlotState>);

#[derive(Default)]
struct SlotState {
    /// The subtitles shown.
    shown: Option<Subtitles>,
    /// What the views last built into the accessibility tree: the text of
    /// the cues showing then.
    spoken: String,
    /// The file played, for its subtitle tracks.
    #[cfg_attr(
        not(all(feature = "video", not(target_arch = "wasm32"))),
        allow(dead_code)
    )]
    source: Option<Source>,
    /// Its subtitle tracks, once listed.
    #[cfg(all(feature = "video", not(target_arch = "wasm32")))]
    tracks: Option<Vec<file::FileTrack>>,
    /// The track of the file shown, and the flag that stops its loading.
    selected: Option<(usize, Arc<AtomicBool>)>,
    /// Each track's cues, once read whole.
    #[cfg_attr(
        not(all(feature = "video", not(target_arch = "wasm32"))),
        allow(dead_code)
    )]
    loaded: Vec<(usize, Subtitles)>,
}

impl Slot {
    fn lock(&self) -> MutexGuard<'_, SlotState> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Keep `source` for [`Video::subtitle_tracks`].
    pub(crate) fn remember(&self, source: &Source) {
        self.lock().source = Some(source.clone());
    }

    /// The video is closing: let go of its file, and stop reading a track
    /// of it.
    pub(crate) fn close(&self) {
        let mut slot = self.lock();
        if let Some((_, stop)) = slot.selected.take() {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        slot.source = None;
    }
}

impl SlotState {
    /// Show `subtitles`, the file's track `selected` (`None`: not one).
    fn show(&mut self, subtitles: Option<Subtitles>, selected: Option<(usize, Arc<AtomicBool>)>) {
        if let Some((_, stop)) = self.selected.take() {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.shown = subtitles;
        self.selected = selected;
    }
}

/// Repaint the views of the video `shared` is.
fn repaint(shared: &Shared) {
    let st = shared.lock();
    for (_, wake) in &st.wakes {
        wake();
    }
}

/// What a screen reader is to read of `cues`: their text, a line each.
fn spoken(subtitles: &Subtitles, cues: &[usize]) -> String {
    let mut out = String::new();
    for &i in cues {
        let text = subtitles.inner.cues[i].text.trim();
        if text.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&text.replace('\n', " "));
    }
    out
}

/// The text of the cues showing at `at`, for a view's accessibility tree
/// (empty: none), which the view's paint holds its cues against.
pub(crate) fn for_tree(shared: &Shared, at: Duration) -> String {
    let mut slot = shared.subtitles.lock();
    let text = match &slot.shown {
        Some(subs) => spoken(subs, &subs.active_indices(at)),
        None => String::new(),
    };
    slot.spoken.clone_from(&text);
    text
}

/// The subtitles shown and their cues showing at `at`, for a view's paint;
/// and whether the accessibility tree has other ones, so the view is to
/// be rebuilt (said once per change).
pub(crate) fn for_paint(shared: &Shared, at: Duration) -> (Option<(Subtitles, Vec<usize>)>, bool) {
    let mut slot = shared.subtitles.lock();
    let showing = slot.shown.clone().map(|subs| {
        let cues = subs.active_indices(at);
        (subs, cues)
    });
    let text = match &showing {
        Some((subs, cues)) => spoken(subs, cues),
        None => String::new(),
    };
    let stale = text != slot.spoken;
    if stale {
        slot.spoken = text;
    }
    (showing, stale)
}

impl Video {
    /// Show `subtitles` over the video's views (`None`: none), in place of
    /// any shown before (a track of the file's too, and an ASS script
    /// typeset with `set_ass_subtitles`). Each view draws the cues active
    /// at the frame it shows, so they follow a pause, a seek and the
    /// playback rate, and gives them to screen readers.
    pub fn set_subtitles(&self, subtitles: Option<Subtitles>) {
        let shared = self.shared();
        #[cfg(feature = "ass")]
        shared.typeset.show(None);
        shared.subtitles.lock().show(subtitles, None);
        repaint(shared);
    }

    /// The subtitles shown: those given to
    /// [`set_subtitles`](Self::set_subtitles), or the file's track chosen
    /// (as far as it's read).
    pub fn subtitles(&self) -> Option<Subtitles> {
        self.shared().subtitles.lock().shown.clone()
    }

    /// The cues showing at the video's [`position`](Self::position), in
    /// order of their start: for an app drawing subtitles itself.
    pub fn active_cues(&self) -> Vec<Cue> {
        let at = self.position();
        let Some(subs) = self.subtitles() else {
            return Vec::new();
        };
        subs.active_at(at).into_iter().cloned().collect()
    }

    /// The subtitle tracks in the video's file that Stipple shows (see
    /// [`SubtitleTrack`]), in the file's order: what
    /// [`set_subtitle_track`](Self::set_subtitle_track) chooses from. The
    /// first call reads the file's header again (as
    /// [`open_file`](Self::open_file) did); the answer is kept.
    ///
    /// None for a stream ([`open_stream`](Self::open_stream): the app reads
    /// its subtitles and [`set_subtitles`](Self::set_subtitles)), on the
    /// web, and without the `video` feature.
    pub fn subtitle_tracks(&self) -> Vec<SubtitleTrack> {
        #[cfg(all(feature = "video", not(target_arch = "wasm32")))]
        {
            file::tracks(self.shared())
                .into_iter()
                .map(|t| t.info)
                .collect()
        }
        #[cfg(not(all(feature = "video", not(target_arch = "wasm32"))))]
        {
            Vec::new()
        }
    }

    /// Show the file's subtitle track `track` (an index into
    /// [`subtitle_tracks`](Self::subtitle_tracks)), or none, in place of
    /// the subtitles shown before (an ASS script typeset too). It's read on a
    /// thread of its own, its cues shown as they come (an MP4's at once;
    /// a Matroska file's are spread through it, read from the start); a
    /// track read whole once is kept, and shows at once when chosen again.
    /// Choosing another, [`set_subtitles`](Self::set_subtitles) and the
    /// last handle's drop stop the reading (that thread isn't waited for:
    /// it closes the file at the block it's at).
    ///
    /// With the `ass` feature an ASS or SSA track ([`SubtitleTrack::typeset`])
    /// is typeset over the picture as its script is written, in the fonts
    /// attached to the file, as `set_ass_subtitles` draws a script: its
    /// events added as they're read, the script so far given by
    /// `ass_subtitles` (and no cues by [`subtitles`](Self::subtitles)).
    /// `set_typeset_tracks(false)` reads it as cues instead.
    ///
    /// [`VideoError::Unsupported`] for a track the file doesn't have.
    pub fn set_subtitle_track(&self, track: Option<usize>) -> Result<(), VideoError> {
        let Some(track) = track else {
            self.set_subtitles(None);
            return Ok(());
        };
        #[cfg(all(feature = "video", not(target_arch = "wasm32")))]
        {
            // In place of a script typeset too, or as one.
            file::select(self.shared(), track)?;
            repaint(self.shared());
            Ok(())
        }
        #[cfg(not(all(feature = "video", not(target_arch = "wasm32"))))]
        {
            Err(VideoError::Unsupported(format!(
                "no subtitle track {track}: this video's file has none Stipple reads"
            )))
        }
    }

    /// The file's subtitle track shown, if one is.
    pub fn subtitle_track(&self) -> Option<usize> {
        self.shared()
            .subtitles
            .lock()
            .selected
            .as_ref()
            .map(|(i, _)| *i)
    }
}
