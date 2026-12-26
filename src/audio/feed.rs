//! Sound the app decodes itself, written into a stream it plays
//! ([`Audio::play_stream`](super::Audio::play_stream)): the app's end, a
//! [`StreamWriter`], and the audio thread's, which reads it.
//!
//! The two meet in a [`Ring`] of frames. The writer may drop what it
//! wrote and the output hasn't taken (a flush, for a seek): the reader
//! notices the frames it reads now follow the flush and starts the stream's
//! time again where the flush said. Wherever what it plays breaks (a flush,
//! or the writer falling behind) it doesn't click: the last frame heard
//! fades to silence over 5 ms while the frames after the break rise from
//! it over the same time.

use super::downmix::{Fit, Frame, MAX_CHANNELS, Speakers, voice_speakers};
use super::stream::{Progress, Ring, StreamClock};
use super::stretch::Pulled;
use oxideav_core::ChannelPosition;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// The app's end of a stream it plays ([`Audio::play_stream`](super::Audio::play_stream)):
/// interleaved `f32` samples written in as the app decodes them, played
/// through the mixer like any voice.
///
/// It holds about a second of sound. [`write`](Self::write) never waits: it
/// takes the frames there's room for, and [`free_frames`](Self::free_frames)
/// says how many that is, so a decoder decodes as the sound plays rather
/// than ahead of it. [`end`](Self::end) (or dropping the writer) lets what's
/// written play out and the voice end; [`flush`](Self::flush) drops it (a
/// seek). [`clock`](Self::clock) says how much of the stream the output has
/// played.
///
/// ```no_run
/// use std::time::Duration;
/// use stipple::audio::{Audio, Group, PlayParams};
///
/// # fn decode_next() -> Option<Vec<f32>> { None }
/// let audio = Audio::shared();
/// let (voice, mut writer) = audio.play_stream(48_000, 2, PlayParams::default().group(Group::MUSIC));
/// let clock = writer.clock(); // for the thread that draws
/// std::thread::spawn(move || {
///     while let Some(chunk) = decode_next() {
///         // Interleaved stereo: two samples a frame.
///         let mut rest = &chunk[..];
///         while !rest.is_empty() {
///             if writer.is_closed() {
///                 return; // the voice was stopped
///             }
///             let taken = writer.write(rest);
///             rest = &rest[taken..];
///             if !rest.is_empty() {
///                 // Full: wait for the output to take some.
///                 std::thread::sleep(Duration::from_millis(10));
///             }
///         }
///     }
///     writer.end(); // what's written plays out, then the voice ends
/// });
/// ```
pub struct StreamWriter {
    ring: Arc<Ring>,
    rate: u32,
    channels: u16,
    /// How a frame written becomes the ring's.
    fit: Fit,
}

impl fmt::Debug for StreamWriter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamWriter")
            .field("rate", &self.rate)
            .field("channels", &self.channels)
            .field("free_frames", &self.free_frames())
            .field("closed", &self.is_closed())
            .finish()
    }
}

/// A sample as it's played: anything not a number is silence.
fn clean(s: f32) -> f32 {
    if s.is_finite() { s } else { 0.0 }
}

impl StreamWriter {
    /// The writer of a stream at `rate` frames per second whose frames'
    /// channels stand at `from` (WAVE's order for the app's, a decoder's
    /// layout for a video stream's), for a voice on an output of
    /// `output`'s speakers.
    pub(crate) fn at(rate: u32, from: &[Option<ChannelPosition>], output: &Speakers) -> Self {
        // About a second of sound, whatever its rate (the ring holds a
        // power of two).
        let frames = (rate as usize).clamp(4096, 1 << 20);
        let speakers = voice_speakers(from, output);
        Self {
            ring: Ring::new(frames, speakers),
            rate,
            channels: from.len() as u16,
            fit: Fit::new(from, &speakers),
        }
    }

    pub(crate) fn ring(&self) -> &Arc<Ring> {
        &self.ring
    }

    /// The stream's rate, in frames per second.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Samples per frame.
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Frames [`write`](Self::write) would take now: what the output has
    /// taken since the writer filled it. Zero once the voice is over.
    pub fn free_frames(&self) -> usize {
        if self.is_closed() {
            0
        } else {
            self.ring.free_frames()
        }
    }

    /// The sound written and not yet taken by the output.
    pub fn buffered(&self) -> Duration {
        Duration::from_secs_f64(self.ring.len_frames() as f64 / f64::from(self.rate.max(1)))
    }

