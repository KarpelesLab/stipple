//! Video in a browser: the file plays in a hidden `<video>` the page holds
//! (a Blob URL of its bytes), which the browser decodes, in hardware where
//! it can, and whose sound the browser plays (at the video's volume, unless
//! muted), keeping the two together itself. A browser only lets a page
//! start sound once the user has interacted with it: a video it won't play
//! with sound plays muted, and says so. Each new frame is the `<video>` itself as an external
//! image ([`ExternalImage::web`]): WebGPU imports it
//! (`importExternalTexture`), WebGL2 hands it to `texImage2D`, the software
//! renderer draws it into a 2D canvas and reads it back. Everything runs on
//! the page's thread.
//!
//! A stream the app feeds ([`Video::open_stream`](super::Video::open_stream))
//! plays the same way, its `<video>`'s source a `MediaSource` (Media Source
//! Extensions): a `SourceBuffer` per track takes the init segments
//! (`changeType` for another codec) and the media segments, each placed by
//! its `timestampOffset`, and says what it holds, from which the app is
//! asked for more. What plays is what `MediaSource.isTypeSupported` says,
//! for the codecs named from the init segment. MPEG-TS segments, which no
//! `SourceBuffer` takes, are remuxed into fragmented MP4 first (with the
//! `video` feature, which brings the MPEG-TS demuxer).
//!
//! The page script (`web/stipple.js`) implements the imports; see the table
//! in [`backend::web`](crate::platform::backend::web).

use super::mp4box::{self, Kind};
use super::stream::{
    Asking, FeedBackend, NeedFn, Span, StreamOptions, StreamTrack, Timeline, merge, ns, ranges,
    wanted,
};
use super::tracks::{self, AudioTrack};
use super::{Shared, VideoError, VideoFrame, VideoOptions, VideoSound, VideoStatus};
use crate::geometry::PhysicalSize;
use crate::platform::backend::web as js;
use crate::render::ExternalImage;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The open videos, by the id the page knows them by.
static OPEN: Mutex<Option<HashMap<u32, Arc<Shared>>>> = Mutex::new(None);

/// The audio language a video's options asked for, until the page has
/// listed its tracks and the one in it was chosen.
static LANGUAGE: Mutex<Option<HashMap<u32, String>>> = Mutex::new(None);
static NEXT: AtomicU32 = AtomicU32::new(1);

fn shared(id: u32) -> Option<Arc<Shared>> {
    OPEN.lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()?
        .get(&id)
        .cloned()
}

pub(super) fn open(bytes: &[u8], shared: Arc<Shared>, options: &VideoOptions) -> u32 {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    {
        let mut st = shared.lock();
        st.decoder = "browser";
        st.sound = VideoSound::Plays {
            codec: "browser".into(),
        };
    }
    OPEN.lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(id, shared);
    if let Some(language) = &options.language {
        LANGUAGE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(id, language.as_str().to_owned());
    }
    js::video_open(id, bytes, options.autoplay, options.looping, options.muted);
    if options.rate.0 != 1.0 {
        js::video_rate(id, f64::from(options.rate.0));
    }
    id
}

pub(super) fn close(id: u32) {
    if let Some(map) = OPEN.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        map.remove(&id);
    }
    if let Some(map) = LANGUAGE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        map.remove(&id);
    }
    let feed = FEEDS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_mut()
        .and_then(|map| map.remove(&id));
    if let Some(feed) = feed {
        // Its callback may hold the feed.
        feed.asking.clear();
    }
    js::video_close(id);
}

pub(super) fn play(id: u32, on: bool) {
    js::video_play(id, on);
}

pub(super) fn seek(id: u32, at: Duration) {
    if let Some(shared) = shared(id) {
        let mut st = shared.lock();
        if st.stream {
            // Where it goes, until the page shows a frame there.
            st.target = Some(at);
        }
    }
    js::video_seek(id, at.as_secs_f64());
    check(id);
}

pub(super) fn set_looping(id: u32, on: bool) {
    js::video_loop(id, on);
}

