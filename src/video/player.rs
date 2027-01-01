//! The native player: a thread per video that demuxes the file (oxideav's
//! MP4 and Matroska demuxers), feeds the video stream's packets to a
//! decoder (VideoToolbox, VA-API, Media Foundation, `MediaCodec`, or one
//! of oxideav's software decoders: MPEG-1/2, and with their features
//! H.264, HEVC, AV1 and VP9),
//! puts the frames back in presentation order and shows each when its time
//! comes, waking the views that draw it. The time is the sound's while the
//! file's audio track plays (what the output has played of it: see
//! [`sound`](super::sound)), else the clock's from where playback started.
//!
//! A stream the app feeds ([`fed`](super::fed)) plays through the same
//! loop: its frames and its sound may run out of data, and then playback
//! waits for the app (`Buffering`), asking it for what's missing.

use super::handover::{Handover, Software};
use super::light::{self, Light, Lit};
use super::sound::{self, Selected, Sound};
use super::{
    Shared, Source, VideoError, VideoFrame, VideoOptions, VideoSound, VideoStatus, tracks,
};
use crate::audio::Audio;
use crate::geometry::PhysicalSize;
use crate::render::ExternalImage;
use oxideav_core::{CodecParameters, Demuxer, Error, MediaType, RuntimeContext, TimeBase};
use std::collections::BTreeMap;
use std::io::Cursor;
use std::sync::atomic::AtomicU16;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// A decoded frame, in whatever order the decoder gives them.
pub(super) struct Decoded {
    pub(super) time: Duration,
    pub(super) image: Arc<ExternalImage>,
}

/// A packet's payload and timing, handed to a decoder.
#[derive(Clone, Copy)]
pub(super) struct Coded<'a> {
    pub(super) data: &'a [u8],
    /// Its presentation time, where the container says.
    pub(super) pts: Option<Duration>,
    /// A sync sample (a key frame), as the container says: decoding can
    /// start here.
    pub(super) key: bool,
}

/// A video decoder behind the player.
pub(super) trait FrameDecoder: Send {
    /// Feed one packet (one access unit).
    fn send(&mut self, packet: Coded<'_>) -> Result<(), VideoError>;
    /// The frames decoded so far, taken.
    fn receive(&mut self) -> Vec<Decoded>;
    /// The stream ended: decode what's held.
    fn flush(&mut self) -> Result<(), VideoError>;
    /// Forget everything (a seek follows).
    fn reset(&mut self) -> Result<(), VideoError>;
    /// Frames it may give out of presentation order (what the player
    /// holds back to sort them).
    fn reorder_depth(&self) -> usize;
    /// Its name, for [`Video::decoder`](super::Video::decoder).
    fn name(&self) -> &'static str;
}

/// The registry of the containers and software codecs Stipple plays.
pub(super) fn context() -> &'static RuntimeContext {
    static CTX: OnceLock<RuntimeContext> = OnceLock::new();
    CTX.get_or_init(|| {
        let mut ctx = RuntimeContext::new();
        oxideav_mp4::register(&mut ctx);
        oxideav_mkv::register(&mut ctx);
        oxideav_mpeg12video::register(&mut ctx);
        #[cfg(feature = "h264")]
        oxideav_h264::register(&mut ctx);
        #[cfg(feature = "hevc")]
        oxideav_h265::register(&mut ctx);
        #[cfg(feature = "av1")]
        oxideav_av1::register(&mut ctx);
        #[cfg(feature = "vp9")]
        oxideav_vp9::register(&mut ctx);
        ctx
    })
}

/// `Arc<[u8]>` as a `Cursor`'s buffer.
struct Bytes(Arc<[u8]>);

impl AsRef<[u8]> for Bytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

pub(super) fn decode_err(e: Error) -> VideoError {
    match e {
        Error::Unsupported(m) | Error::FormatNotFound(m) | Error::CodecNotFound(m) => {
            VideoError::Unsupported(m)
        }
        e => VideoError::Decode(e.to_string()),
    }
}

/// `source`'s bytes, to read.
pub(super) fn open_input(source: &Source) -> Result<Box<dyn oxideav_core::ReadSeek>, VideoError> {
    Ok(match source {
        Source::Bytes(b) => Box::new(Cursor::new(Bytes(b.clone()))),
        Source::File(p) => Box::new(std::io::BufReader::new(
            std::fs::File::open(p).map_err(|e| VideoError::Io(format!("{}: {e}", p.display())))?,
        )),
    })
}

/// Open `source`'s container.
pub(super) fn open_demuxer(
    source: &Source,
) -> Result<(Box<dyn Demuxer>, &'static str), VideoError> {
    let ctx = context();
    let mut input = open_input(source)?;
    let name = ctx
        .containers
        .probe_input(&mut *input, None)
        .map_err(|_| VideoError::Unsupported("not a container Stipple can read".into()))?;
    let name: &'static str = match name.as_str() {
        "mp4" => "mp4",
        "matroska" => "matroska",
        "webm" => "webm",
        other => return Err(VideoError::Unsupported(format!("{other} files"))),
    };
    let demuxer = ctx
        .containers
        .open_demuxer(name, input, &ctx.codecs)
        .map_err(decode_err)?;
    Ok((demuxer, name))
}