    /// Write interleaved samples, `channels` a frame, as many whole frames as
    /// there's room for; returns how many samples it took (so the rest is
    /// `&samples[taken..]`). It never waits. More than two channels are
    /// taken in WAVE's order (L R C LFE Ls Rs Lb Rb; 3.0, quad, 5.0, 6.1
    /// for those counts) and play on the output's own channels where it
    /// has them; on a stereo output (or of more than eight) they are
    /// folded down to stereo: the centre and the surrounds at -3 dB into
    /// their side, the LFE dropped, as ITU-R BS.775 has it. Samples that
    /// aren't numbers (NaN, infinities) play as silence.
    ///
    /// It takes nothing once the voice is over ([`is_closed`](Self::is_closed)).
    pub fn write(&mut self, samples: &[f32]) -> usize {
        if self.is_closed() {
            return 0;
        }
        let ch = usize::from(self.channels);
        let frames = samples.len() / ch;
        let fit = &self.fit;
        let n = self.ring.push_frames(frames, |i| {
            let f = &samples[i * ch..];
            fit.frame(|c| clean(f[c]))
        });
        n * ch
    }

    /// Drop everything written that the output hasn't taken (a seek, a
    /// change of channel), without a click: what was playing fades out over
    /// 5 ms, and what's written next fades in over as long. Its room is free
    /// at once.
    ///
    /// `position` is where the stream now stands, the time of the next
    /// frame written: the [`clock`](Self::clock) reads it at once, and goes
    /// on from there as those frames play.
    pub fn flush(&mut self, position: Duration) {
        let frame = (position.as_secs_f64() * f64::from(self.rate.max(1))).round();
        self.ring.flush(frame.min(u64::MAX as f64) as u64);
    }

    /// No more sound comes: what's written plays out, then the voice ends.
    /// Dropping the writer does the same.
    pub fn end(self) {}

    /// Say whether more is being written now (a video stream's sound
    /// thread: decoding, or waiting for segments): an offline render in
    /// the crate's tests waits for what's coming rather than racing the
    /// writer.
    #[cfg_attr(any(target_arch = "wasm32", not(feature = "video")), allow(dead_code))]
    pub(crate) fn set_producing(&self, on: bool) {
        self.ring.set_producing(on);
    }

    /// The stream's clock: how much of it the output has played.
    pub fn clock(&self) -> StreamClock {
        StreamClock::new(self.ring.clone(), self.rate)
    }

    /// Whether the voice is over (stopped, or ended): nothing written now
    /// would play, and [`write`](Self::write) takes nothing.
    pub fn is_closed(&self) -> bool {
        self.ring.is_closed()
    }
}

impl Drop for StreamWriter {
    fn drop(&mut self) {
        self.ring.set_ended();
    }
}

/// The audio thread's end of a stream the app writes.
pub(crate) struct FedConsumer {
    ring: Arc<Ring>,
    /// The stream's frame the next frame read is.
    next: u64,
    /// The flush whose frames are being read (its number, 0 for none).
    flush: u64,
    /// The ring position after the last frame read: a frame read anywhere
    /// else follows a flush that dropped those between.
    expect: usize,
    /// Something of the stream is playing (or fading): a break now is
    /// heard, so it fades, and running dry is an underrun. Not before the
    /// first frame, nor after the voice was held (paused).
    flowing: bool,
    /// Frames a fade lasts: 5 ms at the stream's rate.
    fade: u32,
    /// Samples in a frame.
    channels: usize,
    /// The last frame given to the mixer.
    last: Frame,
    /// A frame fading to silence (where the sound broke), and the frames
    /// of its fade still to come.
    held: Frame,
    held_left: u32,
    /// Frames of a fade in still to come (after a break).
    rise_left: u32,
    /// The stream broke (it ran dry): the next frame fades in.
    broke: bool,
    progress: Progress,
    /// In the crate's tests: a wait for the writer timed out, and it
    /// hasn't caught up since.
    #[cfg(all(test, not(target_arch = "wasm32")))]
    stalled: bool,
}

impl FedConsumer {
    pub(crate) fn new(ring: Arc<Ring>, rate: u32) -> Self {
        let channels = ring.channels();
        Self {
            ring,
            next: 0,
            flush: 0,
            expect: 0,
            flowing: false,
            fade: (rate / 200).max(1),
            channels,
            last: [0.0; MAX_CHANNELS],
            held: [0.0; MAX_CHANNELS],
            held_left: 0,
            rise_left: 0,
            broke: false,
            progress: Progress::default(),
            #[cfg(all(test, not(target_arch = "wasm32")))]
            stalled: false,
        }
    }