pub(super) fn set_muted(id: u32, on: bool) {
    js::video_mute(id, on);
}

pub(super) fn set_volume(id: u32, volume: f32) {
    js::video_volume(id, f64::from(volume.clamp(0.0, 1.0)));
}

pub(super) fn set_rate(id: u32, rate: f32) {
    js::video_rate(id, f64::from(rate));
}

/// Enable the `<video>`'s audio track `index` (of `audioTracks`).
pub(super) fn set_audio_track(id: u32, index: usize) -> Result<(), VideoError> {
    let index32 = u32::try_from(index).unwrap_or(u32::MAX);
    if !js::video_audio_track(id, index32) {
        return Err(VideoError::Unsupported(
            "this browser doesn't let a page choose a video's audio track \
             (`audioTracks`: Safari has it; Chrome and Firefox behind a flag)"
                .into(),
        ));
    }
    if let Some(shared) = shared(id) {
        shared.lock().audio_track = Some(index);
    }
    Ok(())
}

/// The `<video>` of video `id` lists `text`'s audio tracks (its
/// `audioTracks`): a line each, `enabled`, `language`, `label` and `kind`
/// apart by tabs. A stream's sound is described by its init segment
/// instead.
pub(crate) fn audio_tracks(id: u32, text: &str) {
    let Some(shared) = shared(id) else {
        return;
    };
    let mut list = Vec::new();
    let mut enabled = None;
    for line in text.lines() {
        let mut f = line.split('\t');
        let on = f.next() == Some("1");
        let mut track = AudioTrack::new(None);
        track.language = tracks::tagged(f.next());
        track.label = f.next().and_then(tracks::label);
        track.default = on;
        if on && enabled.is_none() {
            enabled = Some(list.len());
        }
        list.push(track);
    }
    if shared.lock().stream {
        return;
    }
    // The language the options asked for, once the tracks are known.
    let wanted = LANGUAGE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_mut()
        .and_then(|map| map.remove(&id));
    if let Some(wanted) = wanted
        && let Some(chosen) = tracks::choose(&list, Some(&wanted))
        && enabled != Some(chosen)
        && js::video_audio_track(id, u32::try_from(chosen).unwrap_or(u32::MAX))
    {
        enabled = Some(chosen);
        for (i, t) in list.iter_mut().enumerate() {
            t.default = i == chosen;
        }
    }
    let mut st = shared.lock();
    st.track_sounds = list
        .iter()
        .map(|_| VideoSound::Plays {
            codec: "browser".into(),
        })
        .collect();
    st.audio_track = enabled.or((!list.is_empty()).then_some(0));
    st.audio_tracks = list;
}

/// Say stream video `id`'s sound is the audio track `bytes` (an init
/// segment) carries, as the browser takes it.
fn describe(id: u32, bytes: &[u8]) {
    let Some(said) =
        mp4box::init_tracks(bytes).and_then(|t| t.into_iter().find(|t| t.kind == Kind::Audio))
    else {
        return;
    };
    let mut track = AudioTrack::new(
        said.codec
            .as_deref()
            .and_then(mp4box::audio_codec)
            .map(str::to_owned),
    );
    track.language = tracks::tagged(said.language.as_deref());
    track.label = said.name.as_deref().and_then(tracks::label);
    track.channels = said.channels;
    track.sample_rate = said.sample_rate;
    track.default = true;
    if let Some(shared) = shared(id) {
        let mut st = shared.lock();
        st.audio_tracks = vec![track];
        st.track_sounds = vec![st.sound.clone()];
        st.audio_track = Some(0);
    }
}

/// The page muted video `id` (the browser wouldn't play its sound without
/// the user's doing), or unmuted it.
pub(crate) fn muted(id: u32, muted: bool) {
    if let Some(shared) = shared(id) {
        shared.lock().muted = muted;
    }
}

