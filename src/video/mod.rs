//! Video playback: a file's frames decoded (in hardware where the platform
//! can) and drawn by the renderer, on the GPU without a copy where the
//! decoder's buffers can be imported.
//!
//! ```no_run
//! use stipple::prelude::*;
//! use stipple::video::{Video, VideoOptions, video_view};
//!
//! struct State {
//!     video: Video,
//! }
//!
//! fn view(state: &State, cx: &mut Cx<State>) -> Element {
//!     let video = state.video.clone();
//!     column(vec![
//!         video_view(cx, &state.video),
//!         button(cx, "Play / pause").on_tap(cx, move |_| {
//!             if video.is_playing() { video.pause() } else { video.play() }
//!         }),
//!     ])
//! }
//!
//! let video = Video::open_file("clip.mp4", VideoOptions::new().autoplay(true)).unwrap();
//! # let _ = State { video };
//! ```
//!
//! - [`Video::open`] (bytes) and [`Video::open_file`] open a video and show
//!   its first frame; [`play`](Video::play), [`pause`](Video::pause),
//!   [`seek`](Video::seek) and [`set_looping`](Video::set_looping) control it
//!   from any thread.
//! - Its sound plays through [`stipple::audio`](crate::audio):
//!   [`set_volume`](Video::set_volume) and [`set_muted`](Video::set_muted)
//!   turn it down or off, [`Video::sound`] says whether the file's audio
//!   track plays. While it does, frames are shown against what has been
//!   heard, so the picture follows the sound.
//! - [`set_playback_rate`](Video::set_playback_rate) plays it faster or
//!   slower (0.25 to 4 times), its sound at its own pitch.
//!   [`Video::audio_tracks`] lists its audio tracks (language, name,
//!   codec, channels), [`set_audio_track`](Video::set_audio_track) switches
//!   from one to another, and [`VideoOptions::audio_language`] picks the
//!   one to start with.
//! - [`video_view`] is the element that shows it: the current frame,
//!   letterboxed in the element's box, repainted by itself as frames come
//!   (without the view being rebuilt).
//! - [`Video::frame`] is the current frame as a [`VideoFrame`]: an
//!   [`ExternalImage`] to draw with
//!   [`Scene::draw_external`](crate::render::Scene::draw_external), or to
//!   show in a viewport. [`Video::on_frame`] hears each frame as it's shown.
//! - [`Video::open_stream`] plays a stream the app feeds segment by segment
//!   (fragmented MP4: HLS's and DASH's CMAF renditions; or older HLS's
//!   MPEG-TS), each track's init segment and media segments through a
//!   [`VideoFeed`]; it asks for what's missing ([`VideoFeed::on_need`]),
//!   says [`VideoStatus::Buffering`] while it waits, and [`Video::buffered`]
//!   how far what's fed goes. On the web the segments go to the browser
//!   through Media Source Extensions.
//! - [`Video::set_subtitles`] shows [`Subtitles`] over its views: an SRT
//!   or WebVTT file read with [`Subtitles::parse`] (the `subtitles`
//!   feature, which `video` turns on), or the app's own cues;
//!   [`Video::subtitle_tracks`] lists the file's own text tracks and
//!   [`Video::set_subtitle_track`] shows one. The view draws the cues active
//!   at the frame showing ([`VideoView`] sets their [`SubtitleLook`]) and
//!   gives them to screen readers. With the `ass` feature an ASS or SSA
//!   script (`AssSubtitles`), and a Matroska file's ASS or SSA track in
//!   the fonts attached to it, are typeset over the picture as they're
//!   written instead.
//!
//! | | Containers | Decoded by | Frames |
//! |---|---|---|---|
//! | macOS, iOS | MP4, Matroska | H.264, HEVC; AV1 (Apple's M3, A17 Pro and later) and VP9 (the system's decoder, macOS 11, iOS 26.2): VideoToolbox (hardware) | the decoder's `CVPixelBuffer` as an `IOSurface` (NV12), drawn by Metal without a copy |
//! | Linux | MP4, Matroska | H.264, HEVC, AV1 and VP9: VA-API (hardware) | read back from the decoder's surface once, drawn as an image |
//! | Windows | MP4, Matroska | H.264, HEVC, VP9; AV1 with the AV1 Video Extension: Media Foundation (DXVA on a GPU, else software) | a shared NV12 texture (a 10-bit stream's P010) while Direct3D 11 draws, else an image |
//! | Android | MP4, Matroska | H.264, HEVC, AV1 and VP9, as the device has them: `MediaCodec` | the decoder's `AHardwareBuffer` while the GPU renderer imports it, else an image |
//! | everywhere native | MP4, Matroska | software (oxideav): MPEG-1/2; H.264, HEVC, AV1 and VP9 with the `h264`, `hevc`, `av1` and `vp9` features, where the platform's decoder is missing or refuses the stream (at the start or partway) | an image |
//! | Web | what the browser plays | the browser, in a `<video>` | the `<video>` itself, imported by WebGPU or WebGL2 |
//!
//! Decoding natively needs the `video` feature (oxideav's MP4 and Matroska
//! demuxers, its MPEG-1/2 decoder and its VA-API bridge; VideoToolbox,
//! Media Foundation and `MediaCodec` are loaded at run time); without it,
//! [`Video::open`] says [`VideoError::Unsupported`] except on the web. The
//! `h264`, `hevc`, `av1` and `vp9` features add oxideav's software decoders
//! for those codecs (each a large crate to compile). The audio track plays
//! where it is PCM or, with the `audio` feature too, Vorbis, Opus, MP3, FLAC
//! or AAC (HE-AAC and HE-AAC v2 included); without it the track is left
//! silent, the picture playing on. See `docs/video.md`.