    /// The next frame; silence while the writer is behind (counted in
    /// `underruns` once the stream has been playing), `None` once it ended
    /// and everything was played.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn next(&mut self, underruns: &AtomicU64) -> Option<Frame> {
        match self.pull(underruns) {
            Pulled::Frame(f) | Pulled::Jump(f) | Pulled::Dry(f) => Some(f),
            Pulled::End => None,
        }
    }

    /// [`next`](Self::next), saying what the frame is: the stream's, the
    /// first after a flush, or silence (and fades) while the writer is
    /// behind or a fence holds it (see [`Ring::raise_fence`]).
    pub(crate) fn pull(&mut self, underruns: &AtomicU64) -> Pulled {
        // In the crate's tests, an offline render waits for a writer that
        // says it's writing (a video stream's sound thread) instead of
        // racing it, however loaded the runner. An app's writer never says
        // so: its underruns are what they are.
        // One that doesn't come within 10 s isn't waited for again until
        // it has (the test fails on what it heard, not 10 s a frame later).
        #[cfg(all(test, not(target_arch = "wasm32")))]
        {
            let ring = &self.ring;
            let behind = || ring.len_frames() == 0 && !ring.is_ended() && ring.is_producing();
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
        let mut jumped = false;
        let ch = self.channels;
        // Held for a flush to come: what's there is from before it.
        let fenced = self.ring.fenced();
        let taken = if fenced { None } else { self.ring.take() };
        let fresh = match taken {
            Some((at, frame)) => {
                let mut broke = at != self.expect;
                if let Some((n, flushed_at, base)) = self.ring.try_read_flush()
                    && n != self.flush
                    && at_or_past(at, flushed_at)
                {
                    // The first frame after a flush (or a later one, if
                    // the flush came while this read): the stream's time
                    // starts again from the flush's.
                    let to = base.saturating_add((at.wrapping_sub(flushed_at) / ch) as u64);
                    self.progress.jump(self.next, to);
                    self.next = to;
                    self.flush = n;
                    broke = true;
                    jumped = true;
                }
                self.expect = at.wrapping_add(ch);
                self.next = self.next.saturating_add(1);
                if (broke || self.broke) && self.flowing {
                    self.start_hold();
                    self.rise_left = self.fade;
                }
                self.broke = false;
                self.flowing = true;
                Some(frame)
            }
            // (Held for a flush, it goes on: the producer writes again.)
            None if self.ring.is_ended() && !fenced => return Pulled::End,
            None => {
                if self.flowing {
                    // Ran dry: the last frame fades out. Not an underrun
                    // while a flush's frames haven't come yet.
                    if !fenced && self.ring.flush_number() == self.flush {
                        underruns.fetch_add(1, Ordering::Relaxed);
                    }
                    if !self.broke {
                        self.broke = true;
                        self.start_hold();
                    }
                }
                None
            }
        };
        let mut out = [0.0f32; MAX_CHANNELS];
        if let Some(f) = fresh {
            let gain = if self.rise_left > 0 {
                let g = 1.0 - self.rise_left as f32 / self.fade as f32;
                self.rise_left -= 1;
                g
            } else {
                1.0
            };
            for (o, x) in out[..ch].iter_mut().zip(&f) {
                *o = x * gain;
            }
        }
        if self.held_left > 0 {
            let g = self.held_left as f32 / self.fade as f32;
            self.held_left -= 1;
            for (o, x) in out[..ch].iter_mut().zip(&self.held) {
                *o += x * g;
            }
        }
        self.last = out;
        match fresh {
            Some(_) if jumped => Pulled::Jump(out),
            Some(_) => Pulled::Frame(out),
            None => Pulled::Dry(out),
        }
    }

    /// Where the channels of the frames it gives stand.
    pub(crate) fn speakers(&self) -> Speakers {
        self.ring.speakers()
    }

    /// Fade the last frame out from here, unless one is fading already.
    fn start_hold(&mut self) {
        if self.held_left == 0 {
            self.held = self.last;
            self.held_left = self.fade;
        }
    }

    /// The voice isn't playing this block (it, its group or the mixer is
    /// paused): its sound stopped where it was, so nothing fades when it
    /// carries on.
    pub(crate) fn idle(&mut self) {
        self.flowing = false;
        self.broke = false;
        self.held_left = 0;
        self.rise_left = 0;
        self.last = [0.0; MAX_CHANNELS];
    }

    /// Whether a flush came that this hasn't read past: the frames the
    /// voice read ahead (a few, to interpolate) are from before it.
    pub(crate) fn flushed(&self) -> bool {
        self.ring.flush_number() != self.flush
    }

    /// Tell the clock where the stream stands, after mixing a block of the
    /// output's buffer `buffer`, stamped `stamp`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn publish(&mut self, stamp: u64, buffer: u64) {
        self.publish_heard(stamp, buffer, 0.0, 1.0);
    }

    /// [`publish`](Self::publish) where the frame heard is `lag` frames
    /// before the next one read (a stretcher reads ahead), and the stream
    /// moves on at `tempo` frames per frame heard.
    pub(crate) fn publish_heard(&mut self, stamp: u64, buffer: u64, lag: f64, tempo: f64) {
        let at = (self.next as f64 - lag).round().max(0.0) as u64;
        self.progress
            .publish(&self.ring, at, stamp, buffer, self.flush, tempo);
    }

    /// The voice is over: the writer stops taking anything.
    pub(crate) fn close(&self) {
        self.ring.close();
    }
}

impl Drop for FedConsumer {
    fn drop(&mut self) {
        self.ring.close();
    }
}

/// Whether ring position `a` is at or past `b`.
fn at_or_past(a: usize, b: usize) -> bool {
    a.wrapping_sub(b) as isize >= 0
}
