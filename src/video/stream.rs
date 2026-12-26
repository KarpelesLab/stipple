//! A stream the app feeds ([`Video::open_stream`](super::Video::open_stream)):
//! its options, the app's end ([`VideoFeed`], a [`TrackFeed`] per track),
//! and what the native player and the web's Media Source Extensions share:
//! where a segment goes on the timeline, the spans fed, and when to ask the
//! app for more.
//!
//! Times here are nanoseconds on the stream's timeline (`i64`: a segment's
//! own times may start before zero, as an MP4 edit list puts AAC's
//! priming).
//!
//! MPEG-TS segments and HLS's packed audio ([`TrackFeed::ts_segment`])
//! are remuxed into fragmented MP4 (`stream/ts.rs`, their sound
//! `stream/audio.rs`, with the `video` feature) and fed as that.

use super::VideoError;
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(feature = "video")]
pub(crate) mod audio;
#[cfg(feature = "video")]
pub(crate) mod ts;

/// How [`Video::open_stream`](super::Video::open_stream) takes a stream.
///
/// ```
/// use std::time::Duration;
/// use stipple::video::StreamOptions;
///
/// let options = StreamOptions::new()
///     .duration(Duration::from_secs_f64(228.345)) // the playlist knows it
///     .separate_audio(true) // the sound is a rendition of its own
///     .ahead(Duration::from_secs(20));
/// assert_eq!(options.behind, Duration::from_secs(30));
/// ```
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamOptions {
    /// How long the stream is (`None` by default: unknown until
    /// [`VideoFeed::end`]). A segment doesn't say; the playlist does.
    /// Playback ends there, and nothing past it is asked for.
    pub duration: Option<Duration>,
    /// The sound comes as segments of its own, through
    /// [`VideoFeed::audio`] (`false` by default: it is the video segments'
    /// audio track, if they have one). Playback then waits for both.
    pub separate_audio: bool,
    /// How far past the position the fed data should reach: nearer its end
    /// than this, [`VideoFeed::on_need`] asks for more (10 s by default).
    /// Playback that ran dry carries on once this much (at most a second)
    /// is fed again.
    pub ahead: Duration,
    /// How much of what has played is kept, for seeking back without
    /// fetching it again (30 s by default). Older segments are let go of.
    pub behind: Duration,
}

impl Default for StreamOptions {
    fn default() -> Self {
        Self {
            duration: None,
            separate_audio: false,
            ahead: Duration::from_secs(10),
            behind: Duration::from_secs(30),
        }
    }
}

impl StreamOptions {
    /// An unknown length, the sound in the video's segments, 10 s ahead
    /// and 30 s behind kept.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set [`duration`](Self::duration).
    pub fn duration(mut self, duration: Duration) -> Self {
        self.duration = Some(duration);
        self
    }

    /// Set [`separate_audio`](Self::separate_audio).
    pub fn separate_audio(mut self, separate: bool) -> Self {
        self.separate_audio = separate;
        self
    }

    /// Set [`ahead`](Self::ahead).
    pub fn ahead(mut self, ahead: Duration) -> Self {
        self.ahead = ahead;
        self
    }

    /// Set [`behind`](Self::behind).
    pub fn behind(mut self, behind: Duration) -> Self {
        self.behind = behind;
        self
    }
}

/// One of a stream's inputs: its picture, or its sound when that comes on
/// its own ([`StreamOptions::separate_audio`]).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StreamTrack {
    /// The video segments (and their sound, unless it's separate).
    Video,
    /// The sound's own segments.
    Audio,
}

impl StreamTrack {
    pub(crate) fn index(self) -> usize {
        match self {
            Self::Video => 0,
            Self::Audio => 1,
        }
    }
}

/// What asks the app for data: the track, and where on the timeline to
/// fetch from.
pub(crate) type NeedFn = Box<dyn FnMut(StreamTrack, Duration) + Send>;

/// What a [`VideoFeed`] drives: the native player's segment store, or the
/// page's `MediaSource`.
pub(crate) trait FeedBackend: Send + Sync {
    fn init(&self, track: StreamTrack, bytes: Arc<[u8]>) -> Result<(), VideoError>;
    fn segment(&self, track: StreamTrack, at: Duration, bytes: Arc<[u8]>)
    -> Result<(), VideoError>;
    fn ts_segment(
        &self,
        track: StreamTrack,
        at: Duration,
        bytes: Arc<[u8]>,
    ) -> Result<(), VideoError>;
    fn discontinuity(&self, track: StreamTrack, sequence: u64);
    fn end(&self);
    fn on_need(&self, f: NeedFn);
}