/// `ticks` of `tb` as a duration (negative times as zero).
pub(super) fn to_duration(ticks: i64, tb: TimeBase) -> Duration {
    let (num, den) = (tb.0.num as i128, tb.0.den as i128);
    if den <= 0 || num <= 0 || ticks <= 0 {
        return Duration::ZERO;
    }
    let ns = ticks as i128 * num * 1_000_000_000 / den;
    Duration::from_nanos(ns.min(u64::MAX as i128) as u64)
}

pub(super) fn to_ticks(t: Duration, tb: TimeBase) -> i64 {
    let (num, den) = (tb.0.num as i128, tb.0.den as i128);
    if num <= 0 || den <= 0 {
        return 0;
    }
    (t.as_nanos() as i128 * den / (num * 1_000_000_000)).min(i64::MAX as i128) as i64
}

/// Whether the platform has a decoder Stipple drives for `codec` (which
/// may still not open: AV1 without the hardware or the system's
/// extension, VP9 on an older system).
fn platform_decodes(codec: &str) -> bool {
    let platform = cfg!(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "ios",
        target_os = "windows",
        target_os = "android"
    ));
    platform && matches!(codec, "h264" | "hevc" | "h265" | "av1" | "vp9")
}

/// Whether `params`' codec has a decoder in this build and on this
/// platform, without opening one (a stream's init segment says so at once;
/// the decoder opens where its segments begin). The errors are
/// [`make_decoder`]'s.
pub(super) fn can_decode(params: &CodecParameters, hardware: bool) -> Result<(), VideoError> {
    let codec = params.codec_id.as_str();
    if super::soft::decodes(codec) || (hardware && platform_decodes(codec)) {
        return Ok(());
    }
    Err(match super::soft::feature_for(codec) {
        None => VideoError::Unsupported(format!("the {codec} codec")),
        Some(f) if !hardware => {
            VideoError::Unsupported(format!("{codec} in software needs stipple's `{f}` feature"))
        }
        Some(f) => VideoError::Unsupported(format!(
            "{codec}: no decoder for it on this platform without stipple's `{f}` feature"
        )),
    })
}

/// The decoder for `params`: the platform's hardware one where it takes
/// the codec (and `hardware` allows), else a software one where this
/// build has one: when the platform has no decoder for the codec, when its
/// decoder can't be opened or refuses the stream (a profile it doesn't
/// do, no device), and with `hardware` off. Where there's a software
/// decoder too, the platform's hands the stream over to it if it refuses
/// the stream later ([`Handover`]).
///
/// Whichever it is, its stream's light levels are read as it decodes
/// ([`Lit`]): `light`, what the container says, then what the track's
/// configuration record and its key frames say over it; its PQ pictures
/// are tone mapped from the peak they give.
pub(super) fn make_decoder(
    params: &CodecParameters,
    hardware: bool,
    frame_time: Duration,
    light: Light,
) -> Result<Box<dyn FrameDecoder>, VideoError> {
    let light = light.or(Light::of_track(params));
    let peak = Arc::new(AtomicU16::new(light.peak()));
    let decoder = open_decoder(params, hardware, frame_time, &peak)?;
    Ok(Box::new(Lit::new(decoder, params, light, peak)))
}

/// [`make_decoder`]'s decoder, a software one sharing `peak`.
fn open_decoder(
    params: &CodecParameters,
    hardware: bool,
    frame_time: Duration,
    peak: &Arc<AtomicU16>,
) -> Result<Box<dyn FrameDecoder>, VideoError> {
    let codec = params.codec_id.as_str();
    let software = super::soft::decodes(codec);
    let mut why: Option<VideoError> = None;
    if hardware {
        match platform_decoder(params, frame_time, software) {
            Some(Ok(d)) if software => {
                let params = params.clone();
                let peak = peak.clone();
                let open: Software = Box::new(move || {
                    super::soft::SoftDecoder::new(&params, frame_time)
                        .map(|d| Box::new(d.sharing_peak(peak)) as Box<dyn FrameDecoder>)
                });
                return Ok(Box::new(Handover::new(d, open)));
            }
            Some(Ok(d)) => return Ok(d),
            Some(Err(e)) => why = Some(e),
            None => {}
        }
    }
    if software {
        return super::soft::SoftDecoder::new(params, frame_time)
            .map(|d| Box::new(d.sharing_peak(peak.clone())) as _);
    }
    let feature = super::soft::feature_for(codec);
    Err(match (why, feature) {
        (None, None) => VideoError::Unsupported(format!("the {codec} codec")),
        (None, Some(f)) if !hardware => {
            VideoError::Unsupported(format!("{codec} in software needs stipple's `{f}` feature"))
        }
        (None, Some(f)) => VideoError::Unsupported(format!(
            "{codec}: no decoder for it on this platform without stipple's `{f}` feature"
        )),
        (Some(VideoError::Unsupported(m)), Some(f)) => VideoError::Unsupported(format!(
            "{m} (in software, {codec} needs stipple's `{f}` feature)"
        )),
        (Some(e), _) => e,
    })
}

