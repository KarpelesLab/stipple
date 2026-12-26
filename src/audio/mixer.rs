//! The mixer: voices summed into one stream at the device's rate, of the
//! device's channels (stereo, or more where the device has them: see
//! [`downmix`](super::downmix)), through a limiter.
//!
//! The game's thread talks to the mixer through [`Shared`]: commands go into a
//! short queue (locked only to push or to swap it out), group volumes and the
//! pause flags are atomics. The real-time side, [`Renderer`], owns the voices;
//! the output callback calls [`Renderer::render`], which only `try_lock`s the
//! queue, so a game thread holding it never stalls the audio thread.

use super::downmix::{Frame, MAX_CHANNELS, Route, Speakers};
use super::feed::FedConsumer;
use super::limiter::Limiter;
use super::sound::SoundData;
use super::stream::{Consumer, StreamClock};
use super::stretch::{Pulled, Stretch, sanitize_tempo};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

/// How many volume groups there can be, the three built-in ones included.
pub const MAX_GROUPS: usize = 32;

/// Frames mixed per block. Gains (volume, pan, fades, group volumes) move in
/// a straight line across each block, so no change clicks.
pub(crate) const BLOCK: usize = 256;

/// A volume group: every voice plays in one, and each group has a volume (for
/// a settings screen's sliders) and can be paused on its own.
///
/// [`MASTER`](Self::MASTER) scales every group. [`MUSIC`](Self::MUSIC) and
/// [`EFFECTS`](Self::EFFECTS) are there from the start; make more with
/// [`Audio::group`](super::Audio::group).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Group(pub(crate) u8);

impl Group {
    /// The master volume, over every other group.
    pub const MASTER: Group = Group(0);
    /// Music ([`Audio::play_music`](super::Audio::play_music)'s default).
    pub const MUSIC: Group = Group(1);
    /// Sound effects ([`Audio::play`](super::Audio::play)'s default).
    pub const EFFECTS: Group = Group(2);

    /// The group's index, from 0 (master) up to [`MAX_GROUPS`].
    pub fn index(self) -> usize {
        usize::from(self.0)
    }
}

/// How to play a sound (see [`Audio::play`](super::Audio::play)) or a
/// stream the app writes ([`Audio::play_stream`](super::Audio::play_stream)).
///
/// ```
/// use stipple::audio::{Group, PlayParams};
/// let p = PlayParams::default().volume(0.5).pan(-1.0).speed(1.5);
/// assert_eq!(p.group, Group::EFFECTS);
/// assert!(!p.paused);
/// // Half as fast again, at its own pitch.
/// let podcast = PlayParams::default().tempo(1.5);
/// assert_eq!(podcast.tempo, 1.5);
/// ```
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayParams {
    /// Linear gain: 1 plays the sound as recorded, 0 is silent. Above 1
    /// amplifies (where the mix would go past full scale, the mixer's
    /// limiter turns it down).
    pub volume: f32,
    /// Stereo position, from -1 (left) through 0 (centre) to 1 (right),
    /// between the front left and right speakers. A stream of more than
    /// two channels plays them where they stand, and isn't panned.
    pub pan: f32,
    /// Playback speed: 2 plays twice as fast and an octave higher, 0.5 half
    /// as fast and an octave lower.
    pub speed: f32,
    /// Tempo: 2 plays twice as fast and 0.5 half as fast, at the sound's
    /// own pitch (time-stretched, not resampled), from 0.25 to 4. The
    /// clock of a stream ([`StreamClock`]) and a voice's
    /// [`position`](Voice::position) count the sound's own time, which
    /// moves on at the tempo. 1 plays the sound through as it is.
    pub tempo: f32,
    /// Start over at the end until stopped.
    pub looping: bool,
    /// The group whose volume scales this sound.
    pub group: Group,
    /// Rise from silence over this long instead of starting at full volume.
    pub fade_in: Duration,
    /// Start held at the first frame, until [`Voice::resume`]: for sound
    /// that has to start with something else (a stream's first frame with
    /// a video's first picture), started when that is ready.
    pub paused: bool,
}

impl Default for PlayParams {
    fn default() -> Self {
        Self {
            volume: 1.0,
            pan: 0.0,
            speed: 1.0,
            tempo: 1.0,
            looping: false,
            group: Group::EFFECTS,
            fade_in: Duration::ZERO,
            paused: false,
        }
    }
}