// (The web reads init and media segments itself; natively oxideav does,
// but for an offset a segment's `tfhd` may state.)
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
mod mp4box;
#[cfg_attr(not(any(feature = "video", target_arch = "wasm32")), allow(dead_code))]
mod stream;
mod subtitles;
#[cfg_attr(not(any(feature = "video", target_arch = "wasm32")), allow(dead_code))]
mod tracks;
mod view;
// Images over the picture: an ASS script's events (picture subtitles would
// come the same way).
#[cfg(feature = "ass")]
mod overlay;
#[cfg(feature = "ass")]
mod typeset;

#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
mod fed;
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
mod fed_sound;
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
mod fragment;
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
mod handover;
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
mod light;
#[cfg(all(feature = "video", target_os = "android"))]
#[allow(unsafe_code)]
mod mediacodec;
#[cfg(all(feature = "video", target_os = "windows"))]
#[allow(unsafe_code)]
mod mf;
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
// For the hardware decoders, which static fullrust builds have none of.
#[cfg_attr(target_os = "fullrust", allow(dead_code))]
mod nal;
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
mod nv12;
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
mod player;
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
mod records;
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
mod soft;
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
mod sound;
#[cfg(all(feature = "video", target_os = "linux"))]
#[allow(unsafe_code)]
mod vaapi;
#[cfg(all(feature = "video", any(target_os = "macos", target_os = "ios")))]
#[allow(unsafe_code)]
mod vt;
#[cfg(target_arch = "wasm32")]
pub(crate) mod web;

#[cfg(all(test, feature = "video", not(target_arch = "wasm32")))]
mod sound_tests;
#[cfg(all(test, feature = "video", not(target_arch = "wasm32")))]
mod stream_tests;
#[cfg(all(test, feature = "video", not(target_arch = "wasm32")))]
mod tests;

pub use stream::{StreamOptions, StreamTrack, TrackFeed, VideoFeed};
pub use subtitles::{
    AssOptions, Cue, CueAlign, CueLine, CuePlacement, SubtitleError, SubtitleLook, SubtitleTrack,
    Subtitles,
};
pub use tracks::AudioTrack;
#[cfg(feature = "ass")]
pub use typeset::AssSubtitles;
pub use view::{VideoView, video_view};

use crate::audio::Group;
use crate::geometry::PhysicalSize;
use crate::render::ExternalImage;
use std::fmt;
use std::ops::Range;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// How [`Video::open`] opens a video.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoOptions {
    /// Start playing at once (`false` by default: the first frame shows,
    /// paused).
    pub autoplay: bool,
    /// Start again from the beginning at the end (`false` by default).
    pub looping: bool,
    /// Decode with the platform's decoder where it has one (`true` by
    /// default): VideoToolbox, VA-API, Media Foundation (in hardware where
    /// there's a GPU, else in software) or `MediaCodec`, falling back to
    /// oxideav's software decoders where it can't (or refuses the stream
    /// partway); `false` keeps to those: MPEG-1/2, and H.264, HEVC, AV1 and
    /// VP9 with the `h264`, `hevc`, `av1` and `vp9` features. The web
    /// always plays through the browser.
    pub hardware: bool,
    /// Start without sound (`false` by default); see
    /// [`Video::set_muted`]. On the web, a video that plays by itself
    /// (`autoplay`) only starts with sound where the browser lets the page
    /// play sound unasked: start muted and unmute on a tap.
    pub muted: bool,
    /// The mixer group the sound plays in; `None` (the default) for a group
    /// named `"video"`, made in [`Audio::shared`](crate::audio::Audio::shared)
    /// when the first video with sound opens. Not on the web, where the
    /// browser plays the sound.
    pub group: Option<Group>,
    /// The playback rate it starts at ([`playback_rate`](Self::playback_rate)).
    rate: PlaybackRate,
    /// The language whose audio track it plays
    /// ([`audio_language`](Self::audio_language)).
    language: Option<tracks::LanguageTag>,
}

impl Default for VideoOptions {
    fn default() -> Self {
        Self {
            autoplay: false,
            looping: false,
            hardware: true,
            muted: false,
            group: None,
            rate: PlaybackRate(1.0),
            language: None,
        }
    }
}

/// The slowest playback rate ([`Video::set_playback_rate`]).
const MIN_RATE: f32 = 0.25;
/// The fastest.
const MAX_RATE: f32 = 4.0;

/// A playback rate as it plays: from [`MIN_RATE`] to [`MAX_RATE`], 1 for
/// anything not a number.
fn sanitize_rate(rate: f32) -> f32 {
    if rate.is_finite() {
        rate.clamp(MIN_RATE, MAX_RATE)
    } else {
        1.0
    }
}

/// A playback rate as [`VideoOptions`] keeps it: sanitized, so never NaN
/// and comparable.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PlaybackRate(f32);

impl Eq for PlaybackRate {}

impl VideoOptions {
    /// Paused at the first frame, not looping, hardware decoding.
    pub fn new() -> Self {
        Self::default()
    }