/// The app's end of a stream it plays ([`Video::open_stream`](super::Video::open_stream)):
/// it hands over each track's init segment and media segments as it
/// fetches them (or its MPEG-TS segments and packed audio, which need no
/// init segment: [`TrackFeed::ts_segment`]), and hears where more is
/// needed. Clones share it; it can be used from any thread.
///
/// ```no_run
/// use std::time::Duration;
/// use stipple::video::{StreamOptions, StreamTrack, Video, VideoOptions};
///
/// # fn fetch(_: StreamTrack, _: Duration) -> (Duration, Vec<u8>) { unimplemented!() }
/// # let (video_init, audio_init): (Vec<u8>, Vec<u8>) = (vec![], vec![]);
/// let (video, feed) = Video::open_stream(
///     StreamOptions::new()
///         .duration(Duration::from_secs_f64(228.345))
///         .separate_audio(true),
///     VideoOptions::new().autoplay(true),
/// )
/// .unwrap();
/// feed.video().init(video_init).unwrap(); // ftyp + moov
/// feed.audio().init(audio_init).unwrap();
/// let f = feed.clone();
/// feed.on_need(move |track, from| {
///     // Playback nears the end of what was fed, or a seek landed outside
///     // it: fetch the segment that holds `from` (on a thread of the app's).
///     let f = f.clone();
///     std::thread::spawn(move || {
///         let (at, bytes) = fetch(track, from); // where it starts, moof + mdat
///         let _ = f.track(track).segment(at, bytes);
///     });
/// });
/// # drop(video);
/// ```
#[derive(Clone)]
pub struct VideoFeed {
    pub(crate) inner: Arc<dyn FeedBackend>,
}

impl fmt::Debug for VideoFeed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VideoFeed").finish_non_exhaustive()
    }
}

impl VideoFeed {
    /// The video segments' end.
    pub fn video(&self) -> TrackFeed {
        self.track(StreamTrack::Video)
    }

    /// The sound's own segments' end ([`StreamOptions::separate_audio`]).
    pub fn audio(&self) -> TrackFeed {
        self.track(StreamTrack::Audio)
    }

    /// `track`'s end: what [`on_need`](Self::on_need) names.
    pub fn track(&self, track: StreamTrack) -> TrackFeed {
        TrackFeed {
            feed: self.inner.clone(),
            track,
        }
    }

    /// Hear where data is needed, replacing the last callback: `track`
    /// needs what starts at (or holds) `from`, because playback is nearer
    /// the end of what was fed than [`StreamOptions::ahead`], a seek
    /// landed where nothing was fed, or playback waits for it
    /// ([`VideoStatus::Buffering`](super::VideoStatus::Buffering): asked
    /// at once, however far `ahead` is). Each place is asked for once (a fetch
    /// that fails is the app's to try again); nothing at or past the end is
    /// asked for.
    ///
    /// It's called on the player's thread (the page's on the web): hand the
    /// fetch to a thread of the app's and return. Feeding the first segment
    /// is the app's own doing; asking starts once the callback is set.
    pub fn on_need(&self, f: impl FnMut(StreamTrack, Duration) + Send + 'static) {
        self.inner.on_need(Box::new(f));
    }

    /// No segments come after the last one fed (of each track): playback
    /// ends where they end. Segments can still be fed again before that
    /// (a seek back to what was let go of).
    pub fn end(&self) {
        self.inner.end();
    }
}

/// One track's end of a [`VideoFeed`]: its init segment, then its media
/// segments (or its MPEG-TS segments, or packed audio, alone).
#[derive(Clone)]
pub struct TrackFeed {
    feed: Arc<dyn FeedBackend>,
    track: StreamTrack,
}

impl fmt::Debug for TrackFeed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TrackFeed")
            .field("track", &self.track)
            .finish_non_exhaustive()
    }
}

impl TrackFeed {
    /// Which track this is.
    pub fn track(&self) -> StreamTrack {
        self.track
    }

    /// The track's init segment (fragmented MP4: `ftyp` and `moov`), which
    /// the segments fed after it are read with. Another one, for the same
    /// timeline, switches rendition (another bitrate or codec): the
    /// segments fed after it are of the new one, and the player opens a
    /// decoder for it where they begin.
    ///
    /// [`VideoError::Unsupported`] for a codec this build or browser can't
    /// play (nothing changes: feed another rendition's),
    /// [`VideoError::Decode`] for what isn't an init segment.
    pub fn init(&self, bytes: impl Into<Arc<[u8]>>) -> Result<(), VideoError> {
        self.feed.init(self.track, bytes.into())
    }