impl PlayParams {
    /// Set [`volume`](Self::volume).
    pub fn volume(mut self, volume: f32) -> Self {
        self.volume = volume;
        self
    }
    /// Set [`pan`](Self::pan).
    pub fn pan(mut self, pan: f32) -> Self {
        self.pan = pan;
        self
    }
    /// Set [`speed`](Self::speed).
    pub fn speed(mut self, speed: f32) -> Self {
        self.speed = speed;
        self
    }
    /// Set [`tempo`](Self::tempo).
    pub fn tempo(mut self, tempo: f32) -> Self {
        self.tempo = tempo;
        self
    }
    /// Set [`looping`](Self::looping).
    pub fn looping(mut self, looping: bool) -> Self {
        self.looping = looping;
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
    /// Set [`paused`](Self::paused).
    pub fn paused(mut self, paused: bool) -> Self {
        self.paused = paused;
        self
    }
}

/// A sound that is playing (or was): stop it, change its volume, pan or
/// speed, or fade it, from any thread.
///
/// Dropping the handle leaves the sound playing; it ends on its own (or, when
/// looping, plays until [`stop`](Self::stop) or
/// [`Audio::stop_all`](super::Audio::stop_all)).
#[derive(Clone)]
pub struct Voice {
    id: u64,
    state: Arc<VoiceState>,
    shared: Weak<Shared>,
}

impl fmt::Debug for Voice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Voice")
            .field("id", &self.id)
            .field("playing", &self.is_playing())
            .finish()
    }
}

impl Voice {
    fn send(&self, cmd: Cmd) {
        if let Some(shared) = self.shared.upgrade() {
            shared.push(cmd);
        }
    }

    /// Stop now (over 5 ms, so it doesn't click).
    pub fn stop(&self) {
        self.fade_out(Duration::from_millis(5));
    }

    /// Fade to silence over `duration`, then stop.
    pub fn fade_out(&self, duration: Duration) {
        let frames = self.frames(duration);
        self.send(Cmd::Fade {
            id: self.id,
            to: 0.0,
            frames,
            stop: true,
        });
    }

    /// Move the volume to `volume` over `duration`, and keep playing.
    pub fn fade_to(&self, volume: f32, duration: Duration) {
        let frames = self.frames(duration);
        self.send(Cmd::Fade {
            id: self.id,
            to: sanitize_volume(volume),
            frames,
            stop: false,
        });
    }

    /// Set the volume (see [`PlayParams::volume`]).
    pub fn set_volume(&self, volume: f32) {
        self.fade_to(volume, Duration::ZERO);
    }

    /// Set the stereo position (see [`PlayParams::pan`]).
    pub fn set_pan(&self, pan: f32) {
        self.send(Cmd::Pan(self.id, sanitize_pan(pan)));
    }

    /// Set the playback speed (see [`PlayParams::speed`]).
    pub fn set_speed(&self, speed: f32) {
        self.send(Cmd::Speed(self.id, sanitize_speed(speed)));
    }

    /// Set the tempo (see [`PlayParams::tempo`]): faster or slower at the
    /// sound's own pitch, from the next 40 ms of it on, its position
    /// moving on from where it is.
    pub fn set_tempo(&self, tempo: f32) {
        let tempo = sanitize_tempo(tempo);
        // The stretcher is made here, off the audio thread, the first time
        // the voice needs one.
        let stretch = (tempo != 1.0 && !self.state.stretch.swap(true, Ordering::AcqRel))
            .then(|| Box::new(Stretch::new(self.state.rate, self.state.channels)));
        self.send(Cmd::Tempo(self.id, tempo, stretch));
    }

    /// Hold this voice where it is; [`resume`](Self::resume) carries on.
    pub fn pause(&self) {
        self.state.paused.store(true, Ordering::Release);
        self.send(Cmd::Pause(self.id, true));
    }

    /// Carry on after [`pause`](Self::pause).
    pub fn resume(&self) {
        self.state.paused.store(false, Ordering::Release);
        self.send(Cmd::Pause(self.id, false));
    }

    /// Whether the voice is still playing (or paused): `false` once it ended
    /// or was stopped.
    pub fn is_playing(&self) -> bool {
        self.state.playing.load(Ordering::Acquire)
    }

    /// Whether the voice is held by [`pause`](Self::pause) or was started
    /// [paused](PlayParams::paused) (as far as the handles know: cleared by
    /// `resume`).
    pub fn is_paused(&self) -> bool {
        self.state.paused.load(Ordering::Acquire)
    }

    /// Where in its sound the voice is playing: the time into the sound (or,
    /// for streamed music, the time played since it started, loops
    /// included), as of the output's last buffer. A player's elapsed time
    /// and seek bar read it. For a stream the app writes, its
    /// [clock](super::StreamClock::played).
    pub fn position(&self) -> Duration {
        if let Some(clock) = &self.state.clock {
            return clock.played();
        }
        let frames = self.state.position.load(Ordering::Acquire);
        Duration::from_secs_f64(frames as f64 / f64::from(self.state.rate.max(1)))
    }