    /// Start playing at once.
    pub fn autoplay(mut self, autoplay: bool) -> Self {
        self.autoplay = autoplay;
        self
    }

    /// Start again at the end.
    pub fn looping(mut self, looping: bool) -> Self {
        self.looping = looping;
        self
    }

    /// Decode with the platform's decoder where it has one.
    pub fn hardware(mut self, hardware: bool) -> Self {
        self.hardware = hardware;
        self
    }

    /// Start without sound.
    pub fn muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }

    /// Play the sound in `group`.
    pub fn group(mut self, group: Group) -> Self {
        self.group = Some(group);
        self
    }

    /// Start at playback rate `rate` (1 by default, from 0.25 to 4): see
    /// [`Video::set_playback_rate`].
    pub fn playback_rate(mut self, rate: f32) -> Self {
        self.rate = PlaybackRate(sanitize_rate(rate));
        self
    }

    /// Play the audio track in `language` where the video has one: a BCP 47
    /// tag or an ISO 639 code (`"fr"`, `"fr-CA"`, `"fra"`, `"fre"` all match
    /// a track tagged `"fre"`; a region or script the track has too wins
    /// over one it hasn't). Without a match (or without this) the track the
    /// container marks as the default plays, else the first; tracks this
    /// build can't decode are passed over. Up to 15 characters of the tag
    /// are kept. See [`Video::audio_tracks`].
    pub fn audio_language(mut self, language: &str) -> Self {
        self.language = tracks::LanguageTag::new(language);
        self
    }
}

/// Why a video couldn't be opened or played.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoError {
    /// A container or codec this build or platform can't decode (natively
    /// everything needs the `video` feature; H.264, HEVC, AV1 and VP9 need
    /// the platform's decoder, VideoToolbox, VA-API, Media Foundation or
    /// `MediaCodec`, or the `h264`, `hevc`, `av1` or `vp9` feature).
    Unsupported(String),
    /// The file is damaged or not what it claims to be, or the decoder
    /// failed.
    Decode(String),
    /// The file couldn't be read.
    Io(String),
}

impl fmt::Display for VideoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(m) => write!(f, "unsupported video: {m}"),
            Self::Decode(m) => write!(f, "video decode error: {m}"),
            Self::Io(m) => write!(f, "video read error: {m}"),
        }
    }
}

impl std::error::Error for VideoError {}

/// Where a [`Video`] stands.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoStatus {
    /// Opened, its first frame not decoded yet (on the web, until the
    /// browser has read the file's header).
    Loading,
    /// Showing a frame, not advancing.
    Paused,
    /// Playing.
    Playing,
    /// Playing (or showing a seek's frame), waiting for data a stream's
    /// app hasn't fed yet ([`Video::open_stream`]): the picture and the
    /// sound hold until it comes, and go on by themselves.
    Buffering,
    /// At the end (and not looping).
    Ended,
    /// It stopped: the decoder failed.
    Failed(VideoError),
}

/// What a [`Video`] has for sound.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoSound {
    /// The file has no audio track (or, on the web, it isn't known yet).
    None,
    /// Its audio track plays, at the video's volume unless muted. `codec`
    /// is its name (`"aac"`, `"opus"`, `"vorbis"`, `"mp3"`, `"flac"`,
    /// `"ac3"`, `"eac3"`, `"pcm_s16le"`),
    /// or `"browser"` on the web, where the browser plays whatever the file
    /// has.
    Plays {
        /// The audio codec.
        codec: String,
    },
    /// It has an audio track that doesn't play: a codec this build has no
    /// decoder for (DTS and the rest; AAC, Vorbis, Opus, MP3, FLAC, AC-3
    /// and E-AC-3 without the `audio` feature), or no audio output. The
    /// picture plays on, by the clock.
    Silent {
        /// Why.
        reason: String,
    },
}

/// A frame of a [`Video`]: the image to draw and its time in the video.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct VideoFrame {
    /// Its presentation time, from the start of the video.
    pub timestamp: Duration,
    /// The decoder's buffer (an `IOSurface` from VideoToolbox, a shared NV12
    /// or P010 texture from Media Foundation, an `AHardwareBuffer` from
    /// `MediaCodec`, the page's `<video>`), or the picture decoded into
    /// memory (by a software decoder, or read back): its YUV planes where
    /// the renderers take their layout ([`ExternalImage::yuv_image`]: 8- and
    /// 10-bit 4:2:0), else its pixels. Draw it with
    /// [`Scene::draw_external`](crate::render::Scene::draw_external).
    pub image: Arc<ExternalImage>,
}

type WakeFn = Box<dyn Fn() + Send + Sync>;
type FrameFn = Box<dyn FnMut(&VideoFrame) + Send>;

