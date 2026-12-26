//! Time-stretching: a voice played faster or slower than it was recorded,
//! at its own pitch ([`PlayParams::tempo`](super::PlayParams::tempo)).
//!
//! WSOLA (waveform-similarity overlap-add), as SoundTouch's `TDStretch`
//! does it. The stream is cut into sequences of 40 ms, each laid after the
//! last with a 10 ms crossfade. A sequence is taken from where the tempo
//! puts it, give or take 15 ms: at the offset where its start looks most
//! like the continuation of the last one (the highest normalized
//! cross-correlation), so the waveforms line up and the joins don't beat.
//! At tempo 2 each sequence of 30 ms heard skips 30 ms of the stream; at
//! 0.5 each 15 ms of the stream is heard twice over. The samples are never
//! resampled, so the pitch stays.
//!
//! It runs on the audio thread, in the voice, between the source and the
//! interpolation that converts the source's rate (and applies a
//! [`speed`](super::PlayParams::speed)): a change of tempo takes effect at
//! the next sequence, within 30 ms. Its buffers are allocated when it's
//! made, off the audio thread, and only reused there. At tempo 1 it isn't
//! in the way: the stream plays through exactly, from the first sequence
//! that starts at tempo 1 on.
//!
//! It says where the stream stands in what is heard ([`Stretch::lag`]):
//! the frames read ahead to find and crossfade the next sequence aren't
//! heard yet. The position moves on smoothly at the tempo through each
//! sequence (the offset a sequence was taken at, up to 15 ms, isn't in
//! it), and steps forward by that offset, at most 15 ms, where the tempo
//! goes back to 1 and the stream plays through again.

use super::downmix::{Frame, MAX_CHANNELS};

/// The slowest tempo a voice plays at.
pub(crate) const MIN_TEMPO: f32 = 0.25;
/// The fastest.
pub(crate) const MAX_TEMPO: f32 = 4.0;

/// A tempo as it plays: within [`MIN_TEMPO`] and [`MAX_TEMPO`], 1 for
/// anything not a number.
pub(crate) fn sanitize_tempo(tempo: f32) -> f32 {
    if tempo.is_finite() {
        tempo.clamp(MIN_TEMPO, MAX_TEMPO)
    } else {
        1.0
    }
}

/// What a stream gives the stretcher when asked for a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Pulled {
    /// Its next frame.
    Frame(Frame),
    /// The stream's next frame, after a break in it (a flush): what was
    /// read before doesn't go on into it.
    Jump(Frame),
    /// No frame yet (the writer is behind): this plays meanwhile, and isn't
    /// part of the stream.
    Dry(Frame),
    /// The end.
    End,
}

/// A stream stretched in time; see the [module](self).
pub(crate) struct Stretch {
    /// Channels in a frame (the rest of each is zero).
    channels: usize,
    /// A sequence, the crossfade between two, and how far from its place a
    /// sequence may be taken: frames at the stream's rate.
    seq: usize,
    overlap: usize,
    window: usize,
    /// The tempo asked for: the next sequence takes it.
    tempo: f64,
    /// Stretching, rather than playing the stream through.
    engaged: bool,
    /// Frames read and not yet passed: from where the next sequence
    /// nominally starts (`frac` of a frame further on).
    input: Vec<Frame>,
    /// The continuation of the last sequence, faded out into the next
    /// (empty before the first), and its mono mix.
    mid: Vec<Frame>,
    mid_mono: Vec<f32>,
    /// The sequence being played, and how far.
    out: Vec<Frame>,
    out_pos: usize,
    /// Where `out[0]` is in the stream (frames since the stretcher last
    /// started over), and the stream's frames per frame of `out`.
    out_at: f64,
    out_tempo: f64,
    /// Frames passed since the stretcher last started over, and the
    /// fraction of a frame the next sequence starts past them.
    removed: u64,
    frac: f64,
    /// Frames to pass as they're read: a sequence's step past the frames
    /// read so far (above tempo 2 or so).
    skip: u64,
    /// The stream ended.
    ended: bool,
    scratch: Vec<Frame>,
}

impl std::fmt::Debug for Stretch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stretch")
            .field("tempo", &self.tempo)
            .field("engaged", &self.engaged)
            .finish()
    }
}