    /// Jump to `at` into the sound (clamped to its end, which ends the
    /// voice), keeping the volume, pan, speed and pause. Only sounds played
    /// from memory ([`Audio::play`](super::Audio::play)) can seek; streamed
    /// music ignores it, and a stream the app writes seeks by
    /// [`StreamWriter::flush`](super::StreamWriter::flush).
    pub fn seek(&self, at: Duration) {
        let frame = (at.as_secs_f64() * f64::from(self.state.rate.max(1))).round() as u64;
        if self.state.seekable {
            self.state.position.store(frame, Ordering::Release);
        }
        self.send(Cmd::Seek(self.id, frame));
    }

    /// The voice's number, which no other voice of its mixer has.
    #[cfg(all(test, feature = "video", not(target_arch = "wasm32")))]
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    fn frames(&self, d: Duration) -> u32 {
        let rate = self.shared.upgrade().map_or(48_000, |s| s.rate);
        duration_frames(d, rate)
    }
}

fn duration_frames(d: Duration, rate: u32) -> u32 {
    (d.as_secs_f64() * f64::from(rate))
        .round()
        .min(f64::from(u32::MAX)) as u32
}

fn sanitize_speed(speed: f32) -> f32 {
    if speed.is_finite() {
        speed.clamp(1.0 / 64.0, 64.0)
    } else {
        1.0
    }
}

fn sanitize_volume(volume: f32) -> f32 {
    if volume.is_finite() {
        volume.max(0.0)
    } else {
        0.0
    }
}

fn sanitize_pan(pan: f32) -> f32 {
    if pan.is_finite() {
        pan.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

/// What a voice shares with its handles.
#[derive(Debug)]
struct VoiceState {
    playing: AtomicBool,
    paused: AtomicBool,
    /// Source frames into the sound, as of the last buffer.
    position: AtomicU64,
    /// The source's frame rate.
    rate: u32,
    /// Channels in the frames the voice reads.
    channels: usize,
    /// Whether the source can seek (a sound in memory).
    seekable: bool,
    /// A stream the app writes: its clock is the voice's position.
    clock: Option<StreamClock>,
    /// A stretcher was made for it (to play at a tempo).
    stretch: AtomicBool,
}

/// A request from the game's side to the real-time side.
enum Cmd {
    Play(Box<VoiceRt>),
    Fade {
        id: u64,
        to: f32,
        frames: u32,
        stop: bool,
    },
    Pan(u64, f32),
    Speed(u64, f32),
    /// A tempo, and the stretcher to play it with if the voice has none.
    Tempo(u64, f32, Option<Box<Stretch>>),
    Pause(u64, bool),
    Seek(u64, u64),
    StopAll(u32),
}

/// Mixer counters, for diagnostics and tests (see
/// [`Audio::stats`](super::Audio::stats)).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioStats {
    /// Frames (one sample per channel) the output pulled from the mixer.
    pub frames: u64,
    /// Times the output asked for audio.
    pub callbacks: u64,
    /// Voices playing (or paused) when the output last asked.
    pub voices: u32,
    /// Frames of streamed music that weren't decoded in time (played as
    /// silence).
    pub underruns: u64,
}

/// The game's side of the mixer.
pub(crate) struct Shared {
    pub(crate) rate: u32,
    /// The output's speakers: what the mixer fills.
    pub(crate) speakers: Speakers,
    cmds: Mutex<Vec<Cmd>>,
    group_volume: [AtomicU32; MAX_GROUPS],
    group_paused: [AtomicBool; MAX_GROUPS],
    group_names: Mutex<Vec<String>>,
    paused: AtomicBool,
    /// Plays through a device: its buffers are stamped with the time they
    /// were asked for, for [`StreamClock`](super::stream::StreamClock)s.
    pub(crate) realtime: AtomicBool,
    /// A gain over the master volume while the system asks for quieter
    /// sound (see [`session`](super::session)); 1 otherwise.
    duck: AtomicU32,
    next_id: AtomicU64,
    frames: AtomicU64,
    callbacks: AtomicU64,
    voices: AtomicU32,
    pub(crate) underruns: AtomicU64,
    /// Voices that ended, handed back so their buffers are freed here and not
    /// on the audio thread.
    #[allow(clippy::vec_box)]
    trash: Mutex<Vec<Box<VoiceRt>>>,
    /// Stretchers made for a voice that had ended (or had one), likewise.
    #[allow(clippy::vec_box)]
    stretch_trash: Mutex<Vec<Box<Stretch>>>,
}

impl fmt::Debug for Shared {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shared")
            .field("rate", &self.rate)
            .field("speakers", &self.speakers)
            .finish()
    }
}