/// What the player (a thread natively, the page's events on the web) and
/// the handles share.
pub(crate) struct State {
    pub(crate) playing: bool,
    pub(crate) looping: bool,
    /// A seek asked for and not done yet.
    pub(crate) seek: Option<Duration>,
    /// The last handle went: the player stops.
    pub(crate) quit: bool,
    /// The player's thread is over: the decoder and the sound are closed.
    #[cfg_attr(any(not(feature = "video"), target_arch = "wasm32"), allow(dead_code))]
    pub(crate) exited: bool,
    /// Changes each time the handles change something (the player waits
    /// for that).
    pub(crate) generation: u64,
    pub(crate) frame: Option<VideoFrame>,
    pub(crate) duration: Option<Duration>,
    pub(crate) size: PhysicalSize,
    pub(crate) status: VideoStatus,
    pub(crate) decoder: &'static str,
    pub(crate) sound: VideoSound,
    /// The sound's volume (linear) and whether it's muted.
    pub(crate) volume: f32,
    pub(crate) muted: bool,
    /// The playback rate (1: as recorded).
    pub(crate) rate: f32,
    /// The audio tracks, what [`Video::sound`] would say with each, the
    /// one playing, and one asked for that the player hasn't switched to.
    pub(crate) audio_tracks: Vec<AudioTrack>,
    pub(crate) track_sounds: Vec<VideoSound>,
    pub(crate) audio_track: Option<usize>,
    #[cfg_attr(any(not(feature = "video"), target_arch = "wasm32"), allow(dead_code))]
    pub(crate) audio_select: Option<usize>,
    /// A stream the app feeds ([`Video::open_stream`]).
    pub(crate) stream: bool,
    /// A stream's spans fed, picture and sound.
    pub(crate) buffered: Vec<Range<Duration>>,
    /// A seek whose frame isn't fed yet: the position meanwhile.
    pub(crate) target: Option<Duration>,
    /// Repaints each [`video_view`] showing it, by canvas id.
    wakes: Vec<(u32, WakeFn)>,
    on_frame: Option<FrameFn>,
}

impl State {
    fn position(&self) -> Duration {
        self.target
            .or_else(|| self.frame.as_ref().map(|f| f.timestamp))
            .unwrap_or_default()
    }
}

pub(crate) struct Shared {
    pub(crate) state: Mutex<State>,
    pub(crate) changed: Condvar,
    /// The subtitles shown, and the file's tracks.
    pub(crate) subtitles: subtitles::Slot,
    /// The ASS script typeset over the picture, and its views' images.
    #[cfg(feature = "ass")]
    pub(crate) typeset: typeset::Slot,
}

impl Shared {
    fn new(options: &VideoOptions) -> Self {
        Self {
            state: Mutex::new(State {
                playing: options.autoplay,
                looping: options.looping,
                seek: None,
                quit: false,
                exited: false,
                generation: 0,
                frame: None,
                duration: None,
                size: PhysicalSize::new(0, 0),
                status: VideoStatus::Loading,
                decoder: "",
                sound: VideoSound::None,
                volume: 1.0,
                muted: options.muted,
                rate: options.rate.0,
                audio_tracks: Vec::new(),
                track_sounds: Vec::new(),
                audio_track: None,
                audio_select: None,
                stream: false,
                buffered: Vec::new(),
                target: None,
                wakes: Vec::new(),
                on_frame: None,
            }),
            changed: Condvar::new(),
            subtitles: subtitles::Slot::default(),
            #[cfg(feature = "ass")]
            typeset: typeset::Slot::default(),
        }
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Change the state from a handle and tell the player.
    fn update(&self, f: impl FnOnce(&mut State)) {
        let mut st = self.lock();
        f(&mut st);
        st.generation += 1;
        drop(st);
        self.changed.notify_all();
    }

    #[cfg_attr(not(any(feature = "video", target_arch = "wasm32")), allow(dead_code))]
    /// Show `frame`: keep it, hand it to the app's callback, repaint the
    /// views.
    pub(crate) fn show(&self, frame: VideoFrame) {
        let mut callback = {
            let mut st = self.lock();
            // Publish the landing frame and retire its target together. A
            // new seek may already be queued while decoding the old frame.
            if st.seek.is_none() {
                st.target = None;
            }
            st.frame = Some(frame.clone());
            st.on_frame.take()
        };
        if let Some(f) = callback.as_mut() {
            f(&frame);
        }
        let st = &mut *self.lock();
        if st.on_frame.is_none() {
            st.on_frame = callback;
        }
        for (_, wake) in &st.wakes {
            wake();
        }
    }

    #[cfg_attr(not(any(feature = "video", target_arch = "wasm32")), allow(dead_code))]
    /// Set the status (from the player) and repaint the views.
    pub(crate) fn set_status(&self, status: VideoStatus) {
        let st = &mut *self.lock();
        if let VideoStatus::Failed(e) = &status
            && st.status != status
        {
            eprintln!("stipple: video: {e}");
        }
        if matches!(status, VideoStatus::Ended | VideoStatus::Failed(_)) && st.seek.is_none() {
            st.target = None;
        }
        st.status = status;
        for (_, wake) in &st.wakes {
            wake();
        }
    }
}

/// What the player hands back to [`Video::open`].
#[allow(dead_code)] // nothing to hold where there's no player
pub(crate) enum Backend {
    /// The player's thread (native), told to stop and waited for when the
    /// last handle goes (`None` once it has been).
    Thread(Option<std::thread::JoinHandle<()>>),
    /// The page's `<video>`, by the id the page knows it by.
    #[cfg(target_arch = "wasm32")]
    Web(u32),
}

struct Inner {
    id: u32,
    shared: Arc<Shared>,
    backend: Backend,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.shared.update(|st| {
            st.quit = true;
            st.wakes.clear();
            st.on_frame = None;
        });
        // The file kept for its subtitle tracks goes too: whoever still
        // holds the shared state (a view's paint) doesn't hold the file.
        self.shared.subtitles.close();
        #[cfg(target_arch = "wasm32")]
        if let Backend::Web(id) = self.backend {
            web::close(id);
        }
        // Wait for the player's thread: it closes the decoder (VA-API's
        // context, the system's codec) and stops the sound's worker on its
        // way out, and none of that may still be going on when the process
        // runs its exit handlers (a driver's own destructors free under it).
        // The state's lock is released by now, which the thread needs to
        // see `quit`. Not from the thread itself (a callback of its own
        // dropping the last handle): it is on its way out already.
        #[cfg(not(target_arch = "wasm32"))]
        if let Backend::Thread(thread) = &mut self.backend
            && let Some(thread) = thread.take()
            && thread.thread().id() != std::thread::current().id()
        {
            // Not for ever: a decoder stuck in its driver, or a frame
            // callback waiting for a lock held here, mustn't hang whoever
            // drops the video (the UI's thread, usually). The thread is
            // then left to end by itself.
            let limit = close_wait();
            let st = self.shared.lock();
            let (st, _) = self
                .shared
                .changed
                .wait_timeout_while(st, limit, |st| !st.exited)
                .unwrap_or_else(|e| e.into_inner());
            let exited = st.exited;
            drop(st);
            if exited {
                let _ = thread.join();
            } else {
                eprintln!(
                    "stipple: video: the player didn't stop within {} s; left running",
                    limit.as_secs_f32()
                );
                #[cfg(test)]
                LEFT_RUNNING.with(|n| n.set(n.get() + 1));
            }
        }
    }
}

