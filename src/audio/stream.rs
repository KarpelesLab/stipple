//! Streamed music: decoded a little ahead of the playback position into a
//! ring buffer.
//!
//! On threaded targets a worker thread decodes into the ring and the audio
//! callback reads from it; neither ever waits for the other. The ring is a
//! single-producer, single-consumer queue of `f32` bit patterns in atomics,
//! so it needs no lock and no `unsafe`. On the web, which has no threads, the
//! audio callback (already on the page's main thread) decodes into the ring
//! itself when it runs low.

use super::AudioError;
use super::decode::PcmStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// Frames of decoded music kept ahead of the playback position (about 0.7 s
/// at 48 kHz).
const RING_FRAMES: usize = 1 << 15;

/// Frames decoded before music starts, on the caller's thread.
const PREFILL_FRAMES: usize = 4096;

/// A lock-free single-producer, single-consumer ring of stereo frames.
#[derive(Debug)]
pub(crate) struct Ring {
    slots: Box<[AtomicU32]>,
    mask: usize,
    /// Samples written / read so far (they only grow).
    head: AtomicUsize,
    tail: AtomicUsize,
    /// The producer reached the end and won't write again.
    ended: AtomicBool,
    /// The consumer is gone: the producer should stop.
    closed: AtomicBool,
    /// What the consumer played, for a [`StreamClock`]: three values the
    /// audio thread writes together, under a sequence number that's odd
    /// while it writes (the reader tries again), so nobody locks.
    seq: AtomicU64,
    /// Frames read as of the output's last buffer.
    played: AtomicU64,
    /// Frames read before that buffer.
    played_before: AtomicU64,
    /// When that buffer was asked for ([`stamp`]); 0 for a mixer with no
    /// device, whose audio is played as soon as it's rendered.
    played_at: AtomicU64,
    /// The thread decoding into it, for [`StreamClock::close`] to wait for.
    #[cfg(not(target_arch = "wasm32"))]
    worker: std::sync::Mutex<Option<std::thread::JoinHandle<()>>>,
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

/// How far a stream has played, read from any thread: what a video shows
/// its frames against. See [`Audio::play_stream`](super::Audio::play_stream).
#[cfg_attr(
    not(all(feature = "video", not(target_arch = "wasm32"))),
    allow(dead_code)
)]
#[derive(Clone, Debug)]
pub(crate) struct StreamClock {
    ring: Arc<Ring>,
    rate: u32,
}

#[cfg_attr(
    not(all(feature = "video", not(target_arch = "wasm32"))),
    allow(dead_code)
)]
impl StreamClock {
    /// The time into the stream that has been handed to the output: the
    /// stream's own frames, so the silence of an underrun, a pause (the
    /// voice's, its group's, the mixer's) or a stopped output doesn't count.
    ///
    /// A device asks for a buffer at a time and plays it over the time that
    /// follows, so between two buffers this moves on with the clock, as far
    /// as the last buffer went. An offline mixer's is what was rendered.
    pub(crate) fn played(&self) -> std::time::Duration {
        let (played, before, at) = self.ring.read_played();
        let now = if at == 0 { 0 } else { stamp() };
        let rate = f64::from(self.rate.max(1));
        std::time::Duration::from_secs_f64(played_at(played, before, at, now, rate) / rate)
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
}

/// The frames (of a stream at `rate`) played by `now`, given those read by
/// the end of the last buffer (`played`), those read before it (`before`)
/// and when it was asked for (`at`; 0: no device, all of it is played).
#[cfg_attr(
    not(all(feature = "video", not(target_arch = "wasm32"))),
    allow(dead_code)
)]
fn played_at(played: u64, before: u64, at: u64, now: u64, rate: f64) -> f64 {
    if at == 0 {
        return played as f64;
    }
    let since = now.saturating_sub(at) as f64 * 1e-9 * rate;
    before as f64 + since.min(played.saturating_sub(before) as f64)
}

