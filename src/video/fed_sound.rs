//! A stream's sound: its packets (the separate audio rendition's, or the
//! video segments' audio track) decoded on a thread of its own and written
//! into a stream the mixer plays ([`Audio::play_stream`]), whose clock the
//! picture follows as it does a file's.
//!
//! A voice plays from where it was started (the first frame, a seek's, a
//! loop's) to the end, as a file's does. Within it, the packets are read
//! segment after segment whatever their rendition: a new rendition's
//! decoder takes over where its segments begin, after the last one's tail,
//! so the sound goes on without a gap (at the first decoder's rate: another
//! rate is converted). Where nothing more is fed yet the thread waits;
//! the voice plays out what was written, then its clock stops, which holds
//! the picture, and [`starving`](FedSound::starving) says so: the player
//! shows `Buffering` and asks the app.

use super::fed::{Pull, Reader, Segment, Store};
use super::player::SoundOut;
use super::sound::{AudioDec, Chunk, Tempo};
use super::stream::{StreamTrack, ns};
use crate::audio::{Audio, Group, PlayParams, StreamClock, StreamWriter, Voice};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long the thread waits for a segment before looking again (it is
/// woken when one is fed).
const POLL: Duration = Duration::from_millis(20);

/// How long the thread waits for the output to take what it wrote.
const FULL: Duration = Duration::from_millis(5);

/// Sound that starts later than this after the time asked for is taken as
/// mistimed rather than waited for.
const MAX_LEAD: i64 = 60_000_000_000;

/// Less written than this ahead of what the output has taken, with nothing
/// more fed: the sound has run out.
const DRY: i64 = 20_000_000;

/// How far the voice reads ahead of what is heard while it plays at a
/// tempo other than 1 (its stretcher's window and sequence, 55 ms of the
/// sound, and some): what's written that far ahead is read already.
const STRETCH_AHEAD: i64 = 60_000_000;

/// The player's end and the thread's.
struct Link {
    stop: AtomicBool,
    /// The thread waits for packets that aren't fed.
    starved: AtomicBool,
    /// The media time the sound written so far reaches (nanoseconds).
    written: AtomicI64,
}

/// A voice playing the stream's sound from `base`.
struct Run {
    voice: Voice,
    clock: StreamClock,
    audio: Audio,
    base: Duration,
    running: bool,
    link: Arc<Link>,
    thread: Option<JoinHandle<()>>,
}

/// The player's end of a stream's sound.
pub(super) struct FedSound {
    store: Arc<Store>,
    group: Option<Group>,
    gain: f32,
    tempo: Tempo,
    run: Option<Run>,
    /// The last start found nothing fed at its time: playback waits for it.
    missing: bool,
    /// The last start couldn't decode it: silent until the next.
    dead: bool,
}

impl FedSound {
    pub(super) fn new(store: Arc<Store>, group: Option<Group>) -> Self {
        Self {
            store,
            group,
            gain: 1.0,
            tempo: Tempo::new(1.0),
            run: None,
            missing: false,
            dead: false,
        }
    }

    /// Whether there's sound to play, which the picture waits for.
    fn plays(&self) -> bool {
        self.store.sound_expected(&self.store.lock())
    }
}

impl SoundOut for FedSound {
    fn stopped(&self) -> bool {
        self.run.is_none() && !self.dead && self.plays()
    }

    fn start(&mut self, at: Duration, running: bool) {
        self.stop();
        if !self.plays() {
            return;
        }
        let Some(audio) = self.store.output().cloned() else {
            return;
        };
        let mut feeder = match Feeder::open(&self.store, at) {
            Opened::Ready(f) => f,
            Opened::Missing => {
                self.missing = true;
                return;
            }
            Opened::Failed(e) => {
                eprintln!("stipple: video: its sound stopped: {e}");
                self.dead = true;
                return;
            }
        };
        let group = self
            .group
            .or_else(|| audio.group("video"))
            .unwrap_or(Group::MASTER);
        let params = PlayParams::default()
            .volume(self.gain)
            .group(group)
            .tempo(self.tempo.rate())
            .paused(!running);
        let (voice, mut writer) = audio.play_stream(feeder.rate, 2, params);
        writer.set_producing(true);
        let clock = writer.clock();
        let link = Arc::new(Link {
            stop: AtomicBool::new(false),
            starved: AtomicBool::new(false),
            written: AtomicI64::new(ns(at)),
        });
        feeder.write(&mut writer, &link);
        let (l, store) = (link.clone(), self.store.clone());
        let thread = std::thread::Builder::new()
            .name("stipple-video-sound".into())
            .spawn(move || feeder.run(writer, &l, &store));
        match thread {
            Ok(thread) => {
                self.run = Some(Run {
                    voice,
                    clock,
                    audio,
                    base: at,
                    running,
                    link,
                    thread: Some(thread),
                });
            }
            Err(e) => {
                voice.stop();
                eprintln!("stipple: video: no thread for its sound: {e}");
                self.dead = true;
            }
        }
    }

    fn stop(&mut self) {
        self.missing = false;
        self.dead = false;
        if let Some(mut run) = self.run.take() {
            run.link.stop.store(true, Ordering::Release);
            run.voice.stop();
            // (It waits on the store, a moment at most.)
            self.store.changed.notify_all();
            if let Some(t) = run.thread.take() {
                let _ = t.join();
            }
        }
    }

    fn set_running(&mut self, running: bool) {
        if let Some(run) = &mut self.run
            && run.running != running
        {
            run.running = running;
            if running {
                run.voice.resume();
            } else {
                run.voice.pause();
            }
        }
    }

    fn set_gain(&mut self, gain: f32) {
        if gain != self.gain {
            self.gain = gain;
            if let Some(run) = &self.run {
                run.voice.set_volume(gain);
            }
        }
    }

    fn set_rate(&mut self, rate: f32) {
        if self.tempo.set(rate)
            && let Some(run) = &self.run
        {
            run.voice.set_tempo(rate);
        }
    }

    fn now(&self) -> Option<Duration> {
        let run = self.run.as_ref()?;
        if !run.voice.is_playing() {
            return None;
        }
        let latency = self
            .tempo
            .latency(run.audio.output_latency(), Instant::now());
        Some(run.base + run.clock.played().saturating_sub(latency))
    }

    fn starving(&self) -> bool {
        if self.missing {
            return true;
        }
        let Some(run) = &self.run else {
            return false;
        };
        if !run.link.starved.load(Ordering::Acquire) {
            return false;
        }
        let taken = ns(run.base + run.clock.played());
        let ahead = if self.tempo.rate() == 1.0 {
            0
        } else {
            STRETCH_AHEAD
        };
        run.link.written.load(Ordering::Acquire) - taken < DRY + ahead
    }
}

impl Drop for FedSound {
    fn drop(&mut self) {
        self.stop();
    }
}

enum Opened {
    Ready(Box<Feeder>),
    /// Nothing fed where it starts (or not enough to decode a frame).
    Missing,
    Failed(String),
}

/// Linear interpolation from one rate to another, chunk after chunk: for
/// a rendition at another rate than the first.
struct Linear {
    from: u32,
    to: u32,
    /// Where the next output frame falls in the next chunk's frames (-1:
    /// the last chunk's last frame).
    pos: f64,
    last: [f32; 2],
}

impl Linear {
    fn new(from: u32, to: u32) -> Self {
        Self {
            from,
            to,
            pos: 0.0,
            last: [0.0; 2],
        }
    }

    /// Stereo frames at `from`, as frames at `to`.
    fn convert(&mut self, input: &[f32]) -> Vec<f32> {
        let n = input.len() / 2;
        if n == 0 {
            return Vec::new();
        }
        let step = f64::from(self.from) / f64::from(self.to);
        let frame = |i: isize| -> [f32; 2] {
            if i < 0 {
                self.last
            } else {
                let i = i as usize * 2;
                [input[i], input[i + 1]]
            }
        };
        let mut out = Vec::with_capacity((n as f64 / step) as usize * 2 + 4);
        while self.pos < (n - 1) as f64 {
            let i = self.pos.floor();
            let f = (self.pos - i) as f32;
            let (a, b) = (frame(i as isize), frame(i as isize + 1));
            out.push(a[0] + (b[0] - a[0]) * f);
            out.push(a[1] + (b[1] - a[1]) * f);
            self.pos += step;
        }
        self.last = frame(n as isize - 1);
        self.pos -= n as f64;
        out
    }
}

/// The thread's side: the packets read and decoded, the samples written.
struct Feeder {
    reader: Reader,
    /// The decoder and the rendition it decodes.
    dec: Option<(u64, AudioDec)>,
    /// The voice's rate: the first decoder's.
    rate: u32,
    /// Converting another rendition's rate to `rate`.
    linear: Option<Linear>,
    /// Stereo samples at `rate`, not written yet.
    pending: Vec<f32>,
    offset: usize,
    /// Frames still to drop (the first packet starts before the time).
    skip: u64,
    /// Frames written, and where they started (nanoseconds).
    frames: u64,
    base: i64,
    ended: bool,
}

impl Feeder {
    /// Ready to play from `at`: the packet that holds it decoded (which
    /// says the rate), the stream lined up with `at`.
    fn open(store: &Store, at: Duration) -> Opened {
        let at = ns(at);
        let mut reader = Reader::new(StreamTrack::Audio);
        if !reader.locate(store, at, false) {
            return Opened::Missing;
        }
        let mut f = Feeder {
            reader,
            dec: None,
            rate: 0,
            linear: None,
            pending: Vec::new(),
            offset: 0,
            skip: 0,
            frames: 0,
            base: at,
            ended: false,
        };
        let mut chunks = Vec::new();
        let mut first = None;
        while chunks.is_empty() {
            match f.reader.pull(store) {
                Pull::Packet(seg, i) => {
                    first.get_or_insert(seg.packets[i].pts);
                    if let Err(e) = f.decode(&seg, i, &mut chunks) {
                        return Opened::Failed(e);
                    }
                }
                Pull::Wait => return Opened::Missing,
                Pull::End => {
                    if let Some((_, d)) = &mut f.dec {
                        d.flush(&mut chunks);
                    }
                    if chunks.is_empty() {
                        return Opened::Failed("no sound where it starts".into());
                    }
                    f.ended = true;
                }
            }
        }
        f.rate = f.dec.as_ref().map_or(48_000, |(_, d)| d.rate());
        let frames = |ns: i64| (ns as f64 / 1e9 * f64::from(f.rate)).round() as u64;
        if let Some(first) = first {
            if first < at {
                f.skip = frames(at - first);
            } else if first - at <= MAX_LEAD {
                f.pending = vec![0.0; frames(first - at) as usize * 2];
            }
        }
        let rate = f.rate;
        f.push(chunks, rate);
        Opened::Ready(Box::new(f))
    }

    /// Decode `.packets[i]` of `seg` into `out`, opening its rendition's
    /// decoder first if it's another's (the last one's tail goes to the
    /// samples first).
    fn decode(&mut self, seg: &Segment, i: usize, out: &mut Vec<Chunk>) -> Result<(), String> {
        let r = &seg.rendition;
        if self.dec.as_ref().is_none_or(|(id, _)| *id != r.id) {
            if let Some((_, mut old)) = self.dec.take() {
                let mut tail = Vec::new();
                old.flush(&mut tail);
                let rate = old.rate();
                if self.rate == 0 {
                    out.append(&mut tail);
                } else {
                    self.push(tail, rate);
                }
            }
            self.dec = Some((r.id, AudioDec::new(&r.params)?));
        }
        let (_, d) = self.dec.as_mut().expect("a decoder");
        d.decode(&seg.packets[i].packet, out);
        Ok(())
    }

    /// Decoded `chunks` at `from`, as stereo at the voice's rate, after
    /// what's pending.
    fn push(&mut self, chunks: Vec<Chunk>, from: u32) {
        for c in chunks {
            let mut stereo: Vec<f32> = if c.channels == 1 {
                c.samples.iter().flat_map(|&s| [s, s]).collect()
            } else {
                c.samples
            };
            if from != self.rate && from > 0 {
                let linear = match &mut self.linear {
                    Some(l) if l.from == from => l,
                    slot => slot.insert(Linear::new(from, self.rate)),
                };
                stereo = linear.convert(&stereo);
            }
            if self.skip > 0 {
                let n = self.skip.min((stereo.len() / 2) as u64);
                self.skip -= n;
                stereo.drain(..n as usize * 2);
            }
            self.pending.extend_from_slice(&stereo);
        }
    }

    /// Write what the writer takes now.
    fn write(&mut self, writer: &mut StreamWriter, link: &Link) {
        if self.offset < self.pending.len() {
            let taken = writer.write(&self.pending[self.offset..]);
            self.offset += taken;
            self.frames += (taken / 2) as u64;
            let reach = self.base + (self.frames as f64 / f64::from(self.rate) * 1e9) as i64;
            link.written.store(reach, Ordering::Release);
        }
        if self.offset >= self.pending.len() {
            self.pending.clear();
            self.offset = 0;
        }
    }

    /// The thread: decode as the output takes, until the end or a stop.
    fn run(mut self, mut writer: StreamWriter, link: &Link, store: &Store) {
        loop {
            if link.stop.load(Ordering::Acquire) || writer.is_closed() {
                return;
            }
            self.write(&mut writer, link);
            if !self.pending.is_empty() {
                // Full: the output takes it as it plays.
                std::thread::sleep(FULL);
                continue;
            }
            if self.ended {
                // What's written plays out, then the voice ends.
                writer.end();
                return;
            }
            let mut chunks = Vec::new();
            match self.reader.pull(store) {
                Pull::Packet(seg, i) => {
                    link.starved.store(false, Ordering::Release);
                    writer.set_producing(true);
                    if self.decode(&seg, i, &mut chunks).is_err() {
                        // A rendition whose decoder won't open: its
                        // packets are skipped, silent.
                        self.dec = None;
                        continue;
                    }
                }
                Pull::Wait => {
                    link.starved.store(true, Ordering::Release);
                    writer.set_producing(false);
                    let st = store.lock();
                    if !link.stop.load(Ordering::Acquire) {
                        drop(store.changed.wait_timeout(st, POLL));
                    }
                    continue;
                }
                Pull::End => {
                    link.starved.store(false, Ordering::Release);
                    if let Some((_, d)) = &mut self.dec {
                        d.flush(&mut chunks);
                    }
                    self.ended = true;
                }
            }
            let rate = self.dec.as_ref().map_or(self.rate, |(_, d)| d.rate());
            self.push(chunks, rate);
        }
    }
}
