//! Streamed sound: frames written a little ahead of the playback position
//! into a ring buffer, by a decoder of Stipple's (music, a video's sound) or
//! by the app ([`StreamWriter`](super::StreamWriter)).
//!
//! On threaded targets a worker thread decodes into the ring and the audio
//! callback reads from it; neither ever waits for the other. The ring is a
//! single-producer, single-consumer queue of `f32` bit patterns in atomics,
//! so it needs no lock and no `unsafe`. On the web, which has no threads, the
//! audio callback (already on the page's main thread) decodes into the ring
//! itself when it runs low.
//!
//! The producer may also move the read position forward, past everything
//! written so far (a flush): the consumer takes each frame by a
//! compare-and-swap of the read position, so a frame dropped under it is
//! never played. A stream Stipple decodes flushes when it's told to go on
//! from somewhere else (a video's seek): the voice is held silent from
//! the moment it's told (a fence) until the flush, then plays what follows
//! it, the clock going on from the new place.
//!
//! Each frame in the ring has the voice's channels: one or two channels
//! as stereo (mono in both), more as the stream has them where the output
//! has more than two, folded down to stereo where it hasn't (see
//! [`downmix`](super::downmix)).

use super::AudioError;
use super::decode::PcmStream;
use super::downmix::{Fit, Frame, MAX_CHANNELS, Speakers, voice_speakers};
use super::feed::FedConsumer;
use super::stretch::Pulled;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

/// Frames of decoded music kept ahead of the playback position (about 0.7 s
/// at 48 kHz).
const RING_FRAMES: usize = 1 << 15;

/// Frames decoded before music starts, on the caller's thread.
const PREFILL_FRAMES: usize = 4096;

/// A lock-free single-producer, single-consumer ring of frames.
pub(crate) struct Ring {
    slots: Box<[AtomicU32]>,
    mask: usize,
    /// Where a frame's channels stand, and how many there are.
    speakers: Speakers,
    channels: usize,
    /// Samples written / read so far (they only grow, wrapping).
    head: AtomicUsize,
    tail: AtomicUsize,
    /// The producer reached the end and won't write again.
    ended: AtomicBool,
    /// The consumer is gone: the producer should stop.
    closed: AtomicBool,
    /// The producer has more to write now (a video stream's sound thread,
    /// which says so): an offline render in the crate's tests waits for it
    /// rather than racing it, as it does for music's decoder.
    #[cfg_attr(any(target_arch = "wasm32", not(feature = "video")), allow(dead_code))]
    producing: AtomicBool,
    /// What the consumer played, for a [`StreamClock`]: four values the
    /// audio thread writes together, under a sequence number that's odd
    /// while it writes (the reader tries again), so nobody locks.
    seq: AtomicU64,
    /// The stream's frame the consumer reached, as of the output's last
    /// buffer.
    played: AtomicU64,
    /// Where it was before that buffer.
    played_before: AtomicU64,
    /// When that buffer was asked for ([`stamp`]); 0 for a mixer with no
    /// device, whose audio is played as soon as it's rendered.
    played_at: AtomicU64,
    /// The flush (its number, see `flush_seq`) whose frames those are.
    played_flush: AtomicU64,
    /// The stream's frames per frame of the output's time (an `f64`'s
    /// bits): the tempo the voice plays at, which the clock moves on by
    /// between two buffers.
    played_tempo: AtomicU64,
    /// The producer's last flush, under a sequence number of its own
    /// (odd while it writes; twice the flush's number otherwise): where in
    /// the ring it was made (a sample index) and the stream's frame there.
    flush_seq: AtomicU64,
    flush_at: AtomicU64,
    flush_base: AtomicU64,
    /// The number of the flush the consumer waits for before it plays
    /// anything more (a seek's: what is written before it is from where
    /// the stream was); at or below the last flush's for none.
    fence: AtomicU64,
    /// The thread decoding into it, for [`StreamClock::close`] to wait for.
    #[cfg(not(target_arch = "wasm32"))]
    worker: std::sync::Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl std::fmt::Debug for Ring {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ring")
            .field("capacity", &self.capacity_frames())
            .field("buffered", &self.len_frames())
            .field("ended", &self.is_ended())
            .field("closed", &self.is_closed())
            .finish()
    }
}

