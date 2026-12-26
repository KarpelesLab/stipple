//! Sound for games and apps: sound effects, streamed music, volume groups,
//! on every platform through the OS's own audio API.
//!
//! ```no_run
//! use std::time::Duration;
//! use stipple::audio::{Audio, Group, PlayParams, Sound, Waveform};
//!
//! let audio = Audio::shared(); // opens the default output once per process
//! let coin = Sound::tone(Waveform::Square, 1320.0, Duration::from_millis(80));
//! audio.play(&coin, PlayParams::default().volume(0.4));
//!
//! // Music streams from its encoded bytes, decoded as it plays.
//! # let bytes: Vec<u8> = coin.to_wav();
//! let music = audio
//!     .play_music(bytes, stipple::audio::MusicParams::default().looping(true))
//!     .unwrap();
//! audio.set_volume(Group::MUSIC, 0.5);
//! music.fade_out(Duration::from_secs(2));
//! ```
//!
//! - [`Audio`] is the mixer and its output device. It's cheap to clone and
//!   can be used from any thread (a game calls it from its frame update).
//! - [`Sound`] is decoded audio in memory, shared by every voice playing it:
//!   decoded from a file's bytes ([`Sound::decode`], [`Audio::load`]) or
//!   synthesized ([`Tone`], [`Sound::tone`]).
//! - [`Audio::play`] starts a [`Voice`]: a handle to stop it, fade it, or
//!   change its volume, pan and speed while it plays.
//! - [`Audio::play_music`] streams: it decodes a little ahead of what plays,
//!   on a worker thread, and loops between loop points.
//! - [`Audio::play_stream`] plays sound the app decodes itself (a stream from
//!   the network, a call, an emulator): it writes the samples into a
//!   [`StreamWriter`] as room comes free, and the [`StreamClock`] says how
//!   much has played, for a picture to follow.
//! - Every voice plays in a [`Group`]: [`Group::MASTER`] over
//!   [`Group::MUSIC`], [`Group::EFFECTS`] and any made with [`Audio::group`],
//!   each with a volume and a pause.
//!
//! The output plays in stereo, or on more channels where the device has
//! them (a 5.1 or 7.1 receiver): a surround stream plays on its own
//! channels there, and is folded down to stereo on a stereo device.
//! [`AudioOptions::stereo`] keeps it to stereo.
//!
//! Formats: PCM and float WAV always; Ogg Vorbis, MP3, FLAC, Opus, AAC
//! (ADTS, M4A), AC-3 and E-AC-3 (their elementary streams, MP4) with the
//! `audio` feature, which brings oxideav's decoders. Output stops while a
//! phone app is in the background or interrupted (a call, another app's
//! playback), and starts again afterwards: see [`session`]. See
//! `docs/audio.md`.

#[cfg(feature = "audio")]
mod ac3;
mod decode;
mod downmix;
mod feed;
mod limiter;
mod mixer;
mod output;
mod resample;
pub mod session;
mod sound;
mod stream;
#[cfg(test)]
mod stream_tests;
mod stretch;
mod synth;
#[cfg(test)]
mod tests;

pub use feed::StreamWriter;
pub use mixer::{AudioStats, Group, MAX_GROUPS, PlayParams, Voice};
pub use sound::Sound;
pub use stream::StreamClock;
pub use synth::{Tone, Waveform, note_frequency};

#[cfg(feature = "audio")]
#[cfg_attr(
    not(all(feature = "video", not(target_arch = "wasm32"))),
    allow(unused_imports)
)]
pub(crate) use ac3::Ac3Channels;
#[cfg_attr(
    not(all(feature = "video", not(target_arch = "wasm32"))),
    allow(unused_imports)
)]
pub(crate) use decode::PcmStream;
#[cfg_attr(
    not(all(feature = "video", not(target_arch = "wasm32"))),
    allow(unused_imports)
)]
pub(crate) use decode::cuts_priming;
#[cfg(feature = "audio")]
#[cfg_attr(
    not(all(feature = "video", not(target_arch = "wasm32"))),
    allow(unused_imports)
)]
pub(crate) use decode::oxide::{
    convert as convert_frame, decoder_for, emitted_format, reshape as reshape_frames,
};
#[cfg_attr(
    not(all(feature = "video", not(target_arch = "wasm32"))),
    allow(unused_imports)
)]
pub(crate) use downmix::{Downmix, Fit, Order, Speakers};