impl Ring {
    pub(crate) fn new(frames: usize) -> Arc<Self> {
        let samples = (frames * 2).next_power_of_two();
        Arc::new(Self {
            slots: (0..samples).map(|_| AtomicU32::new(0)).collect(),
            mask: samples - 1,
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            ended: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            seq: AtomicU64::new(0),
            played: AtomicU64::new(0),
            played_before: AtomicU64::new(0),
            played_at: AtomicU64::new(0),
            #[cfg(not(target_arch = "wasm32"))]
            worker: std::sync::Mutex::new(None),
        })
    }

    /// Publish what was played. Consumer only.
    fn write_played(&self, played: u64, before: u64, at: u64) {
        self.seq.fetch_add(1, Ordering::AcqRel);
        self.played.store(played, Ordering::Release);
        self.played_before.store(before, Ordering::Release);
        self.played_at.store(at, Ordering::Release);
        self.seq.fetch_add(1, Ordering::AcqRel);
    }

    /// (frames played, frames played before the last buffer, its stamp).
    fn read_played(&self) -> (u64, u64, u64) {
        let mut tries = 0u32;
        loop {
            let seq = self.seq.load(Ordering::Acquire);
            let v = (
                self.played.load(Ordering::Acquire),
                self.played_before.load(Ordering::Acquire),
                self.played_at.load(Ordering::Acquire),
            );
            if seq & 1 == 0 && self.seq.load(Ordering::Acquire) == seq {
                return v;
            }
            // The audio thread is between its two increments: a few
            // instructions, unless it was descheduled there.
            tries += 1;
            if tries > 64 {
                std::thread::yield_now();
            } else {
                std::hint::spin_loop();
            }
        }
    }

    /// Frames there's room for.
    pub(crate) fn free_frames(&self) -> usize {
        let used = self
            .head
            .load(Ordering::Relaxed)
            .wrapping_sub(self.tail.load(Ordering::Acquire));
        (self.slots.len() - used) / 2
    }

    /// Frames waiting to be read.
    pub(crate) fn len_frames(&self) -> usize {
        self.head
            .load(Ordering::Acquire)
            .wrapping_sub(self.tail.load(Ordering::Relaxed))
            / 2
    }

    /// Write as many whole frames of `samples` (interleaved stereo) as fit;
    /// returns how many samples went in. Producer only.
    pub(crate) fn push(&self, samples: &[f32]) -> usize {
        let n = (self.free_frames() * 2).min(samples.len() & !1);
        let head = self.head.load(Ordering::Relaxed);
        for (i, s) in samples[..n].iter().enumerate() {
            self.slots[head.wrapping_add(i) & self.mask].store(s.to_bits(), Ordering::Relaxed);
        }
        self.head.store(head.wrapping_add(n), Ordering::Release);
        n
    }

    /// Read one frame. Consumer only.
    pub(crate) fn pop(&self) -> Option<[f32; 2]> {
        let tail = self.tail.load(Ordering::Relaxed);
        if self.head.load(Ordering::Acquire).wrapping_sub(tail) < 2 {
            return None;
        }
        let l = f32::from_bits(self.slots[tail & self.mask].load(Ordering::Relaxed));
        let r =
            f32::from_bits(self.slots[tail.wrapping_add(1) & self.mask].load(Ordering::Relaxed));
        self.tail.store(tail.wrapping_add(2), Ordering::Release);
        Some([l, r])
    }

    pub(crate) fn set_ended(&self) {
        self.ended.store(true, Ordering::Release);
    }

    pub(crate) fn is_ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// Tell the producer to stop: the voice is over.
    fn close(&self) {
        self.closed.store(true, Ordering::Release);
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
    /// Decoded stereo samples not yet in the ring.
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
        Self {
            stream,
            ring,
            loops,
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

    /// Fill `pending` with the next chunk (as stereo, inside the loop
    /// points); `false` at the end.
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
            let ch = usize::from(self.stream.channels()).max(1);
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
            self.pending.reserve((hi - lo) * 2);
            for f in lo..hi {
                let l = chunk[f * ch];
                let r = if ch > 1 { chunk[f * ch + 1] } else { l };
                self.pending.push(l);
                self.pending.push(r);
            }
            self.since_rewind += (hi - lo) as u64;
            return Ok(true);
        }
    }
}