/// Video `id`'s header: its size and duration (negative: unknown).
pub(crate) fn meta(id: u32, width: u32, height: u32, seconds: f64) {
    let Some(shared) = shared(id) else {
        return;
    };
    let mut st = shared.lock();
    st.size = PhysicalSize::new(width, height);
    if seconds.is_finite() && seconds >= 0.0 {
        st.duration = Some(Duration::from_secs_f64(seconds));
    }
}

/// Video `id` shows a frame: its `<video>`, the page's source `source`.
pub(crate) fn frame(id: u32, source: u32, width: u32, height: u32, seconds: f64, paused: bool) {
    let Some(shared) = shared(id) else {
        return;
    };
    let size = PhysicalSize::new(width, height);
    {
        let mut st = shared.lock();
        st.size = size;
        st.seek = None;
        st.target = None;
        st.playing = !paused;
    }
    shared.show(VideoFrame {
        timestamp: Duration::from_secs_f64(seconds.max(0.0)),
        image: Arc::new(ExternalImage::web(source, size, false)),
    });
    shared.set_status(if paused {
        VideoStatus::Paused
    } else {
        VideoStatus::Playing
    });
    check(id);
}

/// Video `id` reached its end.
pub(crate) fn ended(id: u32) {
    if let Some(shared) = shared(id) {
        shared.lock().playing = false;
        shared.set_status(VideoStatus::Ended);
    }
}

/// Video `id` couldn't be played: `code` is `MediaError.code`.
pub(crate) fn failed(id: u32, code: u32) {
    if let Some(shared) = shared(id) {
        shared.set_status(VideoStatus::Failed(match code {
            3 => VideoError::Decode("the browser couldn't decode the video".into()),
            4 => VideoError::Unsupported("a format this browser doesn't play".into()),
            _ => VideoError::Io("the browser couldn't read the video".into()),
        }));
    }
}

/// The page waits for data to play on (`waiting`): a stream's
/// `MediaSource` hasn't been fed far enough.
pub(crate) fn waiting(id: u32) {
    let Some(shared) = shared(id) else {
        return;
    };
    let wait = {
        let st = shared.lock();
        st.playing && !matches!(st.status, VideoStatus::Ended | VideoStatus::Failed(_))
    };
    if wait {
        shared.set_status(VideoStatus::Buffering);
    }
    check(id);
}

/// What a stream's `SourceBuffer` `track` holds now (2: the `<video>`'s
/// own, where all of them have data): `bytes` is pairs of little-endian
/// `f64` seconds, start and end. The `<video>` is at `seconds`.
pub(crate) fn buffered(id: u32, track: u32, seconds: f64, bytes: &[u8]) {
    let spans: Vec<Span> = bytes
        .as_chunks::<16>()
        .0
        .iter()
        .map(|c| {
            let f = |b: &[u8]| f64::from_le_bytes(b.try_into().unwrap_or([0; 8]));
            let s = |secs: f64| (secs.max(0.0) * 1e9).min(i64::MAX as f64) as i64;
            (s(f(&c[..8])), s(f(&c[8..])))
        })
        .collect();
    let spans = merge(spans);
    if let Some(feed) = feed(id)
        && seconds.is_finite()
    {
        feed.st.lock().unwrap_or_else(|e| e.into_inner()).position =
            Some((seconds.max(0.0) * 1e9) as i64);
    }
    if track == 2 {
        if let Some(shared) = shared(id) {
            shared.lock().buffered = ranges(&spans);
        }
        return;
    }
    if let Some(feed) = feed(id)
        && let Some(i) = [0usize, 1].into_iter().find(|&i| i as u32 == track)
    {
        let mut st = feed.st.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&(_, end)) = spans.last() {
            st.reach[i] = Some(st.reach[i].map_or(end, |r| r.max(end)));
        }
        st.spans[i] = spans;
    }
    check(id);
}

/// The open streams, by the id the page knows their `<video>` by.
static FEEDS: Mutex<Option<HashMap<u32, Arc<WebFeed>>>> = Mutex::new(None);