use mixer::{Renderer, Shared, Source};
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// Why a sound couldn't be decoded.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioError {
    /// A format (or a WAV encoding) this build can't decode; most need the
    /// `audio` feature.
    Unsupported(String),
    /// The data is damaged or not what it claims to be.
    Decode(String),
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AudioError::Unsupported(m) => write!(f, "unsupported audio: {m}"),
            AudioError::Decode(m) => write!(f, "audio decode error: {m}"),
        }
    }
}

impl std::error::Error for AudioError {}

/// How to play streamed music (see [`Audio::play_music`]).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MusicParams {
    /// Linear gain (see [`PlayParams::volume`]).
    pub volume: f32,
    /// Start over at the loop end (or the end), from the loop start.
    pub looping: bool,
    /// Where a loop starts again. The first time through plays from the top,
    /// so an intro can come before the loop.
    pub loop_start: Duration,
    /// Where a loop ends (and, when not looping, where playing stops);
    /// `None` for the end.
    pub loop_end: Option<Duration>,
    /// The group whose volume scales the music.
    pub group: Group,
    /// Rise from silence over this long.
    pub fade_in: Duration,
}

impl Default for MusicParams {
    fn default() -> Self {
        Self {
            volume: 1.0,
            looping: false,
            loop_start: Duration::ZERO,
            loop_end: None,
            group: Group::MUSIC,
            fade_in: Duration::ZERO,
        }
    }
}

impl MusicParams {
    /// Set [`volume`](Self::volume).
    pub fn volume(mut self, volume: f32) -> Self {
        self.volume = volume;
        self
    }
    /// Set [`looping`](Self::looping).
    pub fn looping(mut self, looping: bool) -> Self {
        self.looping = looping;
        self
    }
    /// Loop between `start` and `end` (`None` for the end of the track).
    pub fn loop_points(mut self, start: Duration, end: Option<Duration>) -> Self {
        self.looping = true;
        self.loop_start = start;
        self.loop_end = end;
        self
    }
    /// Set [`group`](Self::group).
    pub fn group(mut self, group: Group) -> Self {
        self.group = group;
        self
    }
    /// Set [`fade_in`](Self::fade_in).
    pub fn fade_in(mut self, fade_in: Duration) -> Self {
        self.fade_in = fade_in;
        self
    }
}

/// How [`Audio::with_options`] opens the output.
///
/// ```no_run
/// use stipple::audio::{Audio, AudioOptions};
/// // Two channels, whatever the device has.
/// let audio = Audio::with_options(AudioOptions::default().stereo(true));
/// assert_eq!(audio.channels(), 2);
/// ```
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioOptions {
    /// Play in stereo whatever the device has: a surround stream is folded
    /// down to two channels, as it is on a stereo device. (`false`: as
    /// many channels as the device says it has, up to eight.) Also set by
    /// `STIPPLE_AUDIO=stereo` in the environment.
    pub stereo: bool,
}

impl AudioOptions {
    /// Set [`stereo`](Self::stereo).
    pub fn stereo(mut self, stereo: bool) -> Self {
        self.stereo = stereo;
        self
    }
}

/// The mixer and the output it plays through. Clones share both; the output
/// closes when the last clone is dropped.
///
/// Most apps use one, [`Audio::shared`]. Every method can be called from any
/// thread and returns at once: changes reach the audio thread within one of
/// its buffers (a few milliseconds).
#[derive(Clone)]
pub struct Audio {
    inner: Arc<Inner>,
}

struct Inner {
    shared: Arc<Shared>,
    backend: &'static str,
    /// The output; `None` for an offline mixer.
    device: Option<Arc<Mutex<Box<dyn output::Device>>>>,
    /// An offline mixer's renderer, driven by [`Audio::render`].
    offline: Option<Mutex<Renderer>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if self.device.is_some() {
            session::output_closed();
        }
    }
}

impl fmt::Debug for Audio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Audio")
            .field("backend", &self.inner.backend)
            .field("rate", &self.inner.shared.rate)
            .finish()
    }
}

impl Default for Audio {
    fn default() -> Self {
        Self::new()
    }
}

impl Audio {
    /// Open the default output device. Where there's none (no sound card, no
    /// audio library, or `STIPPLE_AUDIO=null` in the environment), a silent
    /// null output plays instead, so the game works the same without sound.
    pub fn new() -> Audio {
        Self::with_options(AudioOptions::default())
    }