/// How long the last handle's drop waits for the player's thread: far
/// longer than closing a decoder takes (a frame's decoding, a seek's), and
/// short enough to get out of a hang.
#[cfg(not(target_arch = "wasm32"))]
const CLOSE_WAIT: Duration = Duration::from_secs(5);

/// [`CLOSE_WAIT`]; in a test, what [`CLOSE_WAIT_IN_TEST`] says on this
/// thread instead, so the giving up is tested without waiting for it.
#[cfg(not(target_arch = "wasm32"))]
fn close_wait() -> Duration {
    #[cfg(test)]
    if let Some(limit) = CLOSE_WAIT_IN_TEST.with(|w| w.get()) {
        return limit;
    }
    CLOSE_WAIT
}

#[cfg(test)]
thread_local! {
    /// The wait of a video dropped on this thread, in place of
    /// [`CLOSE_WAIT`].
    pub(crate) static CLOSE_WAIT_IN_TEST: std::cell::Cell<Option<Duration>> =
        const { std::cell::Cell::new(None) };
    /// Players this thread's drops gave up waiting for.
    pub(crate) static LEFT_RUNNING: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The next video's number (its views' canvas ids).
static NEXT_ID: AtomicU32 = AtomicU32::new(1);

/// An open video. Clones share it; it stops when the last one is dropped,
/// and that drop waits for the player's thread to close the decoder and the
/// sound (a moment: as long as the frame being decoded takes), so nothing of
/// it is left running when the drop returns. (It gives up after 5 s, if a
/// decoder hangs in its driver, and says so on stderr.)
/// Its methods can be called from any thread.
#[derive(Clone)]
pub struct Video {
    inner: Arc<Inner>,
}

impl fmt::Debug for Video {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let st = self.inner.shared.lock();
        f.debug_struct("Video")
            .field("id", &self.inner.id)
            .field("status", &st.status)
            .field("decoder", &st.decoder)
            .finish()
    }
}

impl PartialEq for Video {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl Video {
    /// Open the video file in `bytes` (MP4 or Matroska natively; whatever
    /// the browser plays on the web) and show its first frame.
    ///
    /// Natively the container and codec are checked here: a file this
    /// build can't decode is [`VideoError::Unsupported`] at once. The
    /// frames are decoded on a thread of the video's own.
    pub fn open(bytes: impl Into<Arc<[u8]>>, options: VideoOptions) -> Result<Video, VideoError> {
        let bytes: Arc<[u8]> = bytes.into();
        let shared = Arc::new(Shared::new(&options));
        let backend = Self::start(Source::Bytes(bytes), &shared, &options, None)?;
        Ok(Video {
            inner: Arc::new(Inner {
                id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                shared,
                backend,
            }),
        })
    }

    /// Open the video file at `path`, read as it plays rather than all at
    /// once. Not on the web (read the file's bytes some other way and
    /// [`open`](Self::open) them).
    pub fn open_file(
        path: impl AsRef<std::path::Path>,
        options: VideoOptions,
    ) -> Result<Video, VideoError> {
        let path = path.as_ref().to_path_buf();
        let shared = Arc::new(Shared::new(&options));
        let backend = Self::start(Source::File(path), &shared, &options, None)?;
        Ok(Video {
            inner: Arc::new(Inner {
                id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                shared,
                backend,
            }),
        })
    }