/// The platform's decoder for `params`, where it has one for the codec
/// (`None` where it hasn't: no hardware decoder in static fullrust builds,
/// where VA-API would be loaded through the C library). `strict`: a
/// software decoder takes the stream over if it refuses it, so it says so
/// rather than skip what it can't decode.
#[allow(unused_variables)]
fn platform_decoder(
    params: &CodecParameters,
    frame_time: Duration,
    strict: bool,
) -> Option<Result<Box<dyn FrameDecoder>, VideoError>> {
    let codec = params.codec_id.as_str();
    #[cfg(test)]
    if let Some(after) = super::handover::REFUSE_AFTER.with(|r| r.get())
        && super::soft::decodes(codec)
    {
        return Some(
            super::handover::Refusing::new(params, frame_time, after)
                .map(|d| Box::new(d) as Box<dyn FrameDecoder>),
        );
    }
    let decodes = platform_decodes(codec);
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    if decodes {
        return Some(super::vt::VtDecoder::new(params, strict).map(|d| Box::new(d) as _));
    }
    #[cfg(target_os = "linux")]
    if decodes {
        return Some(super::vaapi::VaDecoder::new(params, strict).map(|d| Box::new(d) as _));
    }
    #[cfg(target_os = "windows")]
    if decodes {
        return Some(
            super::mf::MfDecoder::new(params, frame_time, strict).map(|d| Box::new(d) as _),
        );
    }
    #[cfg(target_os = "android")]
    if decodes {
        return Some(super::mediacodec::CodecDecoder::new(params).map(|d| Box::new(d) as _));
    }
    None
}

/// What the player gets when it asks for a frame.
pub(super) enum Next {
    /// The next frame in presentation order (a seek's: the one at the
    /// time asked for).
    Frame(Decoded),
    /// No more: the end (a seek's: nothing at or after the time, and
    /// nothing before it either).
    End,
    /// A stream whose data for it isn't fed yet: ask again when it is.
    Wait,
}

/// Where the player's frames come from: a file, or a stream the app feeds.
pub(super) trait Frames: Send {
    /// The next frame.
    fn next(&mut self) -> Result<Next, VideoError>;
    /// Go to `at`: the frame to show there (the first at or after it, or
    /// the last one if it's past the end).
    fn seek(&mut self, at: Duration) -> Result<Next, VideoError>;
    /// One frame's time (from the frame rate; 1/30 s if unknown).
    fn frame_time(&self) -> Duration;
    /// What decodes the frames now, where a decoder is open
    /// ([`Video::decoder`](super::Video::decoder)): the platform's may
    /// have handed the stream over to the software one.
    fn decoder(&self) -> Option<&'static str> {
        None
    }
    /// Whether playing on from `at` has what it needs (a stream: fed far
    /// enough ahead, picture and sound); a file always has.
    fn ready(&mut self, _at: Duration) -> bool {
        true
    }
    /// Playback stands at `at`: a stream asks the app for what will be
    /// needed, and lets go of what's long played.
    fn look_ahead(&mut self, _at: Duration) {}
    /// Playback waits for data at `at` (the sound at `sound`, where it
    /// plays): a stream asks now for what each track it waits for is
    /// missing, however far ahead the app is otherwise asked.
    fn ask_now(&mut self, _at: Duration, _sound: Option<Duration>) {}
}

/// The sound the picture follows: a file's audio track, or a stream's.
pub(super) trait SoundOut: Send {
    /// Whether there's no voice (one has to be started to play).
    fn stopped(&self) -> bool;
    /// Start a voice at media time `at`, running or held.
    fn start(&mut self, at: Duration, running: bool);
    /// Stop the voice (a seek, a loop, the video closing).
    fn stop(&mut self);
    /// A seek: silence the voice until the next start says where the sound
    /// goes on from (a file's keeps its voice for it); others stop it.
    fn hold(&mut self) {
        self.stop();
    }
    /// Whether the video loops.
    fn set_looping(&mut self, _looping: bool) {}
    /// The picture looped back to the start: a voice that goes on into
    /// its next pass carries on (a file's, while the video loops), any
    /// other stops, to start again with the first frame.
    fn loop_back(&mut self) {
        self.stop();
    }
    /// Hold the voice where it is, or carry on.
    fn set_running(&mut self, running: bool);
    /// The voice's volume (the video's, zero while muted).
    fn set_gain(&mut self, gain: f32);
    /// The playback rate: the voice's tempo.
    fn set_rate(&mut self, rate: f32);
    /// Play audio track `index` (of the video's list) from where the sound
    /// is. A stream's sound is what the app feeds: nothing to do.
    fn select(&mut self, _index: usize) -> Selected {
        Selected::Done
    }
    /// The media time being heard, while a voice plays; `None` without one
    /// (the player keeps time by the clock).
    fn now(&self) -> Option<Duration>;
    /// A stream's sound that has run out of what was fed (or found none
    /// where it had to start): playback waits.
    fn starving(&self) -> bool {
        false
    }
}