    /// Open the default output device as `options` say (see
    /// [`new`](Self::new)).
    pub fn with_options(options: AudioOptions) -> Audio {
        Self::open(false, options)
    }

    /// An `Audio` on the null output, whatever devices there are.
    #[cfg(test)]
    pub(crate) fn with_null_output() -> Audio {
        Self::open(true, AudioOptions::default())
    }

    fn open(null: bool, options: AudioOptions) -> Audio {
        let mut shared = None;
        let device = output::open(
            &mut |rate, speakers| {
                let s = Shared::new(rate, speakers);
                s.realtime.store(true, std::sync::atomic::Ordering::Relaxed);
                shared = Some(s.clone());
                let mut renderer = Renderer::new(s);
                Box::new(move |buf: &mut [f32]| renderer.render(buf))
            },
            null,
            options.stereo,
        );
        let backend = output::lock(&device).name();
        let shared = shared.expect("the output asked for a renderer");
        session::output_opened(&shared);
        Audio {
            inner: Arc::new(Inner {
                shared,
                backend,
                device: Some(device),
                offline: None,
            }),
        }
    }

    /// The process's audio, opened on first use and kept open: the handle a
    /// game reaches for from anywhere.
    pub fn shared() -> Audio {
        static SHARED: OnceLock<Audio> = OnceLock::new();
        SHARED.get_or_init(Audio::new).clone()
    }

    /// A mixer with no output, at `rate` frames per second: nothing plays
    /// until [`render`](Self::render) pulls the mix (to write it to a file,
    /// or in tests).
    pub fn offline(rate: u32) -> Audio {
        Self::offline_on(rate, Speakers::STEREO)
    }