    /// A media segment (`moof` and `mdat`, after a `styp` or not) of the
    /// last init's rendition, starting at `at` on the stream's timeline:
    /// the playlist's time of its first frame. The first segment fed (of
    /// either track, of each [`discontinuity`](Self::discontinuity)) sets
    /// where the segments' own times fall on the timeline; the others go by
    /// their own times from there, so the picture and the sound stay as
    /// they were muxed. (One whose own time is more than 10 s from `at`
    /// goes where `at` says.) A segment over others of the track (a better
    /// rendition, fed again ahead of playback) takes their place.
    pub fn segment(&self, at: Duration, bytes: impl Into<Arc<[u8]>>) -> Result<(), VideoError> {
        self.feed.segment(self.track, at, bytes.into())
    }

    /// A media segment of an HLS playlist without `EXT-X-MAP`, starting at
    /// `at` on the stream's timeline, placed as [`segment`](Self::segment)
    /// places them: MPEG-TS (H.264, HEVC or MPEG-2, and AAC, MP3, AC-3 or
    /// E-AC-3), or the sound's packed audio (an `.aac`, `.mp3`, `.ac3` or
    /// `.ec3` segment: the codec's frames after an ID3 tag whose
    /// `com.apple.streaming.transportStreamTimestamp` places them). It
    /// needs no init segment: its codec settings are its own (its
    /// parameter sets or sequence header, its sound's frame headers; one
    /// without parameter sets, which doesn't start a GOP, has the last
    /// segment's), and settings unlike the last segment's switch rendition
    /// where it begins, as another [`init`](Self::init) would. The video's
    /// segments carry their sound (where it's one of those codecs) unless
    /// [`StreamOptions::separate_audio`] is on; then the sound's segments
    /// may be MPEG-TS or packed audio, and the video's sound is left out
    /// of them.
    ///
    /// It's remuxed into fragmented MP4 in Rust, and played as that:
    /// natively, and on the web, where Media Source Extensions take neither
    /// (there with the `video` feature, which brings the MPEG-TS demuxer).
    /// Natively AC-3 and E-AC-3 don't decode: in the video's segments the
    /// picture plays without them ([`VideoSound::Silent`](super::VideoSound::Silent)
    /// says why). A browser that refuses the video's sound has its
    /// picture alone.
    ///
    /// [`VideoError::Unsupported`] for a codec this build or browser can't
    /// play, or on the web without the `video` feature;
    /// [`VideoError::Decode`] for what is neither, has no picture (the
    /// video's) or sound (the sound's), has no parameter sets with none fed
    /// before, or is packed audio without its timestamp.
    ///
    /// ```no_run
    /// use std::time::Duration;
    /// use stipple::video::{StreamOptions, Video, VideoOptions};
    ///
    /// # fn fetch(_: usize) -> (Duration, Vec<u8>) { unimplemented!() }
    /// let (video, feed) = Video::open_stream(
    ///     StreamOptions::new().duration(Duration::from_secs(60)),
    ///     VideoOptions::new().autoplay(true),
    /// )
    /// .unwrap();
    /// // A playlist without `EXT-X-MAP`: its first segment, and where it
    /// // starts (the `EXTINF` durations before it).
    /// let (at, bytes) = fetch(0);
    /// feed.video().ts_segment(at, bytes).unwrap();
    /// # drop(video);
    /// ```
    pub fn ts_segment(&self, at: Duration, bytes: impl Into<Arc<[u8]>>) -> Result<(), VideoError> {
        self.feed.ts_segment(self.track, at, bytes.into())
    }

    /// The segments fed after this belong to discontinuity `sequence` (HLS:
    /// the playlist's `EXT-X-DISCONTINUITY-SEQUENCE` plus the
    /// discontinuities before them; a DASH period's number): their times
    /// start afresh, placed by the first of them fed (of either track) at
    /// its `at`. The segments before any call are of discontinuity 0.
    pub fn discontinuity(&self, sequence: u64) {
        self.feed.discontinuity(self.track, sequence);
    }
}

/// Slack between two spans that still count as one: timelines rounded
/// differently, a frame missing.
pub(crate) const JOIN: i64 = 200_000_000;

/// A segment whose own time is further than this from where the app says it
/// starts goes where the app says (a discontinuity it didn't mark).
const FAR: i64 = 10_000_000_000;

pub(crate) fn ns(d: Duration) -> i64 {
    i64::try_from(d.as_nanos()).unwrap_or(i64::MAX)
}

/// A timeline time as a duration (before zero: zero).
pub(crate) fn dur(ns: i64) -> Duration {
    Duration::from_nanos(ns.max(0) as u64)
}

/// A span of the timeline, `[start, end)`.
pub(crate) type Span = (i64, i64);

/// `spans` sorted and joined where they overlap or are within [`JOIN`].
pub(crate) fn merge(mut spans: Vec<Span>) -> Vec<Span> {
    spans.retain(|s| s.1 > s.0);
    spans.sort_unstable();
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    for (start, end) in spans {
        match out.last_mut() {
            Some(last) if start <= last.1.saturating_add(JOIN) => last.1 = last.1.max(end),
            _ => out.push((start, end)),
        }
    }
    out
}