/// Now, as nanoseconds on a clock of the process's own, plus one (so 0 can
/// say "no time"): what the mixer stamps a device's buffers with.
pub(crate) fn stamp() -> u64 {
    use crate::platform::time::Instant;
    static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let epoch = *EPOCH.get_or_init(Instant::now);
    (Instant::now() - epoch)
        .as_nanos()
        .min(u128::from(u64::MAX - 1)) as u64
        + 1
}

/// How much of a stream the output has played, read from any thread: what
/// a picture shown with the sound follows. From
/// [`StreamWriter::clock`](super::StreamWriter::clock) (cheap to clone).
///
/// The time being heard is [`played`](Self::played) less
/// [`Audio::output_latency`](super::Audio::output_latency):
///
/// ```
/// use std::time::Duration;
/// use stipple::audio::{Audio, PlayParams};
///
/// let audio = Audio::offline(48_000);
/// let (_voice, mut writer) = audio.play_stream(48_000, 1, PlayParams::default());
/// writer.write(&[0.0; 4800]); // 0.1 s of silence
/// let clock = writer.clock();
/// audio.render(&mut [0.0; 2 * 2400]); // the output takes 50 ms of it
/// let heard = clock.played().saturating_sub(audio.output_latency());
/// assert!(heard >= Duration::from_millis(50) && heard < Duration::from_millis(51));
/// ```
#[derive(Clone)]
pub struct StreamClock {
    ring: Arc<Ring>,
    rate: u32,
}

impl std::fmt::Debug for StreamClock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamClock")
            .field("rate", &self.rate)
            .field("played", &self.played())
            .finish()
    }
}

impl StreamClock {
    pub(crate) fn new(ring: Arc<Ring>, rate: u32) -> Self {
        Self {
            ring,
            rate: rate.max(1),
        }
    }

    /// The time into the stream that has been handed to the output: the
    /// stream's own frames, so the silence of an underrun, a pause (the
    /// voice's, its group's, the mixer's) or a stopped output doesn't count.
    /// After a [`flush`](super::StreamWriter::flush) it reads the time the
    /// flush gave, at once, and goes on from there as the frames written
    /// after it play.
    ///
    /// A device asks for a buffer at a time and plays it over the time that
    /// follows, so between two buffers this moves on with the clock, as far
    /// as the last buffer went. An offline mixer's is what was rendered.
    pub fn played(&self) -> Duration {
        let rate = f64::from(self.rate);
        let (played, before, at, flush, tempo) = self.ring.read_played();
        // A flush the audio thread hasn't reached: nothing after it has
        // played yet, and the stream stands where it said.
        let (latest, _, base) = self.ring.read_flush();
        if latest != flush {
            return Duration::from_secs_f64(base as f64 / rate);
        }
        let now = if at == 0 { 0 } else { stamp() };
        Duration::from_secs_f64(played_at(played, before, at, now, rate * tempo) / rate)
    }

    /// Stop decoding the stream and wait for the thread that does (it is
    /// woken; what it waits for is the chunk it is decoding), so the
    /// stream itself (a video's file, open a second time) is gone when this
    /// returns. The voice plays what is left in the ring, then ends: stop
    /// it first.
    ///
    /// A voice that ends by itself only tells its thread, which ends
    /// within 10 ms: it runs Stipple's own decoders over memory or a file
    /// and nothing else, so nothing is lost if the process leaves first.
    #[cfg(not(target_arch = "wasm32"))]
    #[cfg_attr(not(feature = "video"), allow(dead_code))]
    pub(crate) fn close(&self) {
        self.ring.closed.store(true, Ordering::Release);
        let worker = self
            .ring
            .worker
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(worker) = worker {
            worker.thread().unpark();
            let _ = worker.join();
        }
        // Nothing more comes: the consumer ends once the ring is empty.
        self.ring.set_ended();
    }

    /// The number of the producer's last flush (0 for none).
    #[cfg_attr(
        not(all(feature = "video", not(target_arch = "wasm32"))),
        allow(dead_code)
    )]
    pub(crate) fn flushes(&self) -> u64 {
        self.ring.read_flush().0
    }

    /// Hold the voice silent from its next frame (what plays fades out
    /// over 5 ms) until the producer's next flush, whose number this
    /// returns: what was decoded ahead is from before a seek.
    #[cfg_attr(
        not(all(feature = "video", not(target_arch = "wasm32"))),
        allow(dead_code)
    )]
    pub(crate) fn fence(&self) -> u64 {
        self.ring.raise_fence()
    }

    /// Wake the thread decoding into the ring, if it waits for room, so it
    /// looks at once for a seek it has been given.
    #[cfg(not(target_arch = "wasm32"))]
    #[cfg_attr(not(feature = "video"), allow(dead_code))]
    pub(crate) fn wake(&self) {
        let worker = self.ring.worker.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(w) = worker.as_ref() {
            w.thread().unpark();
        }
    }
}