impl Shared {
    /// A mixer at `rate` for an output of `speakers` (an output's: see
    /// [`Speakers::output`]).
    pub(crate) fn new(rate: u32, speakers: Speakers) -> Arc<Self> {
        Arc::new(Self {
            rate,
            speakers: speakers.output(),
            cmds: Mutex::new(Vec::with_capacity(64)),
            group_volume: std::array::from_fn(|_| AtomicU32::new(1.0f32.to_bits())),
            group_paused: std::array::from_fn(|_| AtomicBool::new(false)),
            group_names: Mutex::new(vec!["master".into(), "music".into(), "effects".into()]),
            paused: AtomicBool::new(false),
            realtime: AtomicBool::new(false),
            duck: AtomicU32::new(1.0f32.to_bits()),
            next_id: AtomicU64::new(1),
            frames: AtomicU64::new(0),
            callbacks: AtomicU64::new(0),
            voices: AtomicU32::new(0),
            underruns: AtomicU64::new(0),
            trash: Mutex::new(Vec::with_capacity(64)),
            stretch_trash: Mutex::new(Vec::with_capacity(16)),
        })
    }

    fn push(&self, cmd: Cmd) {
        lock(&self.cmds).push(cmd);
    }

    /// Free the voices the audio thread handed back.
    fn collect_trash(&self) {
        let dead = std::mem::take(&mut *lock(&self.trash));
        drop(dead);
        let unused = std::mem::take(&mut *lock(&self.stretch_trash));
        drop(unused);
    }

    /// Start a voice playing `source`, whose frames run at `source_rate`
    /// (held from its first frame until resumed if `p.paused`); `clock`, a
    /// stream's clock that is the voice's position.
    pub(crate) fn play(
        self: &Arc<Self>,
        source: Source,
        source_rate: u32,
        mono: bool,
        p: &PlayParams,
        clock: Option<StreamClock>,
    ) -> Voice {
        self.collect_trash();
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let paused = p.paused;
        let tempo = sanitize_tempo(p.tempo);
        // Mono and stereo play in the fronts, panned; more channels where
        // they stand.
        let speakers = source.speakers();
        let width = speakers.len();
        let route = (speakers != Speakers::STEREO)
            .then(|| Route::new(speakers.positions(), &self.speakers));
        let stretch = (tempo != 1.0).then(|| {
            let mut s = Box::new(Stretch::new(source_rate, width));
            s.set_tempo(tempo);
            s
        });
        let state = Arc::new(VoiceState {
            playing: AtomicBool::new(true),
            paused: AtomicBool::new(paused),
            position: AtomicU64::new(0),
            rate: source_rate.max(1),
            channels: width,
            seekable: matches!(source, Source::Buffer { .. }),
            clock,
            stretch: AtomicBool::new(stretch.is_some()),
        });
        let fade_frames = duration_frames(p.fade_in, self.rate);
        let volume = sanitize_volume(p.volume);
        let v = VoiceRt {
            id,
            state: state.clone(),
            source,
            mono,
            width,
            route,
            group: p.group.index().min(MAX_GROUPS - 1),
            volume: if fade_frames > 0 { 0.0 } else { volume },
            pan: sanitize_pan(p.pan),
            speed: sanitize_speed(p.speed),
            stretch,
            fed: 0,
            base_step: f64::from(source_rate.max(1)) / f64::from(self.rate),
            fade: (fade_frames > 0).then_some(Fade {
                from: 0.0,
                to: volume,
                total: fade_frames,
                done: 0,
                stop: false,
            }),
            paused,
            hist: [[0.0; MAX_CHANNELS]; 4],
            frac: 0.0,
            tail: 0,
            primed: false,
            last_gain: None,
            advanced: 0,
            idle: false,
            ended: false,
            done: false,
        };
        self.push(Cmd::Play(Box::new(v)));
        Voice {
            id,
            state,
            shared: Arc::downgrade(self),
        }
    }

    pub(crate) fn stop_all(&self, fade: Duration) {
        self.push(Cmd::StopAll(duration_frames(fade, self.rate)));
    }

    /// The group named `name`, made if there's none yet (`None` once all
    /// [`MAX_GROUPS`] are taken).
    pub(crate) fn group(&self, name: &str) -> Option<Group> {
        let mut names = lock(&self.group_names);
        if let Some(i) = names.iter().position(|n| n == name) {
            return Some(Group(i as u8));
        }
        if names.len() >= MAX_GROUPS {
            return None;
        }
        names.push(name.to_owned());
        Some(Group((names.len() - 1) as u8))
    }

    pub(crate) fn set_volume(&self, g: Group, volume: f32) {
        if let Some(slot) = self.group_volume.get(g.index()) {
            slot.store(sanitize_volume(volume).to_bits(), Ordering::Relaxed);
        }
    }

    pub(crate) fn volume(&self, g: Group) -> f32 {
        self.group_volume
            .get(g.index())
            .map_or(0.0, |v| f32::from_bits(v.load(Ordering::Relaxed)))
    }