fn feed(id: u32) -> Option<Arc<WebFeed>> {
    FEEDS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()?
        .get(&id)
        .cloned()
}

/// Ask the app for what stream `id` needs, from where it stands.
fn check(id: u32) {
    let (Some(feed), Some(shared)) = (feed(id), shared(id)) else {
        return;
    };
    // A seek the app asked for, else where the `<video>` said it is (its
    // own seeks too: a loop's), else its frame's time.
    let (target, frame) = {
        let st = shared.lock();
        (st.target, st.frame.as_ref().map(|f| f.timestamp))
    };
    let said = feed.st.lock().unwrap_or_else(|e| e.into_inner()).position;
    let position = target.map(ns).or(said).or(frame.map(ns)).unwrap_or(0);
    feed.check(position);
}

/// A stream the page plays: its `MediaSource`, a `SourceBuffer` per track
/// (the video's, and the sound's when it's separate), fed what the app
/// feeds, each media segment placed on the timeline by its
/// `timestampOffset`.
pub(super) struct WebFeed {
    id: u32,
    options: StreamOptions,
    st: Mutex<WebFeedState>,
    asking: Asking,
    /// The MPEG-TS segments fed, remuxed into fragmented MP4.
    #[cfg(feature = "video")]
    ts: super::stream::ts::TsFeed,
}

#[derive(Default)]
struct WebFeedState {
    /// Each track's own track (video, audio) in its init segment: its id
    /// and timescale, which its segments' `tfdt` is in.
    main: [Option<(u32, u32)>; 2],
    epoch: [u64; 2],
    timeline: Timeline,
    /// What each `SourceBuffer` holds, as the page last said.
    spans: [Vec<Span>; 2],
    /// The furthest end each has held.
    reach: [Option<i64>; 2],
    ended: bool,
    /// Where the `<video>` last said it is.
    position: Option<i64>,
}

impl WebFeed {
    fn tracks(&self) -> &'static [StreamTrack] {
        if self.options.separate_audio {
            &[StreamTrack::Video, StreamTrack::Audio]
        } else {
            &[StreamTrack::Video]
        }
    }

    fn check(&self, position: i64) {
        let asks: Vec<(StreamTrack, i64)> = {
            let st = self.st.lock().unwrap_or_else(|e| e.into_inner());
            let ahead = ns(self.options.ahead);
            self.tracks()
                .iter()
                .filter_map(|&track| {
                    let i = track.index();
                    let said = st.ended.then(|| st.reach[i]).flatten();
                    let end = match (said, self.options.duration.map(ns)) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (a, b) => a.or(b),
                    };
                    wanted(&st.spans[i], position, ahead, end).map(|from| (track, from))
                })
                .collect()
        };
        for (track, from) in asks {
            self.asking.ask(track, from);
        }
    }
}

impl FeedBackend for WebFeed {
    fn init(&self, track: StreamTrack, bytes: Arc<[u8]>) -> Result<(), VideoError> {
        #[cfg(feature = "video")]
        self.ts.forget(track);
        if track == StreamTrack::Audio && !self.options.separate_audio {
            return Err(VideoError::Unsupported(
                "this stream's sound is in its video segments \
                 (StreamOptions::separate_audio is off)"
                    .into(),
            ));
        }
        let tracks = mp4box::init_tracks(&bytes)
            .ok_or_else(|| VideoError::Decode("not an init segment (no `moov` box)".into()))?;
        let own = if track == StreamTrack::Video {
            Kind::Video
        } else {
            Kind::Audio
        };
        let main = tracks
            .iter()
            .find(|t| t.kind == own)
            .ok_or_else(|| VideoError::Decode(format!("no {own:?} track in this init segment")))?;
        let kinds: &[Kind] = match (track, self.options.separate_audio) {
            (StreamTrack::Video, false) => &[Kind::Video, Kind::Audio],
            (StreamTrack::Video, true) => &[Kind::Video],
            _ => &[Kind::Audio],
        };
        let mime = mp4box::mime(&tracks, kinds).ok_or_else(|| {
            VideoError::Unsupported("a codec Stipple can't name to the browser".into())
        })?;
        if !js::video_stream_init(self.id, track.index() as u32, &mime, &bytes) {
            return Err(VideoError::Unsupported(format!(
                "{mime}: this browser doesn't play it"
            )));
        }
        self.st.lock().unwrap_or_else(|e| e.into_inner()).main[track.index()] =
            Some((main.id, main.timescale.max(1)));
        if kinds.contains(&Kind::Audio) {
            describe(self.id, &bytes);
        }
        Ok(())
    }