/// The frames (of a stream at `rate`) played by `now`, given those read by
/// the end of the last buffer (`played`), those read before it (`before`)
/// and when it was asked for (`at`; 0: no device, all of it is played).
/// (`rate` is the stream's frames per second of the output's time: its
/// rate times the tempo it plays at.)
fn played_at(played: u64, before: u64, at: u64, now: u64, rate: f64) -> f64 {
    if at == 0 {
        return played as f64;
    }
    let since = now.saturating_sub(at) as f64 * 1e-9 * rate;
    before as f64 + since.min(played.saturating_sub(before) as f64)
}

/// Whether ring position `a` is at or past `b` (positions wrap, and are
/// never more than the ring's size apart).
fn at_or_past(a: usize, b: usize) -> bool {
    a.wrapping_sub(b) as isize >= 0
}

impl Ring {
    /// A ring of at least `frames` frames, each of `speakers`' channels.
    pub(crate) fn new(frames: usize, speakers: Speakers) -> Arc<Self> {
        let channels = speakers.len();
        let samples = (frames * channels).next_power_of_two();
        Arc::new(Self {
            slots: (0..samples).map(|_| AtomicU32::new(0)).collect(),
            mask: samples - 1,
            speakers,
            channels,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            ended: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            producing: AtomicBool::new(false),
            seq: AtomicU64::new(0),
            played: AtomicU64::new(0),
            played_before: AtomicU64::new(0),
            played_at: AtomicU64::new(0),
            played_flush: AtomicU64::new(0),
            played_tempo: AtomicU64::new(1.0f64.to_bits()),
            flush_seq: AtomicU64::new(0),
            flush_at: AtomicU64::new(0),
            flush_base: AtomicU64::new(0),
            fence: AtomicU64::new(0),
            #[cfg(not(target_arch = "wasm32"))]
            worker: std::sync::Mutex::new(None),
        })
    }

    /// Where a frame's channels stand.
    pub(crate) fn speakers(&self) -> Speakers {
        self.speakers
    }

    /// Samples in a frame.
    pub(crate) fn channels(&self) -> usize {
        self.channels
    }

    /// Hold the consumer, from the next frame it asks for, until the
    /// producer's next flush: nothing written before it plays. From any
    /// thread; the flush's number.
    pub(crate) fn raise_fence(&self) -> u64 {
        let n = self.flush_number() + 1;
        self.fence.store(n, Ordering::Release);
        n
    }

    /// Whether the consumer waits for a flush (see
    /// [`raise_fence`](Self::raise_fence)).
    pub(crate) fn fenced(&self) -> bool {
        self.fence.load(Ordering::Acquire) > self.flush_number()
    }

    /// Publish what was played. Consumer only.
    pub(crate) fn write_played(&self, played: u64, before: u64, at: u64, flush: u64, tempo: f64) {
        self.seq.fetch_add(1, Ordering::AcqRel);
        self.played.store(played, Ordering::Release);
        self.played_before.store(before, Ordering::Release);
        self.played_at.store(at, Ordering::Release);
        self.played_flush.store(flush, Ordering::Release);
        self.played_tempo.store(tempo.to_bits(), Ordering::Release);
        self.seq.fetch_add(1, Ordering::AcqRel);
    }

    /// (the frame played to, the frame before the last buffer, its stamp,
    /// the flush they follow, the tempo).
    fn read_played(&self) -> (u64, u64, u64, u64, f64) {
        read_consistent(&self.seq, || {
            (
                self.played.load(Ordering::Acquire),
                self.played_before.load(Ordering::Acquire),
                self.played_at.load(Ordering::Acquire),
                self.played_flush.load(Ordering::Acquire),
                f64::from_bits(self.played_tempo.load(Ordering::Acquire)),
            )
        })
    }