    pub(crate) fn set_group_paused(&self, g: Group, paused: bool) {
        if g == Group::MASTER {
            self.set_paused(paused);
        } else if let Some(slot) = self.group_paused.get(g.index()) {
            slot.store(paused, Ordering::Relaxed);
        }
    }

    pub(crate) fn group_paused(&self, g: Group) -> bool {
        if g == Group::MASTER {
            return self.paused();
        }
        self.group_paused
            .get(g.index())
            .is_some_and(|p| p.load(Ordering::Relaxed))
    }

    pub(crate) fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    /// Scale everything by `gain` (voices follow smoothly), apart from the
    /// master volume the app set.
    pub(crate) fn set_duck(&self, gain: f32) {
        self.duck
            .store(sanitize_volume(gain).to_bits(), Ordering::Relaxed);
    }

    /// The master volume as it plays: the app's, times the duck.
    fn master_gain(&self) -> f32 {
        self.volume(Group::MASTER) * f32::from_bits(self.duck.load(Ordering::Relaxed))
    }

    pub(crate) fn paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub(crate) fn stats(&self) -> AudioStats {
        self.collect_trash();
        AudioStats {
            frames: self.frames.load(Ordering::Relaxed),
            callbacks: self.callbacks.load(Ordering::Relaxed),
            voices: self.voices.load(Ordering::Relaxed),
            underruns: self.underruns.load(Ordering::Relaxed),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Where a voice's frames come from.
pub(crate) enum Source {
    /// A decoded sound, from memory.
    Buffer {
        sound: Arc<SoundData>,
        pos: usize,
        looping: bool,
    },
    /// Music decoded as it plays.
    Stream(Consumer),
    /// A stream the app writes.
    Fed(FedConsumer),
}

impl Source {
    /// Where the channels of its frames stand: stereo for a sound (a mono
    /// one's sample in both), a stream's ring's.
    fn speakers(&self) -> Speakers {
        match self {
            Source::Buffer { .. } => Speakers::STEREO,
            Source::Stream(c) => c.speakers(),
            Source::Fed(c) => c.speakers(),
        }
    }

    /// The voice isn't mixed this block.
    fn idle(&mut self) {
        match self {
            Source::Stream(c) => c.idle(),
            Source::Fed(c) => c.idle(),
            Source::Buffer { .. } => {}
        }
    }

    /// Whether the frames the voice read ahead are from before a flush it
    /// hasn't reached (a stream's seek), so to drop.
    fn flushed(&self) -> bool {
        match self {
            Source::Stream(c) => c.flushed(),
            Source::Fed(c) => c.flushed(),
            Source::Buffer { .. } => false,
        }
    }

    /// Tell the clock of a stream what was heard: what was read less
    /// `lag` frames (a stretcher's read ahead), moving on at `tempo` of
    /// the stream's frames per frame heard.
    fn publish(&mut self, stamp: u64, buffer: u64, lag: f64, tempo: f64) {
        match self {
            Source::Stream(c) => c.publish_heard(stamp, buffer, lag, tempo),
            Source::Fed(c) => c.publish_heard(stamp, buffer, lag, tempo),
            Source::Buffer { .. } => {}
        }
    }

    /// The voice is over: tell a stream's producer.
    fn close(&self) {
        match self {
            Source::Stream(c) => c.close(),
            Source::Fed(c) => c.close(),
            Source::Buffer { .. } => {}
        }
    }

    /// The next frame (of its [`speakers`](Self::speakers); a mono sound
    /// repeats its sample in both): one of the stream's, or silence while
    /// a stream's writer is behind, or the end.
    fn pull(&mut self, shared: &Shared) -> Pulled {
        match self {
            Source::Buffer {
                sound,
                pos,
                looping,
            } => {
                let frames = sound.frames();
                if *pos >= frames {
                    if *looping && frames > 0 {
                        *pos = 0;
                    } else {
                        return Pulled::End;
                    }
                }
                let f = sound.frame(*pos);
                *pos += 1;
                Pulled::Frame(f)
            }
            Source::Stream(c) => c.pull(&shared.underruns),
            Source::Fed(c) => c.pull(&shared.underruns),
        }
    }
}

struct Fade {
    from: f32,
    to: f32,
    total: u32,
    done: u32,
    stop: bool,
}

/// A voice, on the real-time side.
pub(crate) struct VoiceRt {
    id: u64,
    state: Arc<VoiceState>,
    source: Source,
    mono: bool,
    /// Channels in its frames.
    width: usize,
    /// How its channels reach the output's, for a stream of more than
    /// two; `None` for stereo (a mono sound's in both), panned between the
    /// fronts.
    route: Option<Route>,
    group: usize,
    volume: f32,
    pan: f32,
    speed: f32,
    /// Plays it at a tempo, once one was asked for.
    stretch: Option<Box<Stretch>>,
    /// Frames the source gave (through the stretcher or not).
    fed: u64,
    /// Source frames per output frame at speed 1.
    base_step: f64,
    fade: Option<Fade>,
    paused: bool,
    /// Four source frames around the read position, which sits between
    /// `hist[1]` and `hist[2]`, `frac` of the way.
    hist: [Frame; 4],
    frac: f64,
    /// Silent frames pushed into `hist` since the source ended.
    tail: u8,
    primed: bool,
    last_gain: Option<[f32; 2]>,
    /// Source frames the read position moved past (for a stream's
    /// position).
    advanced: u64,
    /// Not mixed in the last block (it, its group or the mixer paused).
    idle: bool,
    /// The source ran out.
    ended: bool,
    /// To be removed.
    done: bool,
}

impl VoiceRt {
    fn pull(&mut self, shared: &Shared) -> Frame {
        if self.tail > 0 {
            self.tail = self.tail.saturating_add(1);
            return [0.0; MAX_CHANNELS];
        }
        let source = &mut self.source;
        let fed = &mut self.fed;
        let mut pull = || {
            let p = source.pull(shared);
            if p != Pulled::End {
                *fed += 1;
            }
            p
        };
        let next = match &mut self.stretch {
            Some(stretch) => stretch.next(&mut pull),
            None => match pull() {
                Pulled::Frame(f) | Pulled::Jump(f) | Pulled::Dry(f) => Some(f),
                Pulled::End => None,
            },
        };
        match next {
            Some(f) => f,
            None => {
                self.tail = 1;
                [0.0; MAX_CHANNELS]
            }
        }
    }

    /// The stream's frames per frame heard: the tempo, and the speed.
    fn tempo(&self) -> f64 {
        let tempo = self.stretch.as_ref().map_or(1.0, |s| s.current_tempo());
        f64::from(self.speed) * tempo
    }

    /// Tell a stream's clock where the voice is in it.
    fn publish_clock(&mut self, stamp: u64, buffer: u64) {
        let lag = self.stretch.as_ref().map_or(0.0, |s| s.lag());
        let tempo = self.tempo();
        self.source.publish(stamp, buffer, lag, tempo);
    }

    /// The next output frame, interpolated (exactly the source's frames at
    /// matching rates and speed 1).
    fn next(&mut self, shared: &Shared) -> Frame {
        if !self.primed {
            // The first output frame is the source's first.
            self.primed = true;
            for i in 1..4 {
                self.hist[i] = self.pull(shared);
            }
        }
        let t = self.frac as f32;
        let h = &self.hist;
        let out = if t == 0.0 {
            h[1]
        } else {
            let mut o = [0.0; MAX_CHANNELS];
            for (c, o) in o[..self.width].iter_mut().enumerate() {
                *o = hermite(h[0][c], h[1][c], h[2][c], h[3][c], t);
            }
            o
        };
        self.frac += self.base_step * f64::from(self.speed);
        while self.frac >= 1.0 {
            self.frac -= 1.0;
            self.advanced += 1;
            self.hist.rotate_left(1);
            self.hist[3] = self.pull(shared);
            // Three silent frames past the end: `hist[1]` is past the last
            // real frame.
            if self.tail >= 3 {
                self.ended = true;
                break;
            }
        }
        out
    }

    /// Not mixed this block (paused, or its group or the mixer is).
    fn idle(&mut self) {
        self.idle = true;
        self.source.idle();
    }

    /// Mixed again after being held: a stream flushed meanwhile starts on
    /// the first frame after the flush, not on the few read ahead before it.
    fn wake(&mut self) {
        if std::mem::take(&mut self.idle) && self.source.flushed() {
            self.reprime();
        }
    }

    /// Tell the handles where the voice is: the frame at the read position.
    fn publish_position(&self) {
        // Frames the interpolation reads ahead (three once primed: the read
        // position is `hist[1]`, with `hist[2..4]` pulled), and those a
        // stretcher reads ahead of them.
        let ahead = if self.primed { 3.0 } else { 0.0 };
        let at = match (&self.source, &self.stretch) {
            (Source::Buffer { pos, .. }, None) => (*pos as f64 - ahead).max(0.0) as u64,
            (Source::Stream(_) | Source::Fed(_), None) => self.advanced,
            (source, Some(s)) => {
                let read = match source {
                    Source::Buffer { pos, .. } => *pos as f64,
                    _ => self.fed as f64,
                };
                (read - s.lag() - ahead * s.current_tempo()).max(0.0) as u64
            }
        };
        self.state.position.store(at, Ordering::Release);
    }

    /// Read the source again from where it is now, dropping the frames
    /// read ahead to interpolate.
    fn reprime(&mut self) {
        self.primed = false;
        self.frac = 0.0;
        self.tail = 0;
        self.hist = [[0.0; MAX_CHANNELS]; 4];
        if let Some(s) = &mut self.stretch {
            s.reset();
        }
    }

    /// Jump to source frame `frame` (sounds in memory only).
    fn seek(&mut self, frame: u64) {
        if let Source::Buffer { sound, pos, .. } = &mut self.source {
            *pos = (frame as usize).min(sound.frames());
            self.reprime();
            self.ended = false;
            self.publish_position();
        }
    }

    /// The gains for the left and right outputs, from volume and pan: a
    /// constant-power pan for mono sounds (−3 dB each side at the centre),
    /// a balance for stereo ones (both at full at the centre). A stream of
    /// more channels isn't panned: the volume, for all of them.
    fn pan_gains(&self, volume: f32) -> [f32; 2] {
        if self.route.is_some() {
            return [volume; 2];
        }
        pan_gains(self.mono, self.pan, volume)
    }

    /// Advance the fade by `n` frames: the volume at the end of them, and
    /// whether the voice stops there.
    fn step_fade(&mut self, n: usize) -> (f32, bool) {
        let mut stop = false;
        if let Some(f) = &mut self.fade {
            f.done = f.done.saturating_add(n as u32).min(f.total);
            let t = if f.total == 0 {
                1.0
            } else {
                f.done as f32 / f.total as f32
            };
            self.volume = f.from + (f.to - f.from) * t;
            if f.done >= f.total {
                stop = f.stop;
                self.fade = None;
            }
        }
        (self.volume, stop)
    }
}

/// See [`VoiceRt::pan_gains`].
pub(crate) fn pan_gains(mono: bool, pan: f32, volume: f32) -> [f32; 2] {
    if mono {
        let theta = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
        [volume * theta.cos(), volume * theta.sin()]
    } else {
        [volume * (1.0 - pan).min(1.0), volume * (1.0 + pan).min(1.0)]
    }
}

/// Catmull-Rom interpolation between `x1` (t = 0) and `x2` (t = 1).
fn hermite(x0: f32, x1: f32, x2: f32, x3: f32, t: f32) -> f32 {
    let c1 = 0.5 * (x2 - x0);
    let c2 = x0 - 2.5 * x1 + 2.0 * x2 - 0.5 * x3;
    let c3 = 0.5 * (x3 - x0) + 1.5 * (x1 - x2);
    ((c3 * t + c2) * t + c1) * t + x1
}

/// The real-time side: owns the voices and fills the output's buffers.
pub(crate) struct Renderer {
    shared: Arc<Shared>,
    // Boxed so voices move in and out (from commands, to the trash) without
    // copying or allocating on the audio thread.
    #[allow(clippy::vec_box)]
    voices: Vec<Box<VoiceRt>>,
    pending: Vec<Cmd>,
    group_gain: [f32; MAX_GROUPS],
    /// The output's channels, and which of them are the front left and
    /// right.
    channels: usize,
    fronts: (usize, usize),
    limiter: Limiter,
    /// The buffer being rendered: when it was asked for (0 without a
    /// device), and its number.
    stamp: u64,
    buffer: u64,
}

impl fmt::Debug for Renderer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Renderer")
            .field("voices", &self.voices.len())
            .finish()
    }
}

impl Renderer {
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        let group_gain = std::array::from_fn(|g| {
            let master = shared.master_gain();
            if g == 0 {
                master
            } else {
                master * shared.volume(Group(g as u8))
            }
        });
        let speakers = shared.speakers;
        let rate = shared.rate;
        Self {
            shared,
            voices: Vec::with_capacity(64),
            pending: Vec::with_capacity(64),
            group_gain,
            channels: speakers.len(),
            fronts: speakers.fronts().unwrap_or((0, 1)),
            limiter: Limiter::new(rate),
            stamp: 0,
            buffer: 0,
        }
    }