    /// Play a stream the app feeds, segment by segment: HLS's and DASH's
    /// fragmented MP4 (CMAF) renditions, fetched by the app (the network
    /// stays the app's). Returns the video, and the [`VideoFeed`] each
    /// track's init segment and media segments go to.
    ///
    /// Natively the segments are demuxed as they come, and decoded and
    /// played as a file's packets are: picture and sound together, the
    /// sound as the video segments' audio track or, with
    /// [`StreamOptions::separate_audio`], as segments of its own. The video
    /// shows its first frame once the video's init segment and the segment
    /// at the start (0) are fed; to start elsewhere,
    /// [`seek`](Self::seek) there first. Where data runs out it says
    /// [`VideoStatus::Buffering`] and asks for more
    /// ([`VideoFeed::on_need`]), as it does for a seek to a time not fed.
    /// A new init segment switches rendition where its segments begin.
    ///
    /// On the web the segments go to the browser's Media Source
    /// Extensions: a `SourceBuffer` per track, the codecs whatever
    /// `MediaSource.isTypeSupported` says (an init segment it doesn't is
    /// [`VideoError::Unsupported`]).
    ///
    /// [`VideoError::Unsupported`] natively without the `video` feature,
    /// and on the web where there are no Media Source Extensions.
    pub fn open_stream(
        stream: StreamOptions,
        options: VideoOptions,
    ) -> Result<(Video, VideoFeed), VideoError> {
        Self::open_stream_with(stream, options, None)
    }

    fn open_stream_with(
        stream: StreamOptions,
        options: VideoOptions,
        audio: Option<crate::audio::Audio>,
    ) -> Result<(Video, VideoFeed), VideoError> {
        let shared = Arc::new(Shared::new(&options));
        let (backend, feed) = Self::start_stream(stream, &shared, &options, audio)?;
        let video = Video {
            inner: Arc::new(Inner {
                id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                shared,
                backend,
            }),
        };
        Ok((video, feed))
    }

    #[allow(unused_variables)]
    fn start_stream(
        stream: StreamOptions,
        shared: &Arc<Shared>,
        options: &VideoOptions,
        audio: Option<crate::audio::Audio>,
    ) -> Result<(Backend, VideoFeed), VideoError> {
        #[cfg(target_arch = "wasm32")]
        {
            let (id, feed) = web::open_stream(shared.clone(), options, &stream)?;
            Ok((Backend::Web(id), VideoFeed { inner: feed }))
        }
        #[cfg(all(feature = "video", not(target_arch = "wasm32")))]
        {
            let store = fed::Store::new(shared.clone(), stream, options.hardware, audio);
            let thread = player::start_stream(store.clone(), shared.clone(), options)?;
            Ok((Backend::Thread(Some(thread)), VideoFeed { inner: store }))
        }
        #[cfg(not(any(feature = "video", target_arch = "wasm32")))]
        {
            Err(VideoError::Unsupported(
                "playing video needs stipple's `video` feature".into(),
            ))
        }
    }

    /// [`open_stream`](Self::open_stream), its sound through `audio`: an
    /// offline mixer, which a test renders at its own pace.
    #[cfg(all(test, feature = "video", not(target_arch = "wasm32")))]
    pub(crate) fn open_stream_with_audio(
        stream: StreamOptions,
        options: VideoOptions,
        audio: &crate::audio::Audio,
    ) -> Result<(Video, VideoFeed), VideoError> {
        Self::open_stream_with(stream, options, Some(audio.clone()))
    }

    /// [`open`](Self::open), its sound through `audio` rather than the
    /// process's: an offline mixer, which a test renders at its own pace.
    #[cfg(all(test, feature = "video", not(target_arch = "wasm32")))]
    pub(crate) fn open_with_audio(
        bytes: impl Into<Arc<[u8]>>,
        options: VideoOptions,
        audio: &crate::audio::Audio,
    ) -> Result<Video, VideoError> {
        let shared = Arc::new(Shared::new(&options));
        let source = Source::Bytes(bytes.into());
        let backend = Self::start(source, &shared, &options, Some(audio.clone()))?;
        Ok(Video {
            inner: Arc::new(Inner {
                id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                shared,
                backend,
            }),
        })
    }

    #[allow(unused_variables)]
    fn start(
        source: Source,
        shared: &Arc<Shared>,
        options: &VideoOptions,
        audio: Option<crate::audio::Audio>,
    ) -> Result<Backend, VideoError> {
        shared.subtitles.remember(&source);
        #[cfg(target_arch = "wasm32")]
        {
            match source {
                Source::Bytes(bytes) => {
                    Ok(Backend::Web(web::open(&bytes, shared.clone(), options)))
                }
                Source::File(_) => Err(VideoError::Unsupported(
                    "the web can't open a file by path".into(),
                )),
            }
        }
        #[cfg(all(feature = "video", not(target_arch = "wasm32")))]
        {
            player::start(source, shared.clone(), options, audio)
                .map(|thread| Backend::Thread(Some(thread)))
        }
        #[cfg(not(any(feature = "video", target_arch = "wasm32")))]
        {
            Err(VideoError::Unsupported(
                "playing video needs stipple's `video` feature".into(),
            ))
        }
    }

    pub(crate) fn id(&self) -> u32 {
        self.inner.id
    }

    pub(crate) fn shared(&self) -> &Arc<Shared> {
        &self.inner.shared
    }

    /// Play from where it is (from the start again after the end).
    pub fn play(&self) {
        self.inner.shared.update(|st| {
            if st.status == VideoStatus::Ended && st.seek.is_none() && st.target.is_none() {
                st.seek = Some(Duration::ZERO);
            }
            st.playing = true;
        });
        #[cfg(target_arch = "wasm32")]
        if let Backend::Web(id) = self.inner.backend {
            web::play(id, true);
        }
    }

    /// Stop advancing, keeping the current frame.
    pub fn pause(&self) {
        self.inner.shared.update(|st| st.playing = false);
        #[cfg(target_arch = "wasm32")]
        if let Backend::Web(id) = self.inner.backend {
            web::play(id, false);
        }
    }