    /// Drop every frame written and not yet read, and say the next one
    /// written is the stream's frame `base`. Producer only.
    pub(crate) fn flush(&self, base: u64) {
        let at = self.head.load(Ordering::Relaxed);
        self.flush_seq.fetch_add(1, Ordering::AcqRel);
        self.flush_at.store(at as u64, Ordering::Release);
        self.flush_base.store(base, Ordering::Release);
        self.flush_seq.fetch_add(1, Ordering::AcqRel);
        // Then move the read position there, unless the reader got there
        // first (it read everything).
        let mut tail = self.tail.load(Ordering::Acquire);
        while !at_or_past(tail, at) {
            match self
                .tail
                .compare_exchange_weak(tail, at, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => break,
                Err(now) => tail = now,
            }
        }
    }

    /// The last flush: (its number, 0 for none; the ring position it was
    /// made at; the stream's frame there). From any thread; it waits out
    /// a flush being written.
    fn read_flush(&self) -> (u64, usize, u64) {
        read_consistent(&self.flush_seq, || self.flush_fields())
    }

    /// [`read_flush`](Self::read_flush) for the audio thread, which doesn't
    /// wait: `None` while a flush is being written (a few instructions of
    /// the writer's), to be read again at the next frame.
    pub(crate) fn try_read_flush(&self) -> Option<(u64, usize, u64)> {
        let seq = self.flush_seq.load(Ordering::Acquire);
        if seq & 1 == 1 {
            return None;
        }
        let v = self.flush_fields();
        (self.flush_seq.load(Ordering::Acquire) == seq).then_some(v)
    }

    fn flush_fields(&self) -> (u64, usize, u64) {
        (
            self.flush_seq.load(Ordering::Acquire) / 2,
            self.flush_at.load(Ordering::Acquire) as usize,
            self.flush_base.load(Ordering::Acquire),
        )
    }

    /// The number of the last flush made (0 for none). Read on the audio
    /// thread: a flush being written counts as made.
    pub(crate) fn flush_number(&self) -> u64 {
        self.flush_seq.load(Ordering::Acquire).div_ceil(2)
    }

    /// Frames it holds.
    pub(crate) fn capacity_frames(&self) -> usize {
        self.slots.len() / self.channels
    }

    /// Frames there's room for.
    pub(crate) fn free_frames(&self) -> usize {
        let used = self
            .head
            .load(Ordering::Relaxed)
            .wrapping_sub(self.tail.load(Ordering::Acquire));
        (self.slots.len() - used) / self.channels
    }

    /// Frames waiting to be read.
    pub(crate) fn len_frames(&self) -> usize {
        self.head
            .load(Ordering::Acquire)
            .wrapping_sub(self.tail.load(Ordering::Acquire))
            / self.channels
    }

    /// Write as many whole frames of `samples` (interleaved, the ring's
    /// channels a frame) as fit; returns how many samples went in.
    /// Producer only.
    pub(crate) fn push(&self, samples: &[f32]) -> usize {
        let ch = self.channels;
        let n = self.push_frames(samples.len() / ch, |i| {
            let mut f = [0.0; MAX_CHANNELS];
            f[..ch].copy_from_slice(&samples[i * ch..i * ch + ch]);
            f
        });
        n * ch
    }

    /// Write frames `frame(0)`, `frame(1)`, ... up to `frames` of them (the
    /// ring's channels of each), as many as fit; returns how many went in.
    /// Producer only.
    pub(crate) fn push_frames(&self, frames: usize, frame: impl Fn(usize) -> Frame) -> usize {
        let ch = self.channels;
        let n = self.free_frames().min(frames);
        let head = self.head.load(Ordering::Relaxed);
        for i in 0..n {
            let f = frame(i);
            let at = head.wrapping_add(ch * i);
            for (c, x) in f[..ch].iter().enumerate() {
                self.slots[at.wrapping_add(c) & self.mask].store(x.to_bits(), Ordering::Relaxed);
            }
        }
        self.head
            .store(head.wrapping_add(ch * n), Ordering::Release);
        n
    }