    /// Fill `out` (interleaved, the output's channels a frame) with the
    /// mix.
    pub(crate) fn render(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        let dc = self.channels;
        let shared = self.shared.clone();
        self.stamp = if shared.realtime.load(Ordering::Relaxed) {
            super::stream::stamp()
        } else {
            0
        };
        self.buffer += 1;
        shared.callbacks.fetch_add(1, Ordering::Relaxed);
        shared
            .frames
            .fetch_add((out.len() / dc) as u64, Ordering::Relaxed);
        if let Ok(mut q) = shared.cmds.try_lock() {
            std::mem::swap(&mut *q, &mut self.pending);
        }
        let mut cmds = std::mem::take(&mut self.pending);
        for cmd in cmds.drain(..) {
            self.apply(cmd);
        }
        self.pending = cmds;
        if !shared.paused() {
            for block in out.chunks_mut(BLOCK * dc) {
                self.mix(block);
                self.limiter.process(block, dc);
            }
            // (Anything the limiter couldn't take: an over at a block's
            // very start, after a quiet block.)
            for s in out.iter_mut() {
                *s = s.clamp(-1.0, 1.0);
            }
        } else {
            for v in &mut self.voices {
                v.idle();
            }
        }
        // Hand finished voices back to be freed off this thread.
        let mut i = 0;
        while i < self.voices.len() {
            if self.voices[i].done {
                let v = self.voices.swap_remove(i);
                v.state.playing.store(false, Ordering::Release);
                v.source.close();
                if let Ok(mut t) = shared.trash.try_lock() {
                    t.push(v);
                }
            } else {
                i += 1;
            }
        }
        shared
            .voices
            .store(self.voices.len() as u32, Ordering::Relaxed);
    }