/// The audio thread's end of a music stream.
pub(crate) struct Consumer {
    ring: Arc<Ring>,
    /// Frames read from the ring.
    read: u64,
    /// The buffer being mixed ([`publish`](Self::publish)'s stamp) and the
    /// frames read before it.
    buffer: u64,
    before: u64,
    published: u64,
    /// On the web, the decoder runs here, on the audio callback.
    #[cfg(target_arch = "wasm32")]
    feeder: Option<Feeder>,
}

impl Consumer {
    /// The next frame; silence (counted in `underruns`) if the decoder is
    /// behind, `None` once the stream ended and everything was played.
    pub(crate) fn next(&mut self, underruns: &AtomicU64) -> Option<[f32; 2]> {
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
        // thread instead of racing it, however loaded the runner.
        #[cfg(all(test, not(target_arch = "wasm32")))]
        {
            let waited = std::time::Instant::now();
            while self.ring.len_frames() == 0
                && !self.ring.is_ended()
                && waited.elapsed() < std::time::Duration::from_secs(10)
            {
                std::thread::sleep(std::time::Duration::from_micros(200));
            }
        }
        match self.ring.pop() {
            Some(f) => {
                self.read += 1;
                Some(f)
            }
            None if self.ring.is_ended() => None,
            None => {
                underruns.fetch_add(1, Ordering::Relaxed);
                Some([0.0; 2])
            }
        }
    }
}

impl Consumer {
    fn new(ring: Arc<Ring>, #[cfg(target_arch = "wasm32")] feeder: Option<Feeder>) -> Self {
        Self {
            ring,
            read: 0,
            buffer: 0,
            before: 0,
            published: 0,
            #[cfg(target_arch = "wasm32")]
            feeder,
        }
    }

    /// The clock of what this plays, at the stream's `rate`.
    #[cfg_attr(
        not(all(feature = "video", not(target_arch = "wasm32"))),
        allow(dead_code)
    )]
    pub(crate) fn clock(&self, rate: u32) -> StreamClock {
        StreamClock {
            ring: self.ring.clone(),
            rate,
        }
    }

    /// Tell the clock what was read, after mixing a block of the output's
    /// buffer stamped `at` ([`stamp`]; 0 without a device).
    pub(crate) fn publish(&mut self, at: u64, buffer: u64) {
        if buffer != self.buffer {
            self.buffer = buffer;
            self.before = self.published;
        }
        self.published = self.read;
        self.ring.write_played(self.read, self.before, at);
    }
}

impl Consumer {
    /// The voice is over: stop the decoder now (an atomic store, fit for
    /// the audio thread) rather than when the voice is freed, which waits
    /// for the next sound to be played.
    pub(crate) fn close(&self) {
        self.ring.close();
    }
}

impl Drop for Consumer {
    fn drop(&mut self) {
        self.ring.close();
    }
}

/// Start decoding `stream` ahead: on a worker thread where there are
/// threads, else on the audio callback.
pub(crate) fn start(stream: Box<dyn PcmStream>, loops: LoopPoints) -> Consumer {
    let ring = Ring::new(RING_FRAMES);
    let mut feeder = Feeder::new(stream, ring.clone(), loops);
    // A head start, so the first callbacks have frames.
    let mut step = Step::Progress;
    while step == Step::Progress && ring.len_frames() < PREFILL_FRAMES {
        step = feeder.step();
    }
    #[cfg(target_arch = "wasm32")]
    {
        Consumer::new(ring, (step != Step::Done).then_some(feeder))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if step == Step::Done {
            return Consumer::new(ring);
        }
        let spawned = std::thread::Builder::new()
            .name("stipple-music".into())
            .spawn(move || {
                loop {
                    match feeder.step() {
                        Step::Progress => {}
                        // Until the consumer has made room; `close` wakes
                        // it sooner.
                        Step::Full => {
                            std::thread::park_timeout(std::time::Duration::from_millis(10));
                        }
                        Step::Done => break,
                    }
                }
            });
        match spawned {
            Ok(worker) => {
                *ring.worker.lock().unwrap_or_else(|e| e.into_inner()) = Some(worker);
            }
            Err(_) => ring.set_ended(),
        }
        Consumer::new(ring)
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
}