    /// Read one frame, and the ring position it was at. Consumer only.
    pub(crate) fn take(&self) -> Option<(usize, Frame)> {
        let ch = self.channels;
        let mut tail = self.tail.load(Ordering::Acquire);
        loop {
            let head = self.head.load(Ordering::Acquire);
            if (head.wrapping_sub(tail) as isize) < ch as isize {
                return None;
            }
            let mut f = [0.0; MAX_CHANNELS];
            for (c, x) in f[..ch].iter_mut().enumerate() {
                *x = f32::from_bits(
                    self.slots[tail.wrapping_add(c) & self.mask].load(Ordering::Relaxed),
                );
            }
            // The producer moves the read position only forward, past what
            // it drops: if it did, read again from there.
            match self.tail.compare_exchange_weak(
                tail,
                tail.wrapping_add(ch),
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some((tail, f)),
                Err(now) => tail = now,
            }
        }
    }

    pub(crate) fn set_ended(&self) {
        self.ended.store(true, Ordering::Release);
    }

    /// The producer writes again after it ended (a seek's): the consumer
    /// doesn't end once it's read all. Producer only, while a fence holds
    /// the consumer (which doesn't end meanwhile).
    #[cfg(not(target_arch = "wasm32"))]
    fn reopen(&self) {
        self.ended.store(false, Ordering::Release);
    }

    pub(crate) fn is_ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// The producer has more to write now, or hasn't (see `producing`).
    #[cfg_attr(any(target_arch = "wasm32", not(feature = "video")), allow(dead_code))]
    pub(crate) fn set_producing(&self, on: bool) {
        self.producing.store(on, Ordering::Release);
    }

    #[cfg_attr(any(not(test), target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn is_producing(&self) -> bool {
        self.producing.load(Ordering::Acquire)
    }

    /// Tell the producer to stop: the voice is over.
    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }
}

/// Read values `read` gives, written together under `seq` (odd while
/// they're being written): tried again until they come out whole. The
/// writer's part is a few instructions.
fn read_consistent<T>(seq: &AtomicU64, read: impl Fn() -> T) -> T {
    let mut tries = 0u32;
    loop {
        let s = seq.load(Ordering::Acquire);
        let v = read();
        if s & 1 == 0 && seq.load(Ordering::Acquire) == s {
            return v;
        }
        // The writer is between its two increments: a few instructions,
        // unless it was descheduled there.
        tries += 1;
        if tries > 64 {
            std::thread::yield_now();
        } else {
            std::hint::spin_loop();
        }
    }
}

/// How streamed music loops.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LoopPoints {
    pub looping: bool,
    /// The frame the loop goes back to.
    pub start: u64,
    /// The frame the loop ends at (exclusive); `None` for the end of the
    /// stream.
    pub end: Option<u64>,
}

/// What [`Feeder::step`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// Wrote some frames; call again.
    Progress,
    /// The ring is full: wait for the consumer.
    Full,
    /// The stream ended (or failed): nothing more will come.
    Done,
}

/// Decodes a stream into a ring, looping as asked.
pub(crate) struct Feeder {
    stream: Box<dyn PcmStream>,
    ring: Arc<Ring>,
    loops: LoopPoints,
    /// Where the stream's channels stand, as of its last chunk, and how
    /// its frames become the ring's.
    from: Speakers,
    fit: Fit,
    /// Decoded samples (as the ring's frames) not yet in the ring.
    pending: Vec<f32>,
    offset: usize,
    /// The stream frame the next decoded chunk starts at.
    pos: u64,
    /// Frames produced since the last rewind, to stop a loop that makes
    /// nothing from spinning.
    since_rewind: u64,
    /// Looped back at least once (so passes start at the loop start).
    looped: bool,
}

impl Feeder {
    pub(crate) fn new(stream: Box<dyn PcmStream>, ring: Arc<Ring>, loops: LoopPoints) -> Self {
        let from = stream.speakers();
        let fit = Fit::new(from.positions(), &ring.speakers());
        Self {
            stream,
            ring,
            loops,
            from,
            fit,
            pending: Vec::new(),
            offset: 0,
            pos: 0,
            since_rewind: 0,
            looped: false,
        }
    }

    /// Decode and write some frames.
    pub(crate) fn step(&mut self) -> Step {
        if self.ring.is_closed() {
            return Step::Done;
        }
        self.jump();
        if self.offset >= self.pending.len() {
            match self.decode() {
                Ok(true) => {}
                Ok(false) => {
                    self.ring.set_ended();
                    return Step::Done;
                }
                Err(_) => {
                    self.ring.set_ended();
                    return Step::Done;
                }
            }
        }
        let n = self.ring.push(&self.pending[self.offset..]);
        self.offset += n;
        if n == 0 { Step::Full } else { Step::Progress }
    }