    fn voice(&mut self, id: u64) -> Option<&mut VoiceRt> {
        self.voices
            .iter_mut()
            .find(|v| v.id == id)
            .map(|v| &mut **v)
    }

    fn apply(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Play(v) => self.voices.push(v),
            Cmd::Fade {
                id,
                to,
                frames,
                stop,
            } => {
                if let Some(v) = self.voice(id) {
                    // Stopping a paused voice ends it at once.
                    if stop && v.paused {
                        v.done = true;
                    }
                    v.fade = Some(Fade {
                        from: v.volume,
                        to,
                        total: frames,
                        done: 0,
                        stop,
                    });
                }
            }
            Cmd::Pan(id, pan) => {
                if let Some(v) = self.voice(id) {
                    v.pan = pan;
                }
            }
            Cmd::Speed(id, speed) => {
                if let Some(v) = self.voice(id) {
                    v.speed = speed;
                }
            }
            Cmd::Tempo(id, tempo, stretch) => {
                let spare = match self.voice(id) {
                    Some(v) => {
                        let spare = match (&v.stretch, stretch) {
                            (None, made) => {
                                v.stretch = made;
                                None
                            }
                            (Some(_), made) => made,
                        };
                        if let Some(s) = &mut v.stretch {
                            s.set_tempo(tempo);
                        }
                        spare
                    }
                    None => stretch,
                };
                // Freed off this thread.
                if let Some(spare) = spare
                    && let Ok(mut t) = self.shared.stretch_trash.try_lock()
                {
                    t.push(spare);
                }
            }
            Cmd::Pause(id, paused) => {
                if let Some(v) = self.voice(id) {
                    v.paused = paused;
                }
            }
            Cmd::Seek(id, frame) => {
                if let Some(v) = self.voice(id) {
                    v.seek(frame);
                }
            }
            Cmd::StopAll(frames) => {
                for v in &mut self.voices {
                    if v.paused || frames == 0 {
                        v.done = true;
                    }
                    v.fade = Some(Fade {
                        from: v.volume,
                        to: 0.0,
                        total: frames,
                        done: 0,
                        stop: true,
                    });
                }
            }
        }
    }

    fn mix(&mut self, block: &mut [f32]) {
        let dc = self.channels;
        let (fl, fr) = self.fronts;
        let n = block.len() / dc;
        let shared = &*self.shared;
        let master = shared.master_gain();
        let mut target = [0.0f32; MAX_GROUPS];
        for (g, t) in target.iter_mut().enumerate() {
            *t = if g == 0 {
                master
            } else {
                master * f32::from_bits(shared.group_volume[g].load(Ordering::Relaxed))
            };
        }
        let start_group = self.group_gain;
        self.group_gain = target;
        let inv = 1.0 / n as f32;
        for v in &mut self.voices {
            if v.done || v.paused || shared.group_paused[v.group].load(Ordering::Relaxed) {
                v.idle();
                continue;
            }
            v.wake();
            let vol0 = v.volume;
            let (vol, stop) = v.step_fade(n);
            let end = v.pan_gains(vol).map(|x| x * target[v.group]);
            let start = v
                .last_gain
                .unwrap_or_else(|| v.pan_gains(vol0).map(|x| x * start_group[v.group]));
            v.last_gain = Some(end);
            for i in 0..n {
                if v.ended {
                    break;
                }
                let t = (i + 1) as f32 * inv;
                let gl = start[0] + (end[0] - start[0]) * t;
                let gr = start[1] + (end[1] - start[1]) * t;
                let f = v.next(shared);
                let o = &mut block[i * dc..i * dc + dc];
                match &v.route {
                    None => {
                        o[fl] += f[0] * gl;
                        o[fr] += f[1] * gr;
                    }
                    Some(route) => route.add(|c| f[c] * gl, o),
                }
            }
            v.done = v.ended || stop;
            v.publish_position();
            v.publish_clock(self.stamp, self.buffer);
        }
    }
}