    /// Whether it's playing (asked to play and not at the end).
    pub fn is_playing(&self) -> bool {
        let st = self.inner.shared.lock();
        st.playing && !matches!(st.status, VideoStatus::Ended | VideoStatus::Failed(_))
    }

    /// Show the frame at `at` (the nearest at or after it), playing on
    /// from there if it was playing. A stream that has nothing fed there
    /// asks for it ([`VideoFeed::on_need`]) and says
    /// [`VideoStatus::Buffering`] until it comes; its
    /// [`position`](Self::position) is `at` as soon as the seek is requested.
    /// Read the [`VideoFrame::timestamp`] from [`frame`](Self::frame) to
    /// check which frame has actually been displayed.
    pub fn seek(&self, at: Duration) {
        self.inner.shared.update(|st| {
            st.seek = Some(at);
            if st.stream {
                st.target = Some(at);
            }
        });
        #[cfg(target_arch = "wasm32")]
        if let Backend::Web(id) = self.inner.backend {
            web::seek(id, at);
        }
    }

    /// Start again from the beginning at the end, or not.
    pub fn set_looping(&self, looping: bool) {
        self.inner.shared.update(|st| st.looping = looping);
        #[cfg(target_arch = "wasm32")]
        if let Backend::Web(id) = self.inner.backend {
            web::set_looping(id, looping);
        }
    }

    /// Whether it starts again at the end.
    pub fn is_looping(&self) -> bool {
        self.inner.shared.lock().looping
    }

    /// Set the sound's volume (linear: 1 as recorded, 0 silent; above 1
    /// amplifies natively, and is 1 on the web), over the volume of the
    /// mixer group it plays in.
    pub fn set_volume(&self, volume: f32) {
        let volume = if volume.is_finite() {
            volume.max(0.0)
        } else {
            0.0
        };
        self.inner.shared.update(|st| st.volume = volume);
        #[cfg(target_arch = "wasm32")]
        if let Backend::Web(id) = self.inner.backend {
            web::set_volume(id, volume);
        }
    }

    /// The sound's volume.
    pub fn volume(&self) -> f32 {
        self.inner.shared.lock().volume
    }

    /// Turn the sound off, or back on at its volume. The video plays on
    /// either way, the picture still following the sound's clock.
    ///
    /// On the web a page can only start sound once the user has interacted
    /// with it: unmute from a tap's handler. A video unmuted while the
    /// browser doesn't allow it goes back to muted
    /// ([`is_muted`](Self::is_muted) says so) rather than stopping.
    pub fn set_muted(&self, muted: bool) {
        self.inner.shared.update(|st| st.muted = muted);
        #[cfg(target_arch = "wasm32")]
        if let Backend::Web(id) = self.inner.backend {
            web::set_muted(id, muted);
        }
    }

    /// Whether the sound is off.
    pub fn is_muted(&self) -> bool {
        self.inner.shared.lock().muted
    }

    /// Play at `rate` times the speed it was recorded at, from where it is:
    /// 1 as recorded, 2 twice as fast, 0.5 half as fast; from 0.25 to 4
    /// (1.25 to 2 are a video client's usual choices). Its frames are shown
    /// by their time in the video, a clock that now moves on at `rate`
    /// times real time; its sound plays at the rate too, at its own pitch
    /// (time-stretched, see `docs/audio.md`), and the picture follows it as
    /// at 1. Frames the decoder can't deliver in time are dropped; one that
    /// can't keep up at all is caught up with: the picture skips ahead to
    /// where the sound is.
    ///
    /// On the web, the `<video>`'s `playbackRate`, its pitch kept
    /// (`preservesPitch`).
    pub fn set_playback_rate(&self, rate: f32) {
        let rate = sanitize_rate(rate);
        self.inner.shared.update(|st| st.rate = rate);
        #[cfg(target_arch = "wasm32")]
        if let Backend::Web(id) = self.inner.backend {
            web::set_rate(id, rate);
        }
    }

    /// The playback rate (1 as recorded).
    pub fn playback_rate(&self) -> f32 {
        self.inner.shared.lock().rate
    }

    /// The video's audio tracks, in the container's order, as it describes
    /// them: language, name, codec, channels. A file's are known once it's
    /// open (natively; on the web, where the browser lists them: Safari's
    /// `audioTracks`, not Chrome's or Firefox's without a flag, so none
    /// there). A stream's is the sound rendition fed (natively, and on the
    /// web from its init segment), as its last init segment says: one.
    pub fn audio_tracks(&self) -> Vec<AudioTrack> {
        self.inner.shared.lock().audio_tracks.clone()
    }

    /// The audio track playing, as an index into
    /// [`audio_tracks`](Self::audio_tracks); `None` without one.
    pub fn audio_track(&self) -> Option<usize> {
        self.inner.shared.lock().audio_track
    }

