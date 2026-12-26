//! The mixer's limiter: what would go past full scale is turned down
//! rather than clipped.
//!
//! Voices add up: two loud sounds at once, or surround folded down to
//! stereo (`L + C/√2 + Ls/√2` can reach 2.4 times full scale), may go
//! over. Where a frame of a block would, the gain of every channel
//! together comes down to bring it to full scale, in a straight line over
//! the millisecond before it (the block is all there before it's handed
//! to the output, so it looks ahead within it), and rises back over about
//! a tenth of a second afterwards. Sound that stays within full scale
//! passes exactly as it is.
//!
//! An over in the first millisecond of a block, after a block that didn't
//! need any, comes down at once; the mixer's clamp to full scale takes
//! what's left.

use super::mixer::BLOCK;

/// See the [module](self).
#[derive(Debug)]
pub(crate) struct Limiter {
    /// The gain at the end of the last block: 1 when it isn't limiting.
    gain: f32,
    /// How much the gain may fall from one frame to the next: all of it
    /// over a millisecond.
    attack: f32,
    /// The part of the way back to the gain wanted it rises each frame:
    /// a time constant of 100 ms.
    release: f32,
}

impl Limiter {
    /// A limiter for a mix at `rate` frames per second.
    pub(crate) fn new(rate: u32) -> Self {
        let rate = rate.max(1) as f32;
        Self {
            gain: 1.0,
            attack: 1000.0 / rate,
            release: (10.0 / rate).min(1.0),
        }
    }

    /// Bring `block` (interleaved, `channels` a frame, at most [`BLOCK`]
    /// frames) within full scale.
    pub(crate) fn process(&mut self, block: &mut [f32], channels: usize) {
        let channels = channels.max(1);
        let n = (block.len() / channels).min(BLOCK);
        // The gain each frame needs to stay within full scale.
        let mut need = [1.0f32; BLOCK];
        let mut over = false;
        for (i, f) in block.chunks_exact(channels).take(n).enumerate() {
            let peak = f.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            if peak > 1.0 {
                need[i] = 1.0 / peak;
                over = true;
            }
        }
        if !over && self.gain >= 1.0 {
            return;
        }
        // Looking back from each frame that needs it, the gain comes down
        // in a straight line to it.
        let mut env = 1.0f32;
        for x in need[..n].iter_mut().rev() {
            env = (env + self.attack).min(*x);
            *x = env;
        }
        let mut g = self.gain;
        for (f, &want) in block.chunks_exact_mut(channels).zip(&need[..n]) {
            g = if want < g {
                want
            } else {
                // At least a step of an f32 near 1 each frame: close to
                // unity the part of the way back is less than half of one,
                // and the gain would stay where it is.
                let up = (g + (want - g) * self.release)
                    .max(g + f32::EPSILON)
                    .min(want);
                // (Close enough to unity to be at it.)
                if up > 0.9999 && want >= 1.0 { 1.0 } else { up }
            };
            if g < 1.0 {
                for x in f {
                    *x *= g;
                }
            }
        }
        self.gain = g;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    /// A stereo block of `n` frames, each `f(i)` in both channels.
    fn block(n: usize, f: impl Fn(usize) -> f32) -> Vec<f32> {
        (0..n).flat_map(|i| [f(i), f(i)]).collect()
    }

    #[test]
    fn sound_within_full_scale_passes_exactly() {
        let mut l = Limiter::new(RATE);
        let mut b = block(BLOCK, |i| if i % 2 == 0 { 1.0 } else { -0.75 });
        let before = b.clone();
        l.process(&mut b, 2);
        assert_eq!(b, before);
    }

    /// A frame at twice full scale comes out at full scale, the gain
    /// falling to it over the millisecond before it (no step), then
    /// rising back, and exact again once back.
    #[test]
    fn an_over_is_turned_down_smoothly_and_the_gain_comes_back() {
        let mut l = Limiter::new(RATE);
        let mut b = block(BLOCK, |i| if i == 200 { 2.0 } else { 0.5 });
        l.process(&mut b, 2);
        let left: Vec<f32> = b.chunks(2).map(|f| f[0]).collect();
        assert!((left[200] - 1.0).abs() < 1e-6, "{}", left[200]);
        assert!(left.iter().all(|x| *x <= 1.0));
        // Untouched until a millisecond before, then down in a line.
        assert_eq!(left[200 - 49], 0.5);
        for w in left[150..200].windows(2) {
            let step = w[0] - w[1];
            assert!((0.0..=0.5 * 1000.0 / RATE as f32 + 1e-6).contains(&step));
        }
        // After it, back up gradually.
        assert!(left[201] < 0.5 && left[255] > left[201]);
        // A tenth of a second later it is nearly all the way back, and a
        // second later exactly.
        let mut quiet = block(BLOCK, |_| 0.5);
        for _ in 0..(RATE as usize / 10 / BLOCK) {
            quiet = block(BLOCK, |_| 0.5);
            l.process(&mut quiet, 2);
        }
        assert!(quiet[0] > 0.5 * 0.6, "{}", quiet[0]);
        for _ in 0..(RATE as usize / BLOCK) {
            quiet = block(BLOCK, |_| 0.5);
            l.process(&mut quiet, 2);
        }
        assert_eq!(quiet, block(BLOCK, |_| 0.5));
    }

    /// Every channel comes down together, so where a sound stands doesn't
    /// move.
    #[test]
    fn the_channels_are_turned_down_together() {
        let mut l = Limiter::new(RATE);
        let mut b: Vec<f32> = (0..BLOCK).flat_map(|_| [1.5, 0.3, -0.6]).collect();
        l.process(&mut b, 3);
        let last = &b[3 * (BLOCK - 1)..];
        assert!((last[0] - 1.0).abs() < 1e-6);
        assert!((last[1] - 0.2).abs() < 1e-6 && (last[2] + 0.4).abs() < 1e-6);
    }
}