impl SoundOut for Sound {
    fn stopped(&self) -> bool {
        Sound::stopped(self)
    }
    fn start(&mut self, at: Duration, running: bool) {
        Sound::start(self, at, running);
    }
    fn stop(&mut self) {
        Sound::stop(self);
    }
    fn hold(&mut self) {
        Sound::hold(self);
    }
    fn set_looping(&mut self, looping: bool) {
        Sound::set_looping(self, looping);
    }
    fn loop_back(&mut self) {
        Sound::loop_back(self);
    }
    fn set_running(&mut self, running: bool) {
        Sound::set_running(self, running);
    }
    fn set_gain(&mut self, gain: f32) {
        Sound::set_gain(self, gain);
    }
    fn set_rate(&mut self, rate: f32) {
        Sound::set_rate(self, rate);
    }
    fn select(&mut self, index: usize) -> Selected {
        Sound::select(self, index)
    }
    fn now(&self) -> Option<Duration> {
        Sound::now(self)
    }
}

impl Frames for Stream {
    fn next(&mut self) -> Result<Next, VideoError> {
        Ok(match Stream::next(self)? {
            Some(d) => Next::Frame(d),
            None => Next::End,
        })
    }
    fn seek(&mut self, at: Duration) -> Result<Next, VideoError> {
        Ok(match Stream::seek(self, at)? {
            Some(d) => Next::Frame(d),
            None => Next::End,
        })
    }
    fn frame_time(&self) -> Duration {
        self.frame_time
    }
    fn decoder(&self) -> Option<&'static str> {
        Some(self.decoder.name())
    }
}

/// A video's file, decoded frame by frame in presentation order.
pub(super) struct Stream {
    source: Source,
    /// The container: `"mp4"`, `"matroska"`, `"webm"`.
    container: &'static str,
    demuxer: Box<dyn Demuxer>,
    stream: u32,
    time_base: TimeBase,
    decoder: Box<dyn FrameDecoder>,
    /// Decoded frames waiting for their turn, by time (and arrival).
    held: BTreeMap<(Duration, u64), Arc<ExternalImage>>,
    arrivals: u64,
    /// The demuxer said the end; the decoder was flushed.
    drained: bool,
    pub(super) duration: Option<Duration>,
    pub(super) size: PhysicalSize,
    /// One frame's time (from the frame rate; 1/30 s if unknown).
    pub(super) frame_time: Duration,
}

impl Stream {
    pub(super) fn open(source: Source, hardware: bool) -> Result<Self, VideoError> {
        let (demuxer, container) = open_demuxer(&source)?;
        let info = demuxer
            .streams()
            .iter()
            .find(|s| s.params.media_type == MediaType::Video)
            .ok_or_else(|| VideoError::Decode(format!("no video in this {container} file")))?
            .clone();
        let fps = info
            .params
            .frame_rate
            .filter(|r| r.num > 0 && r.den > 0)
            .map(|r| r.num as f64 / r.den as f64)
            .filter(|f| (1.0..=480.0).contains(f))
            .unwrap_or(30.0);
        let frame_time = Duration::from_secs_f64(1.0 / fps);
        let light = light::of_container(&source, container, &info.params, info.index);
        let decoder = make_decoder(&info.params, hardware, frame_time, light)?;
        let duration = demuxer
            .duration_micros()
            .filter(|&d| d > 0)
            .map(|d| Duration::from_micros(d as u64))
            .or_else(|| info.duration.map(|d| to_duration(d, info.time_base)));
        let size = PhysicalSize::new(
            info.params.width.unwrap_or(0),
            info.params.height.unwrap_or(0),
        );
        let mut me = Self {
            source,
            container,
            demuxer,
            stream: info.index,
            time_base: info.time_base,
            decoder,
            held: BTreeMap::new(),
            arrivals: 0,
            drained: false,
            duration,
            size,
            frame_time,
        };
        me.demuxer.set_active_streams(&[me.stream]);
        Ok(me)
    }