impl Stretch {
    /// A stretcher for a stream at `rate` frames per second, of
    /// `channels` channels, at tempo 1.
    pub(crate) fn new(rate: u32, channels: usize) -> Self {
        let rate = rate.max(1) as usize;
        let overlap = (rate / 100).max(8);
        let seq = (rate / 25).max(3 * overlap);
        let window = (rate * 15 / 1000).max(8);
        let input = window + seq + 1;
        Self {
            channels: channels.clamp(1, MAX_CHANNELS),
            seq,
            overlap,
            window,
            tempo: 1.0,
            engaged: false,
            input: Vec::with_capacity(input),
            mid: Vec::with_capacity(overlap),
            mid_mono: Vec::with_capacity(overlap),
            out: Vec::with_capacity(input + overlap),
            out_pos: 0,
            out_at: 0.0,
            out_tempo: 1.0,
            removed: 0,
            frac: 0.0,
            skip: 0,
            ended: false,
            scratch: Vec::with_capacity(overlap),
        }
    }

    /// Play at `tempo` (sanitized) from the next sequence on.
    pub(crate) fn set_tempo(&mut self, tempo: f32) {
        self.tempo = f64::from(sanitize_tempo(tempo));
    }

    /// The tempo the frames being handed out were made at: the stream's
    /// frames per frame heard (1 while it plays through).
    pub(crate) fn current_tempo(&self) -> f64 {
        if self.out_pos < self.out.len() {
            self.out_tempo
        } else if self.engaged {
            self.tempo
        } else {
            1.0
        }
    }

    /// Frames of the stream read and not yet heard: how far what's been
    /// read is ahead of the next frame handed out. Below zero where a step
    /// skips frames not read yet (above tempo 2 or so).
    pub(crate) fn lag(&self) -> f64 {
        if !self.engaged && self.out_pos >= self.out.len() {
            return 0.0;
        }
        let read = (self.removed + self.input.len() as u64) as f64;
        read - (self.out_at + self.out_pos as f64 * self.out_tempo)
    }

    /// Forget everything read (a seek): the next frame starts over, and
    /// nothing fades in from what was played.
    pub(crate) fn reset(&mut self) {
        self.engaged = false;
        self.input.clear();
        self.mid.clear();
        self.mid_mono.clear();
        self.out.clear();
        self.out_pos = 0;
        self.removed = 0;
        self.frac = 0.0;
        self.skip = 0;
        self.ended = false;
    }

    /// The next frame to hear, reading the stream through `pull`; `None`
    /// once it ended and everything was heard.
    pub(crate) fn next(&mut self, pull: &mut dyn FnMut() -> Pulled) -> Option<Frame> {
        loop {
            if self.out_pos < self.out.len() {
                let f = self.out[self.out_pos];
                self.out_pos += 1;
                return Some(f);
            }
            if !self.engaged {
                if self.tempo == 1.0 || self.ended {
                    return match pull() {
                        Pulled::Frame(f) | Pulled::Jump(f) | Pulled::Dry(f) => Some(f),
                        Pulled::End => None,
                    };
                }
                self.start_over();
                self.engaged = true;
            }
            while self.skip > 0 || (!self.ended && self.input.len() < self.window + self.seq) {
                match pull() {
                    Pulled::Frame(f) => {
                        if self.skip > 0 {
                            self.skip -= 1;
                            self.removed += 1;
                        } else {
                            self.input.push(f);
                        }
                    }
                    Pulled::Jump(f) => {
                        self.discontinuity();
                        self.input.push(f);
                    }
                    // Nothing read; the next frame asked for tries again.
                    Pulled::Dry(f) => return Some(f),
                    Pulled::End => {
                        self.ended = true;
                        self.skip = 0;
                    }
                }
            }
            if self.input.is_empty() {
                // The end, and nothing left of it.
                self.engaged = false;
                self.mid.clear();
                self.mid_mono.clear();
                return None;
            }
            self.sequence();
        }
    }

    /// Count from here: nothing read, nothing passed.
    fn start_over(&mut self) {
        self.input.clear();
        self.out.clear();
        self.out_pos = 0;
        self.out_at = 0.0;
        self.removed = 0;
        self.frac = 0.0;
        self.skip = 0;
    }

    /// The stream broke (a flush): what was read before it is dropped, and
    /// what was about to be heard fades out into what follows.
    fn discontinuity(&mut self) {
        self.scratch.clear();
        let rest = self.out[self.out_pos.min(self.out.len())..]
            .iter()
            .chain(self.mid.iter())
            .take(self.overlap);
        self.scratch.extend(rest);
        std::mem::swap(&mut self.mid, &mut self.scratch);
        if self.mid.len() < self.overlap {
            // Too little to fade from: start the next sequence as it is.
            self.mid.clear();
        }
        self.mid_mono.clear();
        let ch = self.channels;
        self.mid_mono
            .extend(self.mid.iter().map(|f| f[..ch].iter().sum::<f32>()));
        self.start_over();
    }