    /// At the stream's end: wait, if it may still be told to go on from
    /// elsewhere, until it is (then on from there: `true`) or the voice is
    /// over (`false`).
    #[cfg(not(target_arch = "wasm32"))]
    fn wait_for_jump(&mut self) -> bool {
        if !self.stream.may_jump() {
            return false;
        }
        loop {
            if self.ring.is_closed() {
                return false;
            }
            self.stream.poll_jump();
            if let Some(base) = self.stream.take_jump() {
                self.pending.clear();
                self.offset = 0;
                // (Open again before the flush lifts the fence: the reader
                // doesn't see the end in between.)
                self.ring.reopen();
                self.ring.flush(base);
                return true;
            }
            // `StreamClock::wake` and `close` wake it sooner.
            std::thread::park_timeout(std::time::Duration::from_millis(10));
        }
    }

    /// Go on from where the stream says it jumped to (a seek), if it
    /// did, taking one that's waiting: what was decoded before is dropped,
    /// from the ring too.
    fn jump(&mut self) {
        self.stream.poll_jump();
        if let Some(base) = self.stream.take_jump() {
            self.pending.clear();
            self.offset = 0;
            self.ring.flush(base);
        }
    }

    /// Fill `pending` with the next chunk (as the ring's frames, inside
    /// the loop points); `false` at the end.
    fn decode(&mut self) -> Result<bool, AudioError> {
        self.pending.clear();
        self.offset = 0;
        loop {
            let at_end = self.loops.end.is_some_and(|end| self.pos >= end);
            let chunk = if at_end {
                None
            } else {
                self.stream.next_chunk()?
            };
            // (A chunk from where a seek went to: the ring is flushed
            // before it goes in. Only a seek the chunk was read after: one
            // that came since waits for the next.)
            if let Some(base) = self.stream.take_jump() {
                self.ring.flush(base);
            }
            let Some(chunk) = chunk else {
                // A pass that made nothing (an empty stream, or a loop start
                // past the end) would spin: stop instead.
                if !self.loops.looping || self.since_rewind == 0 {
                    return Ok(false);
                }
                self.stream.rewind()?;
                self.pos = 0;
                self.since_rewind = 0;
                self.looped = true;
                continue;
            };
            let from = self.stream.speakers();
            if from != self.from {
                self.fit = Fit::new(from.positions(), &self.ring.speakers());
                self.from = from;
            }
            let ch = from.len();
            let frames = chunk.len() / ch;
            let first = self.pos;
            self.pos += frames as u64;
            // The first pass plays from the top, later ones from the loop
            // start; every pass stops at the loop end.
            let lo = if self.looped {
                self.loops.start.saturating_sub(first).min(frames as u64) as usize
            } else {
                0
            };
            let hi = match self.loops.end {
                Some(end) => end.saturating_sub(first).min(frames as u64) as usize,
                None => frames,
            };
            if hi <= lo {
                continue;
            }
            let out = self.ring.channels();
            self.pending.reserve((hi - lo) * out);
            for f in lo..hi {
                let s = &chunk[f * ch..f * ch + ch];
                let frame = self.fit.frame(|c| s[c]);
                self.pending.extend_from_slice(&frame[..out]);
            }
            self.since_rewind += (hi - lo) as u64;
            return Ok(true);
        }
    }
}

/// What a stream's reader tells its clock: where the stream stood after
/// each block of the output's buffers it was mixed in.
#[derive(Debug, Default)]
pub(crate) struct Progress {
    /// The buffer being mixed (its number) and where the stream stood
    /// before it.
    buffer: u64,
    before: u64,
    /// Where it stood after the last block.
    published: u64,
}

impl Progress {
    /// Tell `ring`'s clock the stream stands at frame `at_frame` (of the
    /// flush numbered `flush`), after mixing a block of the output's
    /// buffer `buffer`, stamped `stamp` ([`stamp`]; 0 without a device),
    /// playing at `tempo` of its frames per frame of the output's time.
    pub(crate) fn publish(
        &mut self,
        ring: &Ring,
        at_frame: u64,
        stamp: u64,
        buffer: u64,
        flush: u64,
        tempo: f64,
    ) {
        if buffer != self.buffer {
            self.buffer = buffer;
            self.before = self.published;
        }
        self.published = at_frame;
        let tempo = if tempo.is_finite() && tempo > 0.0 {
            tempo
        } else {
            1.0
        };
        ring.write_played(at_frame, self.before, stamp, flush, tempo);
    }