    pub(super) fn decoder_name(&self) -> &'static str {
        self.decoder.name()
    }

    /// The next frame in presentation order; `None` at the end.
    pub(super) fn next(&mut self) -> Result<Option<Decoded>, VideoError> {
        loop {
            for d in self.decoder.receive() {
                self.arrivals += 1;
                self.held.insert((d.time, self.arrivals), d.image);
            }
            if self.held.len() > self.decoder.reorder_depth()
                || (self.drained && !self.held.is_empty())
            {
                let ((time, _), image) = self.held.pop_first().expect("a held frame");
                if self.size.width == 0 {
                    self.size = image.size();
                }
                return Ok(Some(Decoded { time, image }));
            }
            if self.drained {
                return Ok(None);
            }
            match self.demuxer.next_packet() {
                Ok(p) if p.stream_index == self.stream => {
                    let pts = p.pts.map(|t| to_duration(t, p.time_base));
                    self.decoder.send(Coded {
                        data: &p.data,
                        pts,
                        key: p.flags.keyframe,
                    })?;
                }
                Ok(_) => {}
                Err(Error::Eof) => {
                    self.drained = true;
                    self.decoder.flush()?;
                }
                Err(e) => return Err(decode_err(e)),
            }
        }
    }

    /// Go to `at`: the frame to show there (the first at or after it, or
    /// the last one if it's past the end).
    pub(super) fn seek(&mut self, at: Duration) -> Result<Option<Decoded>, VideoError> {
        self.held.clear();
        self.drained = false;
        self.decoder.reset()?;
        if self
            .demuxer
            .seek_to(self.stream, to_ticks(at, self.time_base))
            .is_err()
        {
            // No index: read it again from the start.
            let (demuxer, _) = open_demuxer(&self.source)?;
            self.demuxer = demuxer;
            self.demuxer.set_active_streams(&[self.stream]);
        }
        // Within half a frame counts as there.
        let target = at.saturating_sub(self.frame_time / 2);
        let mut last = None;
        while let Some(d) = self.next()? {
            if d.time >= target {
                return Ok(Some(d));
            }
            last = Some(d);
        }
        Ok(last)
    }
}

/// Open the file (on the caller's thread, so what can't be played says so
/// at once) and start the player's thread, which the last handle's drop
/// joins: the decoder and the sound are closed on it, before it ends. Its sound plays through `audio`
/// (the process's, [`Audio::shared`], when `None`), opened only for a file
/// with an audio track this build decodes.
pub(super) fn start(
    source: Source,
    shared: Arc<Shared>,
    options: &VideoOptions,
    audio: Option<Audio>,
) -> Result<std::thread::JoinHandle<()>, VideoError> {
    let stream = Stream::open(source.clone(), options.hardware)?;
    // The audio tracks, and the one to play.
    let listed = sound::audio_tracks(&source, &*stream.demuxer, stream.container);
    let list: Vec<_> = listed.iter().map(|l| l.track.clone()).collect();
    let mut says: Vec<VideoSound> = listed.iter().map(|l| l.says.clone()).collect();
    let chosen = tracks::choose(&list, options.language.as_ref().map(|l| l.as_str()));
    let mut sound = None;
    if list.iter().any(|t| t.playable) {
        let audio = audio.unwrap_or_else(Audio::shared);
        if audio.backend() == "null" {
            // Nothing would be heard, and the null output's pace is no
            // better a clock than the player's own.
            for s in &mut says {
                if matches!(s, VideoSound::Plays { .. }) {
                    *s = VideoSound::Silent {
                        reason: "no audio output".into(),
                    };
                }
            }
        } else {
            let group = options
                .group
                .or_else(|| audio.group("video"))
                .unwrap_or(crate::audio::Group::MASTER);
            let indices = listed.iter().map(|l| l.index).collect();
            sound = Some(Sound::new(source, audio, group, indices, chosen));
        }
    }
    {
        let mut st = shared.lock();
        st.duration = stream.duration;
        st.size = stream.size;
        st.decoder = stream.decoder_name();
        st.sound = chosen.map_or(VideoSound::None, |i| says[i].clone());
        st.audio_tracks = list;
        st.track_sounds = says;
        st.audio_track = chosen;
    }
    spawn(stream, shared, sound)
}

/// Start the player's thread for a stream the app feeds: nothing is known
/// of it yet (its init segments come later), so nothing can fail here but
/// the thread.
pub(super) fn start_stream(
    store: Arc<super::fed::Store>,
    shared: Arc<Shared>,
    options: &VideoOptions,
) -> Result<std::thread::JoinHandle<()>, VideoError> {
    let frames = super::fed::FedVideo::new(store.clone(), shared.clone(), options.hardware);
    let sound = super::fed_sound::FedSound::new(store, options.group);
    spawn(frames, shared, Some(sound))
}

fn spawn<F: Frames + 'static, S: SoundOut + 'static>(
    frames: F,
    shared: Arc<Shared>,
    sound: Option<S>,
) -> Result<std::thread::JoinHandle<()>, VideoError> {
    std::thread::Builder::new()
        .name("stipple-video".into())
        .spawn(move || {
            // Said once `run` has returned (or panicked) and dropped the
            // decoder and the sound: what the last handle's drop waits for.
            let _exited = Exited(shared.clone());
            run(frames, shared, sound);
        })
        .map_err(|e| VideoError::Decode(format!("no thread for the player: {e}")))
}

/// Tells the handles the player's thread is over, when dropped.
struct Exited(Arc<Shared>);

impl Drop for Exited {
    fn drop(&mut self) {
        self.0.lock().exited = true;
        self.0.changed.notify_all();
    }
}

/// Frames this late are dropped (decoded, not shown), unless nothing has
/// been shown for a while.
const LATE: Duration = Duration::from_millis(60);

/// A picture this far behind (in real time) is caught up with: the frames
/// are sought to where the sound (or the clock) is, plus [`CATCH_UP_LEAD`],
/// rather than decoded one by one to there. A decoder slower than the
/// video's frame rate (at the playback rate) gets there.
const CATCH_UP: Duration = Duration::from_secs(1);