    /// Make the next sequence from what's read.
    fn sequence(&mut self) {
        let (o, seq) = (self.overlap, self.seq);
        let n = self.input.len();
        self.out.clear();
        self.out_pos = 0;
        if n < seq {
            // The last of the stream (less than a sequence): faded in from
            // the last sequence, then as it is.
            let fade = o.min(n);
            self.crossfade(0, fade);
            self.out.extend_from_slice(&self.input[fade..]);
            self.out_at = self.removed as f64 + self.frac;
            self.out_tempo = 1.0;
            self.finish(n);
            return;
        }
        // (Near the end of the stream, a narrower window.)
        let window = self.window.min(n - seq + 1);
        let delta = if self.mid.is_empty() {
            0
        } else {
            self.best_offset(window)
        };
        self.crossfade(delta, o);
        if self.tempo == 1.0 {
            // Back to playing the stream through, from where this sequence
            // was taken.
            self.out.extend_from_slice(&self.input[delta + o..]);
            self.out_at = (self.removed + delta as u64) as f64;
            self.out_tempo = 1.0;
            self.finish(n);
            return;
        }
        self.out
            .extend_from_slice(&self.input[delta + o..delta + seq - o]);
        self.mid.clear();
        self.mid
            .extend_from_slice(&self.input[delta + seq - o..delta + seq]);
        self.mid_mono.clear();
        let ch = self.channels;
        self.mid_mono
            .extend(self.mid.iter().map(|f| f[..ch].iter().sum::<f32>()));
        self.out_at = self.removed as f64 + self.frac;
        self.out_tempo = self.tempo;
        // On to where the next sequence nominally starts.
        let step = (seq - o) as f64 * self.tempo + self.frac;
        let whole = step.floor();
        self.frac = step - whole;
        let whole = whole as usize;
        if whole <= n {
            self.input.drain(..whole);
            self.removed += whole as u64;
        } else {
            self.removed += n as u64;
            self.skip = (whole - n) as u64;
            self.input.clear();
        }
    }

    /// Everything read (`n` frames) is in `out`: the stream plays through
    /// from here.
    fn finish(&mut self, n: usize) {
        self.removed += n as u64;
        self.input.clear();
        self.mid.clear();
        self.mid_mono.clear();
        self.frac = 0.0;
        self.engaged = false;
    }

    /// The first `len` frames of `out`: the last sequence's continuation
    /// fading out as the input from `delta` fades in (the input as it is
    /// before the first sequence).
    fn crossfade(&mut self, delta: usize, len: usize) {
        let src = &self.input[delta..delta + len];
        if self.mid.len() < len {
            self.out.extend_from_slice(src);
            return;
        }
        for (i, (m, x)) in self.mid.iter().zip(src).enumerate() {
            let w = (i as f32 + 0.5) / len as f32;
            let mut f = *m;
            for (f, x) in f.iter_mut().zip(x).take(self.channels) {
                *f += (x - *f) * w;
            }
            self.out.push(f);
        }
    }