    /// The stream jumped from frame `from` to frame `to` (a flush) in the
    /// middle of a buffer: where it stood before the buffer moves with it,
    /// so the clock goes on in a line through the buffer.
    pub(crate) fn jump(&mut self, from: u64, to: u64) {
        let shift = |v: u64| {
            (i128::from(v) + i128::from(to) - i128::from(from)).clamp(0, i128::from(u64::MAX))
                as u64
        };
        self.before = shift(self.before);
        self.published = shift(self.published);
    }
}

/// The audio thread's end of a stream Stipple decodes (music, a video's
/// sound): the reader of a stream the app writes, so a flush (a seek's)
/// is followed as it is there, and a break fades rather than clicks.
pub(crate) struct Consumer {
    reader: FedConsumer,
    ring: Arc<Ring>,
    /// On the web, the decoder runs here, on the audio callback.
    #[cfg(target_arch = "wasm32")]
    feeder: Option<Feeder>,
    /// In the crate's tests: a wait for the decoder thread timed out, and
    /// it hasn't caught up since.
    #[cfg(all(test, not(target_arch = "wasm32")))]
    stalled: bool,
}

impl Consumer {
    /// The next frame; silence (counted in `underruns`) if the decoder is
    /// behind, the end once the stream ended and everything was played.
    pub(crate) fn pull(&mut self, underruns: &AtomicU64) -> Pulled {
        #[cfg(target_arch = "wasm32")]
        if self.ring.len_frames() < RING_FRAMES / 2
            && let Some(feeder) = &mut self.feeder
        {
            // Decode until the ring is full again.
            loop {
                match feeder.step() {
                    Step::Progress => continue,
                    Step::Full => break,
                    Step::Done => {
                        self.feeder = None;
                        break;
                    }
                }
            }
        }
        // In the crate's tests, an offline render waits for the decoder
        // thread instead of racing it, however loaded the runner (and for
        // the flush a seek waits for).
        // A thread that doesn't come within 10 s isn't waited for again
        // until it has: the test fails on what it heard, rather than wait
        // 10 s a frame for hours.
        #[cfg(all(test, not(target_arch = "wasm32")))]
        {
            let ring = &self.ring;
            let behind = || {
                ((ring.len_frames() == 0 && !ring.is_ended()) || ring.fenced()) && !ring.is_closed()
            };
            if !behind() {
                self.stalled = false;
            } else if !self.stalled {
                let waited = std::time::Instant::now();
                while behind() && waited.elapsed() < std::time::Duration::from_secs(10) {
                    std::thread::sleep(std::time::Duration::from_micros(200));
                }
                self.stalled = behind();
            }
        }
        self.reader.pull(underruns)
    }

    fn new(
        ring: Arc<Ring>,
        rate: u32,
        #[cfg(target_arch = "wasm32")] feeder: Option<Feeder>,
    ) -> Self {
        Self {
            reader: FedConsumer::new(ring.clone(), rate),
            ring,
            #[cfg(target_arch = "wasm32")]
            feeder,
            #[cfg(all(test, not(target_arch = "wasm32")))]
            stalled: false,
        }
    }

    /// Where the channels of the frames it gives stand.
    pub(crate) fn speakers(&self) -> Speakers {
        self.ring.speakers()
    }

    /// The clock of what this plays, at the stream's `rate`.
    #[cfg_attr(
        not(all(feature = "video", not(target_arch = "wasm32"))),
        allow(dead_code)
    )]
    pub(crate) fn clock(&self, rate: u32) -> StreamClock {
        StreamClock::new(self.ring.clone(), rate)
    }

    /// Tell the clock what was heard, after mixing a block of the output's
    /// buffer stamped `at` ([`stamp`]; 0 without a device): what was read
    /// less `lag` frames a stretcher read ahead, moving on at `tempo`.
    pub(crate) fn publish_heard(&mut self, at: u64, buffer: u64, lag: f64, tempo: f64) {
        self.reader.publish_heard(at, buffer, lag, tempo);
    }

    /// The voice isn't mixed this block (see [`FedConsumer::idle`]).
    pub(crate) fn idle(&mut self) {
        self.reader.idle();
    }

    /// Whether a flush came that this hasn't read past (see
    /// [`FedConsumer::flushed`]).
    pub(crate) fn flushed(&self) -> bool {
        self.reader.flushed()
    }

    /// The voice is over: stop the decoder now (an atomic store, fit for
    /// the audio thread) rather than when the voice is freed, which waits
    /// for the next sound to be played.
    pub(crate) fn close(&self) {
        self.reader.close();
    }
}