/// How far ahead of the clock a catch-up seeks (in real time): about what
/// the seek's decoding takes.
const CATCH_UP_LEAD: Duration = Duration::from_millis(500);

/// The player's own clock, while there's no sound to follow: media time
/// `media` is due at `at`, and it moves on at `rate` times real time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Anchor {
    at: Instant,
    media: Duration,
    rate: f64,
}

impl Anchor {
    pub(super) fn new(at: Instant, media: Duration, rate: f32) -> Self {
        Self {
            at,
            media,
            rate: f64::from(rate).max(1e-3),
        }
    }

    /// The media time at `now`.
    pub(super) fn media_at(&self, now: Instant) -> Duration {
        match now.checked_duration_since(self.at) {
            Some(d) => self.media + d.mul_f64(self.rate),
            None => self
                .media
                .saturating_sub((self.at - now).mul_f64(self.rate)),
        }
    }

    /// When media time `media` is due.
    pub(super) fn due(&self, media: Duration) -> Instant {
        match media.checked_sub(self.media) {
            Some(d) => self.at + d.div_f64(self.rate),
            None => self
                .at
                .checked_sub((self.media - media).div_f64(self.rate))
                .unwrap_or(self.at),
        }
    }

    /// The same clock moving on at `rate` from `now`: where it is doesn't
    /// jump.
    pub(super) fn with_rate(&self, now: Instant, rate: f32) -> Self {
        Self::new(now, self.media_at(now), rate)
    }
}

/// How long the player sleeps between two looks at the sound's clock while
/// a frame isn't due: the clock stops with the sound (a pause of its group,
/// an interruption, an underrun), so the frame's time can't just be slept to.
const SOUND_POLL: (Duration, Duration) = (Duration::from_millis(1), Duration::from_millis(10));

/// How often a stream waiting for data looks again (besides as each
/// segment is fed): its sound's thread writes what's fed without telling.
const BUFFER_POLL: Duration = Duration::from_millis(20);