    /// Where in the window the next sequence starts best: where its first
    /// frames correlate most with the last one's continuation. A coarse
    /// pass (every fourth offset, every other frame), then the offsets
    /// around the best of it.
    fn best_offset(&self, window: usize) -> usize {
        let o = self.overlap;
        let ch = self.channels;
        let score = |d: usize, step: usize| -> f32 {
            let (mut num, mut den) = (0.0f32, 1e-9f32);
            let mut i = 0;
            while i < o {
                let x = self.input[d + i][..ch].iter().sum::<f32>();
                num += self.mid_mono[i] * x;
                den += x * x;
                i += step;
            }
            num / den.sqrt()
        };
        let mut best = (f32::MIN, 0usize);
        let mut d = 0;
        while d < window {
            let s = score(d, 2);
            if s > best.0 {
                best = (s, d);
            }
            d += 4;
        }
        let lo = best.1.saturating_sub(3);
        let hi = (best.1 + 3).min(window - 1);
        let mut fine = (f32::MIN, best.1);
        for d in lo..=hi {
            let s = score(d, 1);
            if s > fine.0 {
                fine = (s, d);
            }
        }
        fine.1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 16_000;

    /// A frame with `l` and `r` in its two channels.
    fn frame(l: f32, r: f32) -> Frame {
        let mut f = [0.0; MAX_CHANNELS];
        f[0] = l;
        f[1] = r;
        f
    }

    /// A mono sine (in both channels) at `freq`, `frames` long.
    fn sine(freq: f32, frames: usize) -> Vec<Frame> {
        (0..frames)
            .map(|i| {
                let s = (i as f32 * freq / RATE as f32 * std::f32::consts::TAU).sin() * 0.5;
                frame(s, s)
            })
            .collect()
    }

    /// Everything `input` stretches to at `tempo`, and the stream's
    /// position heard after each frame (frames read less the lag).
    fn stretch(input: &[Frame], tempo: f32) -> (Vec<Frame>, Vec<f64>) {
        let mut s = Stretch::new(RATE, 2);
        s.set_tempo(tempo);
        let mut read = 0usize;
        let mut out = Vec::new();
        let mut at = Vec::new();
        loop {
            let mut pull = || match input.get(read) {
                Some(&f) => {
                    read += 1;
                    Pulled::Frame(f)
                }
                None => Pulled::End,
            };
            let Some(f) = s.next(&mut pull) else {
                break;
            };
            out.push(f);
            at.push(read as f64 - s.lag());
        }
        (out, at)
    }

    /// The frequency of `x` (left channel), from its rising zero crossings
    /// between the first and the last.
    fn pitch(x: &[Frame]) -> f64 {
        let rising: Vec<f64> = x
            .windows(2)
            .enumerate()
            .filter(|(_, w)| w[0][0] < 0.0 && w[1][0] >= 0.0)
            .map(|(i, w)| i as f64 + f64::from(-w[0][0] / (w[1][0] - w[0][0])))
            .collect();
        assert!(rising.len() > 10, "a tone, not silence");
        let span = rising[rising.len() - 1] - rising[0];
        (rising.len() - 1) as f64 / span * f64::from(RATE)
    }

    #[test]
    fn at_tempo_1_the_stream_plays_through_exactly() {
        let input = sine(440.0, 8000);
        let (out, at) = stretch(&input, 1.0);
        assert_eq!(out, input);
        assert_eq!(at.last().copied(), Some(8000.0));
    }

    #[test]
    fn the_length_scales_with_the_tempo_and_the_pitch_stays() {
        let input = sine(440.0, 3 * RATE as usize);
        for tempo in [0.25f32, 0.5, 0.75, 1.25, 1.5, 2.0, 3.0, 4.0] {
            let (out, _) = stretch(&input, tempo);
            let want = input.len() as f64 / f64::from(tempo);
            let got = out.len() as f64;
            // Within 50 ms of the stream (what's left at the end, less than
            // a sequence, plays as it is) of the length the tempo makes.
            let slack = 0.05 * f64::from(RATE) * f64::from(tempo.recip().max(1.0));
            assert!(
                (got - want).abs() < slack,
                "tempo {tempo}: {got} frames, not about {want}"
            );
            // The pitch, away from the ends.
            let mid = &out[out.len() / 8..out.len() * 7 / 8];
            let f = pitch(mid);
            assert!((f - 440.0).abs() < 440.0 * 0.01, "tempo {tempo}: {f} Hz");
        }
    }

    #[test]
    fn a_high_tone_keeps_its_pitch_too() {
        let input = sine(2500.0, 2 * RATE as usize);
        for tempo in [0.5f32, 2.0] {
            let (out, _) = stretch(&input, tempo);
            let f = pitch(&out[out.len() / 8..out.len() * 7 / 8]);
            assert!((f - 2500.0).abs() < 2500.0 * 0.01, "tempo {tempo}: {f} Hz");
        }
    }

    #[test]
    fn the_joins_are_smooth() {
        // A sine's steepest step between samples, and no more at the joins
        // (a mismatched join steps by up to twice the amplitude).
        let input = sine(440.0, 2 * RATE as usize);
        let steepest = 0.5 * (440.0 / RATE as f32 * std::f32::consts::TAU);
        for tempo in [0.5f32, 1.5, 2.0] {
            let (out, _) = stretch(&input, tempo);
            let worst = out
                .windows(2)
                .map(|w| (w[1][0] - w[0][0]).abs())
                .fold(0.0f32, f32::max);
            assert!(worst < steepest * 1.5, "tempo {tempo}: a step of {worst}");
        }
    }

    #[test]
    fn the_position_heard_moves_at_the_tempo() {
        let input = sine(440.0, 3 * RATE as usize);
        for tempo in [0.5f32, 1.5, 2.0, 4.0] {
            let (_, at) = stretch(&input, tempo);
            // Frame by frame, through the sequences: by the tempo, and
            // never back.
            for w in at[..at.len() - 2 * RATE as usize / 10].windows(2) {
                let step = w[1] - w[0];
                assert!(
                    (step - f64::from(tempo)).abs() < 1e-6,
                    "tempo {tempo}: a step of {step}"
                );
            }
            // A quarter of a second heard is `tempo` times as much of the
            // stream.
            let q = RATE as usize / 4;
            let moved = at[2 * q] - at[q];
            assert!(
                (moved - f64::from(tempo) * q as f64).abs() < 1e-3,
                "tempo {tempo}: {moved}"
            );
        }
    }

    #[test]
    fn a_change_of_tempo_moves_the_position_on_without_a_jump() {
        let input = sine(440.0, 4 * RATE as usize);
        // From frame heard on, the tempo.
        let schedule = [
            (0usize, 1.0f32),
            (8000, 2.0),
            (16000, 0.5),
            (24000, 1.0),
            (40000, 1.5),
        ];
        let window = 0.015 * f64::from(RATE);
        let mut s = Stretch::new(RATE, 2);
        let mut read = 0usize;
        let mut last: Option<f64> = None;
        for i in 0..48_000 {
            let tempo = schedule
                .iter()
                .rev()
                .find(|(at, _)| i >= *at)
                .map_or(1.0, |t| t.1);
            s.set_tempo(tempo);
            let mut pull = || match input.get(read) {
                Some(&f) => {
                    read += 1;
                    Pulled::Frame(f)
                }
                None => Pulled::End,
            };
            assert!(s.next(&mut pull).is_some(), "frame {i}");
            let at = read as f64 - s.lag();
            if let Some(last) = last {
                let step = at - last;
                // Forward, by the tempo; back at tempo 1, by where the last
                // sequence was taken too (within the window).
                assert!(
                    step > 0.0 && step <= 2.0 + window,
                    "frame {i}: the position stepped by {step}"
                );
            }
            last = Some(at);
        }
    }

    #[test]
    fn a_dry_stream_plays_its_filler_and_carries_on() {
        let input = sine(440.0, RATE as usize);
        let mut s = Stretch::new(RATE, 2);
        s.set_tempo(2.0);
        let mut read = 0usize;
        let mut dry = 0;
        let mut out = 0;
        while out < 3000 {
            let mut pull = || {
                // Dry for a while after the first 2000 frames.
                if read == 2000 && dry < 500 {
                    dry += 1;
                    return Pulled::Dry(frame(0.25, 0.25));
                }
                read += 1;
                Pulled::Frame(input[read - 1])
            };
            s.next(&mut pull).unwrap();
            out += 1;
        }
        assert_eq!(dry, 500, "each frame asked for while dry is the filler");
        // The fillers aren't in the stream: the position counts what was read.
        let at = read as f64 - s.lag();
        assert!(at <= read as f64 + 1.0);
    }

    #[test]
    fn a_flush_starts_over_from_the_frame_after_it() {
        let input = sine(440.0, RATE as usize);
        let mut s = Stretch::new(RATE, 2);
        s.set_tempo(1.5);
        let mut read = 0usize;
        for _ in 0..2000 {
            let mut pull = || {
                read += 1;
                Pulled::Frame(input[read - 1])
            };
            s.next(&mut pull).unwrap();
        }
        // The flush: the frames after it are counted from it.
        let mut jumped = false;
        let mut since = 0usize;
        while since == 0 {
            let mut pull = || {
                since += 1;
                if std::mem::replace(&mut jumped, true) {
                    Pulled::Frame(frame(0.1, 0.1))
                } else {
                    Pulled::Jump(frame(0.1, 0.1))
                }
            };
            s.next(&mut pull).unwrap();
        }
        let lag = s.lag();
        assert!(
            lag >= 0.0 && lag <= since as f64,
            "{lag} of {since} read since"
        );
    }

    #[test]
    fn tempos_out_of_range_are_clamped() {
        assert_eq!(sanitize_tempo(0.0), MIN_TEMPO);
        assert_eq!(sanitize_tempo(100.0), MAX_TEMPO);
        assert_eq!(sanitize_tempo(f32::NAN), 1.0);
        assert_eq!(sanitize_tempo(1.25), 1.25);
    }
}