/// Start decoding `stream` ahead, for a voice on an output of `output`'s
/// speakers: on a worker thread where there are threads, else on the
/// audio callback.
pub(crate) fn start(stream: Box<dyn PcmStream>, loops: LoopPoints, output: &Speakers) -> Consumer {
    let rate = stream.rate();
    let ring = Ring::new(
        RING_FRAMES,
        voice_speakers(stream.speakers().positions(), output),
    );
    let mut feeder = Feeder::new(stream, ring.clone(), loops);
    // A head start, so the first callbacks have frames.
    let mut step = Step::Progress;
    while step == Step::Progress && ring.len_frames() < PREFILL_FRAMES {
        step = feeder.step();
    }
    #[cfg(target_arch = "wasm32")]
    {
        Consumer::new(ring, rate, (step != Step::Done).then_some(feeder))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        // A stream the head start decoded whole needs no thread, unless it
        // may still be told to go on from elsewhere (a video's sound,
        // sought): the thread then waits for that at once.
        if step == Step::Done && !feeder.stream.may_jump() {
            return Consumer::new(ring, rate);
        }
        let spawned = std::thread::Builder::new()
            .name("stipple-music".into())
            .spawn(move || {
                let mut step = step;
                loop {
                    match step {
                        Step::Progress => {}
                        // Until the consumer has made room; `close` wakes
                        // it sooner.
                        Step::Full => {
                            std::thread::park_timeout(std::time::Duration::from_millis(10));
                        }
                        Step::Done if feeder.wait_for_jump() => {}
                        Step::Done => break,
                    }
                    step = feeder.step();
                }
            });
        match spawned {
            Ok(worker) => {
                *ring.worker.lock().unwrap_or_else(|e| e.into_inner()) = Some(worker);
            }
            Err(_) => ring.set_ended(),
        }
        Consumer::new(ring, rate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_devices_buffer_plays_over_the_time_after_it_was_asked_for() {
        let rate = 48_000.0;
        let ms = |n: u64| n * 1_000_000;
        // A buffer of 480 frames (10 ms), asked for at 1 s, after 4800.
        let at = |now: u64| played_at(5280, 4800, ms(1000), now, rate);
        assert_eq!(at(ms(1000)), 4800.0);
        assert_eq!(at(ms(1005)), 5040.0);
        assert_eq!(at(ms(1010)), 5280.0);
        // No further than it went: an output that stopped asking (the app
        // in the background, an interruption) stops the clock.
        assert_eq!(at(ms(5000)), 5280.0);
        // A reader a little behind the stamp.
        assert_eq!(at(ms(999)), 4800.0);
        // Without a device, what was rendered is played.
        assert_eq!(played_at(5280, 4800, 0, 0, rate), 5280.0);
    }

    /// A flush in the middle of a device's buffer: the clock goes on in a
    /// line through the rest of it, from where the flush put it.
    #[test]
    fn a_flush_in_a_buffer_moves_where_the_buffer_started_with_it() {
        let ring = Ring::new(4096, Speakers::STEREO);
        let mut p = Progress::default();
        p.publish(&ring, 4800, 7, 1, 0, 1.0);
        // The next buffer: 100 frames, a flush to frame 96 000, 380 more.
        p.jump(4900, 96_000);
        p.publish(&ring, 96_380, 9, 2, 1, 1.0);
        let (played, before, at, flush, _) = ring.read_played();
        assert_eq!((played, before, at, flush), (96_380, 95_900, 9, 1));
        // Halfway through the buffer's 10 ms, halfway through its frames.
        assert_eq!(
            played_at(played, before, 1_000_000, 6_000_000, 48_000.0),
            96_140.0
        );
        // Back past where the buffer started: never below the start.
        let mut q = Progress::default();
        q.publish(&ring, 4800, 7, 1, 0, 1.0);
        q.jump(4900, 0);
        q.publish(&ring, 380, 9, 2, 1, 1.0);
        assert_eq!(ring.read_played(), (380, 0, 9, 1, 1.0));
    }
}