    /// An offline mixer for an output of `speakers` (an output's: stereo
    /// if they aren't), whose [`render`](Self::render) takes frames of
    /// their channels.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn offline_on(rate: u32, speakers: Speakers) -> Audio {
        let shared = Shared::new(rate.max(1), speakers);
        Audio {
            inner: Arc::new(Inner {
                shared: shared.clone(),
                backend: "offline",
                device: None,
                offline: Some(Mutex::new(Renderer::new(shared))),
            }),
        }
    }

    /// Mix into `out` (interleaved stereo, so two samples per frame), for an
    /// [`offline`](Self::offline) mixer. Returns `false`, leaving `out`
    /// alone, for a mixer playing through a device.
    pub fn render(&self, out: &mut [f32]) -> bool {
        match &self.inner.offline {
            Some(r) => {
                output::lock(r).render(out);
                true
            }
            None => false,
        }
    }

    /// The output's sample rate, in frames per second (48 000 on most
    /// devices).
    pub fn rate(&self) -> u32 {
        self.inner.shared.rate
    }

    /// The output's channels: 2 for stereo (an offline mixer's, the null
    /// output's, and a device's that has no more or doesn't say), up to 8
    /// where the device has more (6 for 5.1, 8 for 7.1).
    pub fn channels(&self) -> u16 {
        self.inner.shared.speakers.len() as u16
    }

    /// Which output this plays through: `"coreaudio"`, `"wasapi"`,
    /// `"alsa"`, `"aaudio"`, `"webaudio"`, `"null"` (no device) or
    /// `"offline"`.
    pub fn backend(&self) -> &'static str {
        self.inner.backend
    }

    /// Decode `bytes` (see [`Sound::decode`]) and convert the sound to the
    /// output's rate, so it plays without per-sample rate conversion.
    pub fn load(&self, bytes: &[u8]) -> Result<Sound, AudioError> {
        Ok(Sound::decode(bytes)?.resampled(self.rate()))
    }

    /// Play `sound`. Any number of sounds (and the same sound any number of
    /// times) can play at once.
    pub fn play(&self, sound: &Sound, params: PlayParams) -> Voice {
        let data = sound.data.clone();
        let rate = data.rate;
        let mono = data.channels == 1;
        self.inner.shared.play(
            Source::Buffer {
                sound: data,
                pos: 0,
                looping: params.looping,
            },
            rate,
            mono,
            &params,
            None,
        )
    }

    /// Stream music from its encoded bytes: it's decoded a little at a time
    /// as it plays (on a worker thread; on the web, as the browser asks for
    /// audio), so a long track doesn't sit decoded in memory. Errors if the
    /// format isn't one this build decodes.
    pub fn play_music(
        &self,
        bytes: impl Into<Arc<[u8]>>,
        params: MusicParams,
    ) -> Result<Voice, AudioError> {
        let stream = decode::open(bytes.into())?;
        let rate = stream.rate();
        let frames = |d: Duration| (d.as_secs_f64() * f64::from(rate)).round() as u64;
        let consumer = stream::start(
            stream,
            stream::LoopPoints {
                looping: params.looping,
                start: frames(params.loop_start),
                end: params.loop_end.map(frames),
            },
            &self.inner.shared.speakers,
        );
        let p = PlayParams {
            volume: params.volume,
            pan: 0.0,
            speed: 1.0,
            tempo: 1.0,
            looping: false,
            group: params.group,
            fade_in: params.fade_in,
            paused: false,
        };
        Ok(self
            .inner
            .shared
            .play(Source::Stream(consumer), rate, false, &p, None))
    }

    /// Play sound the app decodes itself, at `rate` frames per second and
    /// `channels` samples a frame, written into the [`StreamWriter`] as it
    /// comes: a stream from the network, a call, an emulator's or a
    /// synthesizer's output, speech. It plays through the mixer like any
    /// voice: in `params`' group, converted to the output's rate as it
    /// plays, held while the app is in the background.
    ///
    /// `params` are a sound's ([`Audio::play`]'s), [`looping`](PlayParams::looping)
    /// aside (a stream has no end to loop from). A mono stream pans as a
    /// mono sound does; more than two channels play on the output's own
    /// where it has them, folded down to stereo where it hasn't (see
    /// [`StreamWriter::write`]).
    /// [`paused`](PlayParams::paused) holds it at its first frame, so the
    /// app can write some before it starts.
    ///
    /// The voice plays what's written as it comes, and silence while the
    /// writer is behind (an underrun, in [`stats`](Self::stats), once
    /// something has played); it ends once the writer has
    /// [ended](StreamWriter::end) and all of it was played, or when stopped.
    ///
    /// ```
    /// use std::time::Duration;
    /// use stipple::audio::{Audio, Group, PlayParams};
    ///
    /// let audio = Audio::offline(48_000);
    /// let params = PlayParams::default().group(Group::MUSIC).paused(true);
    /// let (voice, mut writer) = audio.play_stream(24_000, 2, params);
    /// // Interleaved stereo, written while the voice is held.
    /// let tone: Vec<f32> = (0..24_000)
    ///     .flat_map(|i| {
    ///         let s = (i as f32 * 440.0 / 24_000.0 * std::f32::consts::TAU).sin() * 0.25;
    ///         [s, s]
    ///     })
    ///     .collect();
    /// let taken = writer.write(&tone);
    /// assert_eq!(taken, tone.len()); // a second fits
    /// voice.resume();
    /// writer.end();
    ///
    /// let mut out = vec![0.0; 2 * 49_000];
    /// audio.render(&mut out); // the output plays it (and a little silence)
    /// assert!(!voice.is_playing());
    /// assert_eq!(voice.position(), Duration::from_secs(1));
    /// ```
    ///
    /// # Panics
    /// If `channels` or `rate` is 0.
    pub fn play_stream(
        &self,
        rate: u32,
        channels: u16,
        params: PlayParams,
    ) -> (Voice, StreamWriter) {
        assert!(channels > 0, "a stream has at least one channel");
        let from = Order::Wave.positions(usize::from(channels));
        self.play_stream_at(rate, &from, params)
    }

    /// [`play_stream`](Self::play_stream) of frames whose channels stand
    /// at `from` (one to eight; a decoder's layout, where it isn't WAVE's
    /// order): a video stream's sound, decoded as it's fed.
    ///
    /// # Panics
    /// If `from` is empty or `rate` is 0.
    pub(crate) fn play_stream_at(
        &self,
        rate: u32,
        from: &[Option<oxideav_core::ChannelPosition>],
        params: PlayParams,
    ) -> (Voice, StreamWriter) {
        assert!(!from.is_empty(), "a stream has at least one channel");
        assert!(rate > 0, "a stream's rate can't be 0");
        let writer = StreamWriter::at(rate, from, &self.inner.shared.speakers);
        let ring = writer.ring().clone();
        let p = PlayParams {
            looping: false,
            ..params
        };
        let voice = self.inner.shared.play(
            Source::Fed(feed::FedConsumer::new(ring.clone(), rate)),
            rate,
            from.len() == 1,
            &p,
            Some(StreamClock::new(ring, rate)),
        );
        (voice, writer)
    }

    /// Play `stream` (a video's audio track, decoded by its player) as
    /// streamed music is: decoded ahead on a worker thread, from where the
    /// stream stands to its end. `paused` holds it at its first frame until
    /// [`Voice::resume`]. The clock says how much of it the output has
    /// played, which is what the video shows its frames against.
    #[cfg_attr(
        not(all(feature = "video", not(target_arch = "wasm32"))),
        allow(dead_code)
    )]
    pub(crate) fn play_decoded(
        &self,
        stream: Box<dyn PcmStream>,
        params: PlayParams,
        paused: bool,
    ) -> (Voice, StreamClock) {
        let rate = stream.rate();
        let consumer = stream::start(
            stream,
            stream::LoopPoints {
                looping: false,
                start: 0,
                end: None,
            },
            &self.inner.shared.speakers,
        );
        let clock = consumer.clock(rate);
        let p = PlayParams {
            pan: 0.0,
            speed: 1.0,
            looping: false,
            paused,
            ..params
        };
        let voice = self
            .inner
            .shared
            .play(Source::Stream(consumer), rate, false, &p, None);
        (voice, clock)
    }

    /// How long after the output asks for a buffer its start is heard, as
    /// far as the output says now (it measures as it plays, so this moves a
    /// little, and with the device the sound goes to). Zero where there's
    /// nothing to say: the offline mixer, the null output.
    ///
    /// A [`StreamClock`] says what the output has taken of a stream; less
    /// this, it's what is being heard, which a picture shown with the sound
    /// follows. Ask each time: it's cheap, and it changes.
    pub fn output_latency(&self) -> Duration {
        match &self.inner.device {
            Some(d) => output::lock(d).latency(),
            None => Duration::ZERO,
        }
    }

    /// The group named `name`, made the first time (`None` once there are
    /// [`MAX_GROUPS`]). `"master"`, `"music"` and `"effects"` name the
    /// built-in groups.
    pub fn group(&self, name: &str) -> Option<Group> {
        self.inner.shared.group(name)
    }

    /// Set a group's volume (linear: 1 is unchanged, 0 silent). Voices
    /// follow smoothly.
    pub fn set_volume(&self, group: Group, volume: f32) {
        self.inner.shared.set_volume(group, volume);
    }

    /// A group's volume.
    pub fn volume(&self, group: Group) -> f32 {
        self.inner.shared.volume(group)
    }

    /// Hold every voice in `group` where it is (pausing
    /// [`Group::MASTER`] holds everything, like [`pause_all`](Self::pause_all)).
    pub fn pause_group(&self, group: Group) {
        self.inner.shared.set_group_paused(group, true);
    }

    /// Carry on after [`pause_group`](Self::pause_group).
    pub fn resume_group(&self, group: Group) {
        self.inner.shared.set_group_paused(group, false);
    }

    /// Whether `group` is paused.
    pub fn is_group_paused(&self, group: Group) -> bool {
        self.inner.shared.group_paused(group)
    }

    /// Hold everything (a pause menu); [`resume_all`](Self::resume_all)
    /// carries on where it was.
    pub fn pause_all(&self) {
        self.inner.shared.set_paused(true);
    }

    /// Carry on after [`pause_all`](Self::pause_all).
    pub fn resume_all(&self) {
        self.inner.shared.set_paused(false);
    }

    /// Whether everything is paused.
    pub fn is_paused(&self) -> bool {
        self.inner.shared.paused()
    }

    /// Stop every voice, fading out over `fade` (zero stops at once).
    pub fn stop_all(&self, fade: Duration) {
        self.inner.shared.stop_all(fade);
    }

    /// Counters: frames pulled, callbacks, voices, music underruns.
    pub fn stats(&self) -> AudioStats {
        self.inner.shared.stats()
    }
}

/// The app went to the background or came back (from the lifecycle events):
/// stop or restart every output (through the [`session`], which also knows
/// of interruptions).
pub(crate) fn set_app_background(background: bool) {
    session::feed(session::Input::Background(background));
}