    fn segment(
        &self,
        track: StreamTrack,
        at: Duration,
        bytes: Arc<[u8]>,
    ) -> Result<(), VideoError> {
        let i = track.index();
        let offset = {
            let mut st = self.st.lock().unwrap_or_else(|e| e.into_inner());
            let (id, timescale) = st.main[i].ok_or_else(|| {
                VideoError::Decode("a segment fed before its track's init segment".into())
            })?;
            let decode = mp4box::decode_time(&bytes, id).ok_or_else(|| {
                VideoError::Decode("not a media segment of the track (no `tfdt` for it)".into())
            })?;
            let first = (i128::from(decode) * 1_000_000_000 / i128::from(timescale))
                .min(i128::from(i64::MAX)) as i64;
            let epoch = st.epoch[i];
            st.timeline.place(epoch, ns(at), first)
        };
        js::video_stream_append(self.id, i as u32, offset as f64 / 1e9, &bytes);
        Ok(())
    }

    #[cfg(feature = "video")]
    fn ts_segment(
        &self,
        track: StreamTrack,
        at: Duration,
        bytes: Arc<[u8]>,
    ) -> Result<(), VideoError> {
        self.ts
            .feed(self, track, at, bytes, self.options.separate_audio)
    }

    #[cfg(not(feature = "video"))]
    fn ts_segment(&self, _: StreamTrack, _: Duration, _: Arc<[u8]>) -> Result<(), VideoError> {
        Err(VideoError::Unsupported(
            "MPEG-TS segments on the web need Stipple's `video` feature, \
             which remuxes them into fragmented MP4"
                .into(),
        ))
    }

    fn discontinuity(&self, track: StreamTrack, sequence: u64) {
        self.st.lock().unwrap_or_else(|e| e.into_inner()).epoch[track.index()] = sequence;
    }

    fn end(&self) {
        self.st.lock().unwrap_or_else(|e| e.into_inner()).ended = true;
        js::video_stream_end(self.id);
    }

    fn on_need(&self, f: NeedFn) {
        self.asking.set(f);
        check(self.id);
    }
}

/// Play a stream as video `id`, through the page's Media Source
/// Extensions.
pub(super) fn open_stream(
    shared: Arc<Shared>,
    options: &VideoOptions,
    stream: &StreamOptions,
) -> Result<(u32, Arc<dyn FeedBackend>), VideoError> {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    {
        let mut st = shared.lock();
        st.decoder = "browser";
        st.stream = true;
        st.duration = stream.duration;
        st.sound = VideoSound::Plays {
            codec: "browser".into(),
        };
    }
    let duration = stream.duration.map_or(-1.0, |d| d.as_secs_f64());
    let opened = js::video_stream_open(
        id,
        options.autoplay,
        options.looping,
        options.muted,
        duration,
        stream.separate_audio,
        stream.behind.as_secs_f64(),
    );
    if !opened {
        return Err(VideoError::Unsupported(
            "this browser has no Media Source Extensions".into(),
        ));
    }
    if options.rate.0 != 1.0 {
        js::video_rate(id, f64::from(options.rate.0));
    }
    OPEN.lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(id, shared);
    let feed = Arc::new(WebFeed {
        id,
        options: *stream,
        st: Mutex::new(WebFeedState::default()),
        asking: Asking::default(),
        #[cfg(feature = "video")]
        ts: Default::default(),
    });
    FEEDS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(id, feed.clone());
    Ok((id, feed))
}