/// The end of the merged span `at` is in (or [`JOIN`] before), if any.
pub(crate) fn run_end(spans: &[Span], at: i64) -> Option<i64> {
    spans
        .iter()
        .find(|s| s.0.saturating_sub(JOIN) <= at && at < s.1)
        .map(|s| s.1)
}

/// Where both merged lists have something.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))] // (the native player's)
pub(crate) fn intersect(a: &[Span], b: &[Span]) -> Vec<Span> {
    let mut out = Vec::new();
    for x in a {
        for y in b {
            let (s, e) = (x.0.max(y.0), x.1.min(y.1));
            if e > s {
                out.push((s, e));
            }
        }
    }
    merge(out)
}

/// The spans as the API gives them.
pub(crate) fn ranges(spans: &[Span]) -> Vec<std::ops::Range<Duration>> {
    spans.iter().map(|s| dur(s.0)..dur(s.1)).collect()
}

/// Whether what's fed runs on from `at` to `to` (or there's nothing left
/// to play: `to` at or before `at`).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))] // (the native player's)
pub(crate) fn covered(spans: &[Span], at: i64, to: i64) -> bool {
    to <= at || run_end(spans, at).is_some_and(|e| e >= to.saturating_sub(JOIN))
}

/// Where a track needs data from, playback being at `position`: there,
/// when nothing fed holds it (and it's before `end`, the stream's); the
/// end of what holds it, when that's nearer than `ahead` and not within
/// [`JOIN`] of `end` (a last segment that ends a little short of the
/// playlist's duration leaves nothing to ask for).
pub(crate) fn wanted(spans: &[Span], position: i64, ahead: i64, end: Option<i64>) -> Option<i64> {
    match run_end(spans, position) {
        None => end.is_none_or(|e| position < e).then_some(position.max(0)),
        Some(e) => (e.saturating_sub(position) < ahead
            && end.is_none_or(|end| e < end.saturating_sub(JOIN)))
        .then_some(e),
    }
}

/// How much is fed again past the position before playback that ran dry
/// carries on: a second, or what the app keeps ahead if that's less.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))] // (the native player's)
pub(crate) fn resume(options: &StreamOptions) -> i64 {
    ns(options.ahead.min(Duration::from_secs(1)))
}

/// Where segments go on the timeline: an offset from their own times, per
/// discontinuity, set by the first segment of each.
#[derive(Debug, Default)]
pub(crate) struct Timeline {
    offsets: HashMap<u64, i64>,
}

impl Timeline {
    /// The offset for a segment of discontinuity `epoch` whose first
    /// sample decodes at `first` (its own time) and which the app says
    /// starts at `at`.
    pub(crate) fn place(&mut self, epoch: u64, at: i64, first: i64) -> i64 {
        let fresh = at.saturating_sub(first);
        match self.offsets.get(&epoch) {
            Some(&o) if first.saturating_add(o).abs_diff(at) <= FAR as u64 => o,
            _ => {
                self.offsets.insert(epoch, fresh);
                fresh
            }
        }
    }
}

/// The app's callback and what it was asked, shared by the native store
/// and the web's feed.
#[derive(Default)]
pub(crate) struct Asking {
    f: Mutex<Option<NeedFn>>,
    asked: Mutex<[Option<i64>; 2]>,
}

impl Asking {
    /// Let go of the callback (the video is closed): it may hold the feed,
    /// which holds this.
    pub(crate) fn clear(&self) {
        let f = self.f.lock().unwrap_or_else(|e| e.into_inner()).take();
        drop(f);
    }

    pub(crate) fn set(&self, f: NeedFn) {
        *self.f.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
        // Asked again, now that someone hears.
        *self.asked.lock().unwrap_or_else(|e| e.into_inner()) = [None; 2];
    }

    /// Ask for `track` from `from`, unless that was asked last or nobody
    /// hears. Not with a lock of the stream's held: the callback may feed.
    pub(crate) fn ask(&self, track: StreamTrack, from: i64) {
        let mut f = {
            let Some(f) = self.f.lock().unwrap_or_else(|e| e.into_inner()).take() else {
                return;
            };
            let mut asked = self.asked.lock().unwrap_or_else(|e| e.into_inner());
            if asked[track.index()] == Some(from) {
                // Not this time: put it back.
                drop(asked);
                self.put_back(f);
                return;
            }
            asked[track.index()] = Some(from);
            f
        };
        f(track, dur(from));
        self.put_back(f);
    }

    fn put_back(&self, f: NeedFn) {
        let mut slot = self.f.lock().unwrap_or_else(|e| e.into_inner());
        // (Unless the callback set another meanwhile.)
        if slot.is_none() {
            *slot = Some(f);
        }
    }
}