    /// Play audio track `index` (of [`audio_tracks`](Self::audio_tracks))
    /// from where the video is. Natively the track is opened again at the
    /// position being played and crossfaded in over 30 ms as the last one
    /// fades out, without a gap; paused, it waits where the video is. On
    /// the web, the browser's `audioTracks` switch (where there are any).
    ///
    /// [`VideoError::Unsupported`], nothing changed, for an index that isn't
    /// one of them, a track this build doesn't decode (it says why), a
    /// browser that doesn't let the page choose, and another track of a
    /// stream: a stream's sound is the rendition the app feeds, so it
    /// switches by feeding another rendition's init segment
    /// ([`VideoFeed::audio`]), as it does a bitrate.
    pub fn set_audio_track(&self, index: usize) -> Result<(), VideoError> {
        {
            let st = self.inner.shared.lock();
            let count = st.audio_tracks.len();
            if index >= count {
                return Err(VideoError::Unsupported(format!(
                    "no audio track {index}: the video has {count}"
                )));
            }
            if st.audio_track == Some(index) {
                return Ok(());
            }
            if st.stream {
                return Err(VideoError::Unsupported(
                    "a stream's sound is the rendition the app feeds: \
                     feed another rendition's init segment to switch"
                        .into(),
                ));
            }
        }
        #[cfg(target_arch = "wasm32")]
        if let Backend::Web(id) = self.inner.backend {
            return web::set_audio_track(id, index);
        }
        let mut result = Ok(());
        self.inner.shared.update(|st| {
            let said = st.track_sounds.get(index).cloned();
            if !st.audio_tracks.get(index).is_some_and(|t| t.playable) {
                let reason = match said {
                    Some(VideoSound::Silent { reason }) => reason,
                    _ => "a codec this build doesn't decode".into(),
                };
                result = Err(VideoError::Unsupported(format!(
                    "audio track {index}: {reason}"
                )));
                return;
            }
            st.audio_track = Some(index);
            st.audio_select = Some(index);
            if let Some(said) = said {
                st.sound = said;
            }
        });
        result
    }

    /// What the video has for sound: whether its audio track plays, and if
    /// not, why.
    pub fn sound(&self) -> VideoSound {
        self.inner.shared.lock().sound.clone()
    }

    /// The time of the frame showing (zero before the first; a stream's
    /// seek waiting for data: where it goes).
    pub fn position(&self) -> Duration {
        self.inner.shared.lock().position()
    }

    /// How far the video can play from its position without waiting: for
    /// a stream, the end of what's fed (picture and sound) that runs on
    /// from the position (the position itself where nothing is fed there);
    /// for a file, its end. A seek bar's buffered mark.
    pub fn buffered(&self) -> Duration {
        let st = self.inner.shared.lock();
        let position = st.position();
        if !st.stream {
            return st.duration.unwrap_or(position).max(position);
        }
        let join = Duration::from_nanos(stream::JOIN as u64);
        st.buffered
            .iter()
            .find(|r| r.start.saturating_sub(join) <= position && position < r.end)
            .map_or(position, |r| r.end)
    }

    /// What's fed of a stream, picture and sound, as spans of its timeline
    /// in order (a file: all of it, where its duration is known). A seek
    /// bar draws them.
    pub fn buffered_ranges(&self) -> Vec<Range<Duration>> {
        let st = self.inner.shared.lock();
        if st.stream {
            st.buffered.clone()
        } else {
            st.duration.map(|d| Duration::ZERO..d).into_iter().collect()
        }
    }

    /// How long it is, where the file says.
    pub fn duration(&self) -> Option<Duration> {
        self.inner.shared.lock().duration
    }

    /// The frames' size in pixels (zero until known).
    pub fn size(&self) -> PhysicalSize {
        self.inner.shared.lock().size
    }

    /// Where it stands.
    pub fn status(&self) -> VideoStatus {
        self.inner.shared.lock().status.clone()
    }

    /// What decodes it: `"VideoToolbox"`, `"VA-API"`, `"Media Foundation"`,
    /// `"MediaCodec"`, `"software"` (oxideav's decoders: MPEG-1/2, and
    /// H.264, HEVC, AV1 and VP9 with their features) or `"browser"`.
    ///
    /// A platform decoder that takes the stream and refuses it later (a
    /// profile, a size change or a feature it turns out not to do, a
    /// device lost) hands it over to the software decoder where this build
    /// has one for the codec: the packets from the last sync sample (or
    /// the one before) are decoded again and playback goes on, and this
    /// says `"software"` from the next frame shown (the reason is written
    /// to stderr). Without one, the video fails.
    pub fn decoder(&self) -> &'static str {
        self.inner.shared.lock().decoder
    }

    /// The frame showing, once there's one.
    pub fn frame(&self) -> Option<VideoFrame> {
        self.inner.shared.lock().frame.clone()
    }

    /// Hear each frame as it's shown, on the player's thread (the page's
    /// thread on the web), replacing the last callback. Return quickly, and
    /// don't call the video's methods from it. Dropping the last handle
    /// waits for a callback in progress: don't have it wait for a lock that
    /// is held where the video is dropped.
    pub fn on_frame(&self, f: impl FnMut(&VideoFrame) + Send + 'static) {
        self.inner.shared.lock().on_frame = Some(Box::new(f));
    }

    /// Repaint with `wake` (a view's canvas `id`) as frames come.
    pub(crate) fn set_wake(&self, id: u32, wake: WakeFn) {
        let mut st = self.inner.shared.lock();
        st.wakes.retain(|(i, _)| *i != id);
        st.wakes.push((id, wake));
    }
}

/// Where a video's bytes come from.
#[cfg_attr(any(not(feature = "video"), target_arch = "wasm32"), allow(dead_code))]
#[derive(Clone)]
pub(crate) enum Source {
    Bytes(Arc<[u8]>),
    File(std::path::PathBuf),
}