fn run<F: Frames, S: SoundOut>(mut stream: F, shared: Arc<Shared>, mut sound: Option<S>) {
    // The next frame, decoded, not shown yet.
    let mut pending: Option<Decoded> = None;
    // The wall-clock instant a media time is due at, while playing without
    // sound.
    let mut anchor: Option<Anchor> = None;
    // The playback rate the clock moves on at.
    let mut rate = 1.0f32;
    // The sound's clock when last read: where the wall clock takes over if
    // the audio track ends before the picture.
    let mut heard: Option<Duration> = None;
    // Where a voice starts if one has to be: the first frame's time, a
    // seek's, a loop's.
    let mut sound_at: Option<Duration> = None;
    // Show the next frame at once, playing or not (the first, a seek's).
    let mut show_now = true;
    let mut last_shown = Instant::now();
    // The time of the frame showing.
    let mut last_time = Duration::ZERO;
    let mut ended = false;
    // The generation playback ended at: what's left of the sound plays out
    // until the app does something.
    let mut tail: Option<u64> = None;
    // A seek whose frame isn't fed yet (a stream): tried again as data
    // comes.
    let mut seeking: Option<Duration> = None;
    // Playing, waiting for data (a stream's picture or sound ran out): on
    // once what's needed is fed.
    let mut buffering = false;
    // The frames were sought ahead to catch up, and none shown since: the
    // next is shown however late it is, so a decoder far too slow still
    // shows a picture each time it catches up.
    let mut caught_up = false;
    loop {
        let (playing, looping, seek, generation, gain, new_rate, select) = {
            let mut st = shared.lock();
            if st.quit {
                return;
            }
            let gain = if st.muted { 0.0 } else { st.volume };
            let r = st.rate;
            (
                st.playing,
                st.looping,
                st.seek.take(),
                st.generation,
                gain,
                r,
                st.audio_select,
            )
        };
        if let Some(s) = &mut sound {
            s.set_gain(gain);
            s.set_rate(new_rate);
            s.set_looping(looping);
            if let Some(index) = select {
                match s.select(index) {
                    Selected::Done => {}
                    // A voice to start: where the next frame shows.
                    Selected::Start => sound_at = None,
                    Selected::Failed(reason) => {
                        shared.lock().sound = VideoSound::Silent { reason };
                    }
                }
            }
        }
        if let Some(index) = select {
            // Done (unless another was asked for meanwhile).
            let mut st = shared.lock();
            if st.audio_select == Some(index) {
                st.audio_select = None;
            }
        }
        if new_rate != rate {
            // The clock goes on from where it is, at the new rate.
            let now = Instant::now();
            anchor = anchor.map(|a| a.with_rate(now, new_rate));
            rate = new_rate;
        }
        // A media duration in real time, at the rate.
        let real = |media: Duration| media.div_f64(f64::from(rate));
        let wait = |timeout: Option<Duration>| {
            let st = shared.lock();
            let still = |st: &mut super::State| st.generation == generation && !st.quit;
            match timeout {
                Some(t) => drop(shared.changed.wait_timeout_while(st, t, still)),
                None => drop(shared.changed.wait_while(st, still)),
            }
        };
        // Buffering, not Loading, once something has been shown.
        let set_waiting = || {
            let change = {
                let st = shared.lock();
                st.frame.is_some() && st.status != VideoStatus::Buffering
            };
            if change {
                shared.set_status(VideoStatus::Buffering);
            }
        };
        if let Some(at) = seek {
            ended = false;
            anchor = None;
            heard = None;
            tail = None;
            buffering = false;
            if let Some(s) = &mut sound {
                s.hold();
            }
            seeking = Some(at);
        }
        if let Some(at) = seeking {
            match stream.seek(at) {
                Ok(Next::Wait) => {
                    // A loop back to the start can wait too. Never overwrite
                    // a newer seek requested while stream.seek was running.
                    shared.lock().target.get_or_insert(at);
                    set_waiting();
                    stream.look_ahead(at);
                    wait(None);
                    continue;
                }
                Ok(next) => {
                    seeking = None;
                    let frame = match next {
                        Next::Frame(f) => Some(f),
                        _ => None,
                    };
                    sound_at = Some(frame.as_ref().map_or(at, |f| f.time));
                    pending = frame;
                    show_now = true;
                }
                Err(e) => {
                    shared.set_status(VideoStatus::Failed(e));
                    return;
                }
            }
        }
        if ended && pending.is_none() {
            if looping && playing {
                // The last frame shows for its time, by the sound's clock
                // while there's sound.
                let end = last_time + stream.frame_time();
                if let Some(t) = sound.as_ref().and_then(|s| s.now())
                    && t < end
                {
                    heard = Some(t);
                    wait(Some(real(end - t).clamp(SOUND_POLL.0, SOUND_POLL.1)));
                    continue;
                }
                ended = false;
                match stream.seek(Duration::ZERO) {
                    Ok(Next::Frame(f)) => pending = Some(f),
                    Ok(Next::End) => pending = None,
                    Ok(Next::Wait) => {
                        // A stream whose start was let go of: asked for
                        // again, as a seek there.
                        if let Some(s) = &mut sound {
                            s.stop();
                        }
                        seeking = Some(Duration::ZERO);
                        continue;
                    }
                    Err(e) => {
                        shared.set_status(VideoStatus::Failed(e));
                        return;
                    }
                }
                sound_at = Some(pending.as_ref().map_or(Duration::ZERO, |f| f.time));
                if let Some(s) = &mut sound {
                    s.loop_back();
                }
                // Without sound, the first frame comes a frame's time after
                // the last.
                heard = None;
                anchor = pending
                    .as_ref()
                    .map(|f| Anchor::new(last_shown + real(stream.frame_time()), f.time, rate));
                continue;
            }
            if shared.lock().status != VideoStatus::Ended {
                let mut st = shared.lock();
                if st.generation == generation {
                    st.playing = false;
                }
                drop(st);
                tail = Some(generation);
                shared.set_status(VideoStatus::Ended);
            } else if tail != Some(generation)
                && let Some(s) = &mut sound
            {
                // Paused after the end: the sound's tail stops too.
                s.set_running(false);
            }
            wait(None);
            continue;
        }
        if !playing && !show_now {
            anchor = None;
            heard = None;
            buffering = false;
            if let Some(s) = &mut sound {
                s.set_running(false);
            }
            if matches!(
                shared.lock().status,
                VideoStatus::Playing | VideoStatus::Buffering
            ) {
                shared.set_status(VideoStatus::Paused);
            }
            wait(None);
            continue;
        }
        if buffering {
            // (A sound that couldn't start for lack of data is started
            // again below; one that ran out goes on once its thread has
            // written what was fed.)
            let sound_ok = sound.as_ref().is_none_or(|s| s.stopped() || !s.starving());
            if sound_ok && stream.ready(last_time) {
                buffering = false;
                anchor = None;
                heard = None;
            } else {
                // Held, picture and sound, until the app has fed enough.
                let heard_at = sound.as_ref().and_then(|s| s.now());
                if let Some(s) = &mut sound {
                    s.set_running(false);
                }
                anchor = None;
                heard = None;
                set_waiting();
                stream.look_ahead(last_time);
                stream.ask_now(last_time, heard_at);
                wait(Some(BUFFER_POLL));
                continue;
            }
        }
        stream.look_ahead(last_time);
        if pending.is_none() {
            match stream.next() {
                Ok(Next::Frame(f)) => pending = Some(f),
                Ok(Next::End) => {
                    ended = true;
                    show_now = false;
                    continue;
                }
                Ok(Next::Wait) => {
                    if playing && !show_now {
                        buffering = true;
                    } else {
                        // The first frame (or a paused one) isn't fed yet:
                        // wait for it.
                        wait(None);
                    }
                    continue;
                }
                Err(e) => {
                    shared.set_status(VideoStatus::Failed(e));
                    return;
                }
            }
        }
        let frame = pending.as_ref().expect("a pending frame");
        if playing && let Some(s) = &mut sound {
            // The sound starts with the picture: at the frame about to
            // show, or where the one showing is.
            if s.stopped() {
                s.start(*sound_at.get_or_insert(frame.time), true);
            } else {
                s.set_running(true);
            }
            if s.starving() {
                // Show the first frame even when its sound hasn't
                // arrived. Stay in Buffering until both are ready.
                buffering = true;
                if !show_now {
                    continue;
                }
            }
        }
        sound_at.get_or_insert(frame.time);
        let now = Instant::now();
        if !show_now {
            // Publish Playing only after the sound has started or
            // resumed. A view can pull audio as soon as we wake it.
            if matches!(
                shared.lock().status,
                VideoStatus::Paused | VideoStatus::Buffering
            ) {
                shared.set_status(VideoStatus::Playing);
            }
            // How late the frame is, in real time, and where the clock is.
            let (late, clock) = match sound.as_ref().and_then(|s| s.now()) {
                Some(t) => {
                    anchor = None;
                    heard = Some(t);
                    if t < frame.time {
                        wait(Some(real(frame.time - t).clamp(SOUND_POLL.0, SOUND_POLL.1)));
                        continue;
                    }
                    (real(t - frame.time), t)
                }
                None => {
                    // (Where the sound stopped, if it just did.)
                    let from = heard.take().unwrap_or(frame.time).min(frame.time);
                    let a = *anchor.get_or_insert(Anchor::new(now, from, rate));
                    let due = a.due(frame.time);
                    if now < due {
                        wait(Some(due - now));
                        continue;
                    }
                    (now - due, a.media_at(now))
                }
            };
            if late > CATCH_UP && !caught_up {
                // The decoder can't keep up (at this rate): skip ahead to
                // where the clock will be once the seek has decoded its way
                // there, rather than decode every frame between. The sound
                // plays on.
                let to = clock + CATCH_UP_LEAD.mul_f64(f64::from(rate));
                if stream.ready(to) {
                    caught_up = true;
                    match stream.seek(to) {
                        Ok(Next::Frame(f)) => {
                            pending = Some(f);
                            continue;
                        }
                        Ok(Next::End) => {
                            pending = None;
                            ended = true;
                            continue;
                        }
                        Ok(Next::Wait) => {
                            // (Not fed after all: a seek there, as the app's.)
                            pending = None;
                            if let Some(s) = &mut sound {
                                s.stop();
                            }
                            anchor = None;
                            heard = None;
                            seeking = Some(to);
                            continue;
                        }
                        Err(e) => {
                            shared.set_status(VideoStatus::Failed(e));
                            return;
                        }
                    }
                }
            }
            if late > LATE && now - last_shown < Duration::from_millis(250) && !caught_up {
                // Behind: skip this one for the next, unless it is the last
                // (playback ends on the last frame however late it is) or
                // the next isn't fed yet.
                match stream.next() {
                    Ok(Next::Frame(next)) => {
                        pending = Some(next);
                        continue;
                    }
                    Ok(Next::End) => ended = true,
                    Ok(Next::Wait) => {}
                    Err(e) => {
                        shared.set_status(VideoStatus::Failed(e));
                        return;
                    }
                }
            }
        } else if playing {
            anchor = Some(Anchor::new(now, frame.time, rate));
        }
        show_now = false;
        let frame = pending.take().expect("a pending frame");
        {
            let mut st = shared.lock();
            if st.size.width == 0 {
                st.size = frame.image.size();
            }
            // (The platform's decoder may have handed the stream over.)
            if let Some(name) = stream.decoder() {
                st.decoder = name;
            }
        }
        last_time = frame.time;
        caught_up = false;
        shared.show(VideoFrame {
            timestamp: frame.time,
            image: frame.image,
        });
        last_shown = now;
        let status = if buffering {
            VideoStatus::Buffering
        } else if playing {
            VideoStatus::Playing
        } else {
            VideoStatus::Paused
        };
        if shared.lock().status != status {
            shared.set_status(status);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Anchor;
    use std::time::{Duration, Instant};

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// The player's own clock (no sound) at a rate: frames are due by
    /// their time over the rate, and a change of rate goes on from where
    /// the clock is.
    #[test]
    fn the_clock_moves_on_at_the_rate() {
        let start = Instant::now();
        let a = Anchor::new(start, ms(1000), 2.0);
        assert_eq!(a.due(ms(1000)), start);
        assert_eq!(a.due(ms(1200)), start + ms(100));
        assert_eq!(a.media_at(start + ms(100)), ms(1200));
        // A frame before where the clock started was due before.
        assert_eq!(a.due(ms(800)), start.checked_sub(ms(100)).unwrap_or(start));
        // Half the speed from 0.1 s on: still at 1.2 s there, then slower.
        let b = a.with_rate(start + ms(100), 0.5);
        assert_eq!(b.media_at(start + ms(100)), ms(1200));
        assert_eq!(b.media_at(start + ms(300)), ms(1300));
        assert_eq!(b.due(ms(1300)), start + ms(300));
        // At 1 it's the wall clock.
        let c = Anchor::new(start, Duration::ZERO, 1.0);
        assert_eq!(c.due(ms(40)), start + ms(40));
    }
}
