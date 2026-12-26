//! A stream's channels folded into what the mixer plays: one or two as
//! they are, more down to stereo.
//!
//! Each channel goes to the left, the right or both by where its speaker
//! stands, as ITU-R BS.775 folds 5.1 down: the front left and right as
//! they are, the centre at −3 dB into both, each surround (side or back)
//! at −3 dB into its side, the LFE dropped. A single back centre goes at
//! −6 dB into both (the surround's −3 dB, shared), the inner fronts (`Lc`,
//! `Rc`) and the wides as they are into their side, the height channels
//! as the surrounds. The gains are then scaled so that a side whose
//! channels are all at full scale stays within it: 5.1's left is
//! 0.414 L + 0.293 C + 0.293 Ls.
//!
//! Where each channel stands is the decoder's word where it gives one (a
//! layout it states), the file's (a WAVE file's channel mask), or else
//! the order the codec puts them in: Vorbis's for Vorbis and Opus (the
//! centre between the fronts, the LFE last), WAVE's for everything else
//! ([`ChannelLayout::from_count`]: 3.0, quad, 5.0, 5.1, 6.1, 7.1). Of
//! more than eight channels in no known layout, the first two play as the
//! left and the right.

use oxideav_core::{ChannelLayout, ChannelPosition};

/// −3 dB.
const HALF_POWER: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// The order a codec's decoder gives its channels in when it states no
/// layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Order {
    /// WAVE's: L R C LFE Ls Rs Lb Rb, as many as there are (PCM, FLAC,
    /// AAC as decoded).
    Wave,
    /// Vorbis I's (§4.3.9), which Opus's channel mapping family 1 follows:
    /// L C R, then the surrounds, the LFE last.
    Vorbis,
}

impl Order {
    /// The order `codec`'s decoder gives its channels in.
    #[cfg_attr(
        not(any(feature = "audio", all(feature = "video", not(target_arch = "wasm32")))),
        allow(dead_code)
    )]
    pub(crate) fn of_codec(codec: &str) -> Self {
        match codec {
            "vorbis" | "opus" => Order::Vorbis,
            _ => Order::Wave,
        }
    }

    /// Where `channels` channels stand in this order; `None` for one that
    /// isn't played.
    fn positions(self, channels: usize) -> Vec<Option<ChannelPosition>> {
        use ChannelPosition::*;
        let vorbis: &[ChannelPosition] = match channels {
            3 => &[FrontLeft, FrontCenter, FrontRight],
            4 => &[FrontLeft, FrontRight, BackLeft, BackRight],
            5 => &[FrontLeft, FrontCenter, FrontRight, BackLeft, BackRight],
            6 => &[
                FrontLeft,
                FrontCenter,
                FrontRight,
                BackLeft,
                BackRight,
                LowFrequency,
            ],
            7 => &[
                FrontLeft,
                FrontCenter,
                FrontRight,
                SideLeft,
                SideRight,
                BackCenter,
                LowFrequency,
            ],
            8 => &[
                FrontLeft,
                FrontCenter,
                FrontRight,
                SideLeft,
                SideRight,
                BackLeft,
                BackRight,
                LowFrequency,
            ],
            _ => &[],
        };
        let named = match self {
            Order::Vorbis => vorbis,
            Order::Wave => u16::try_from(channels)
                .map_or(&[][..], |n| ChannelLayout::from_count(n).positions()),
        };
        if named.len() == channels {
            return named.iter().copied().map(Some).collect();
        }
        // No known layout: the first two as left and right.
        (0..channels)
            .map(|c| match c {
                0 => Some(FrontLeft),
                1 => Some(FrontRight),
                _ => None,
            })
            .collect()
    }
}

/// The speakers a WAVE file's channel mask names, bit by bit from the
/// lowest (`WAVEFORMATEXTENSIBLE`'s `dwChannelMask`).
const WAVE_MASK: [ChannelPosition; 18] = {
    use ChannelPosition::*;
    [
        FrontLeft,
        FrontRight,
        FrontCenter,
        LowFrequency,
        BackLeft,
        BackRight,
        FrontLeftOfCenter,
        FrontRightOfCenter,
        BackCenter,
        SideLeft,
        SideRight,
        TopCenter,
        TopFrontLeft,
        TopFrontCenter,
        TopFrontRight,
        TopBackLeft,
        TopBackCenter,
        TopBackRight,
    ]
};

/// A channel's gains into the left and the right, from where its speaker
/// stands (before the scaling that keeps a side within full scale).
fn gains(position: ChannelPosition) -> [f32; 2] {
    use ChannelPosition::*;
    match position {
        FrontLeft | FrontLeftOfCenter | WideLeft => [1.0, 0.0],
        FrontRight | FrontRightOfCenter | WideRight => [0.0, 1.0],
        FrontCenter => [HALF_POWER, HALF_POWER],
        SideLeft | BackLeft | TopFrontLeft | TopSideLeft | TopBackLeft | BottomFrontLeft => {
            [HALF_POWER, 0.0]
        }
        SideRight | BackRight | TopFrontRight | TopSideRight | TopBackRight | BottomFrontRight => {
            [0.0, HALF_POWER]
        }
        BackCenter | TopFrontCenter | TopCenter | TopBackCenter | BottomFrontCenter => [0.5, 0.5],
        LowFrequency | LowFrequency2 => [0.0, 0.0],
        // A speaker this doesn't know of isn't played.
        _ => [0.0, 0.0],
    }
}

/// How a stream's frames of some channels become what plays.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Downmix {
    /// Samples in a frame.
    channels: usize,
    /// Of more than two channels, each one's gains into the left and the
    /// right; empty for one or two, which play as they are.
    gains: Vec<[f32; 2]>,
}

impl Downmix {
    /// For frames of `channels` in `layout` (the decoder's or the file's,
    /// where it gives one with as many channels), else in `order`.
    pub(crate) fn new(channels: usize, layout: Option<ChannelLayout>, order: Order) -> Self {
        let channels = channels.max(1);
        if channels <= 2 {
            return Self {
                channels,
                gains: Vec::new(),
            };
        }
        match layout.map(|l| l.positions()) {
            Some(stated) if stated.len() == channels => {
                let at: Vec<_> = stated.iter().copied().map(Some).collect();
                Self::at(&at)
            }
            _ => Self::at(&order.positions(channels)),
        }
    }

    /// For a WAVE file's frames of `channels`, its channel mask saying
    /// where they stand (the channels past what it names aren't played; a
    /// mask of 0, WAVE's order).
    pub(crate) fn of_wave_mask(channels: usize, mask: u32) -> Self {
        if mask == 0 || channels <= 2 {
            return Self::new(channels, None, Order::Wave);
        }
        let mut named = WAVE_MASK
            .iter()
            .enumerate()
            .filter(|(bit, _)| mask & (1 << bit) != 0)
            .map(|(_, p)| Some(*p));
        let at: Vec<_> = (0..channels).map(|_| named.next().flatten()).collect();
        Self::at(&at)
    }

    /// For frames whose channels stand at `positions` (`None`: not
    /// played).
    fn at(positions: &[Option<ChannelPosition>]) -> Self {
        let channels = positions.len().max(1);
        if channels <= 2 {
            return Self {
                channels,
                gains: Vec::new(),
            };
        }
        let mut each: Vec<[f32; 2]> = positions
            .iter()
            .map(|p| p.map_or([0.0; 2], gains))
            .collect();
        let side = |s: usize| each.iter().map(|g| g[s]).sum::<f32>();
        let most = side(0).max(side(1));
        if most > 1.0 {
            for g in &mut each {
                g[0] /= most;
                g[1] /= most;
            }
        }
        Self {
            channels,
            gains: each,
        }
    }

    /// Samples in a frame of the stream.
    #[cfg_attr(
        not(any(feature = "audio", all(feature = "video", not(target_arch = "wasm32")))),
        allow(dead_code)
    )]
    pub(crate) fn channels(&self) -> usize {
        self.channels
    }

    /// Samples in a frame of what plays: 1 for mono, else 2.
    pub(crate) fn out_channels(&self) -> usize {
        self.channels.min(2)
    }

    /// A frame of the stream, its samples read by `sample` (by channel),
    /// as left and right (mono in both).
    #[inline]
    pub(crate) fn stereo(&self, sample: impl Fn(usize) -> f32) -> [f32; 2] {
        if self.gains.is_empty() {
            let l = sample(0);
            return [l, if self.channels > 1 { sample(1) } else { l }];
        }
        let mut out = [0.0f32; 2];
        for (c, g) in self.gains.iter().enumerate() {
            if *g != [0.0; 2] {
                let s = sample(c);
                out[0] += s * g[0];
                out[1] += s * g[1];
            }
        }
        out
    }

    /// A frame of the stream, its samples read by `sample`, onto `out` as
    /// what plays: one sample for mono, else two.
    #[inline]
    pub(crate) fn fold(&self, sample: impl Fn(usize) -> f32, out: &mut Vec<f32>) {
        let [l, r] = self.stereo(sample);
        out.push(l);
        if self.channels > 1 {
            out.push(r);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: f32 = HALF_POWER;

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
    }

    /// A frame with `v` in channel `c` alone, folded.
    fn alone(mix: &Downmix, c: usize, v: f32) -> [f32; 2] {
        mix.stereo(|i| if i == c { v } else { 0.0 })
    }

    #[test]
    fn one_or_two_channels_play_as_they_are() {
        let mono = Downmix::new(1, None, Order::Wave);
        assert_eq!(mono.out_channels(), 1);
        assert_eq!(mono.stereo(|_| 0.5), [0.5, 0.5]);
        let mut out = Vec::new();
        mono.fold(|_| 0.5, &mut out);
        assert_eq!(out, [0.5]);
        let stereo = Downmix::new(2, Some(ChannelLayout::Stereo), Order::Vorbis);
        assert_eq!(stereo.out_channels(), 2);
        assert_eq!(stereo.stereo(|c| [0.25, -0.5][c]), [0.25, -0.5]);
    }

    /// 5.1 in WAVE's order: L + C/√2 + Ls/√2 on the left, the LFE
    /// dropped, all scaled by 1/(1 + √2) so a full-scale frame stays
    /// within it.
    #[test]
    fn five_one_folds_down_as_bs775_has_it() {
        let mix = Downmix::new(6, None, Order::Wave);
        assert_eq!((mix.channels(), mix.out_channels()), (6, 2));
        let k = 1.0 / (1.0 + 2.0 * H);
        assert!(close(alone(&mix, 0, 1.0), [k, 0.0]), "L");
        assert!(close(alone(&mix, 1, 1.0), [0.0, k]), "R");
        assert!(close(alone(&mix, 2, 1.0), [H * k, H * k]), "C");
        assert!(close(alone(&mix, 3, 1.0), [0.0, 0.0]), "LFE");
        assert!(close(alone(&mix, 4, 1.0), [H * k, 0.0]), "Ls");
        assert!(close(alone(&mix, 5, 1.0), [0.0, H * k]), "Rs");
        // Everything at full scale: full scale, no more.
        assert!(close(mix.stereo(|_| 1.0), [1.0, 1.0]));
        assert!(close(mix.stereo(|_| -1.0), [-1.0, -1.0]));
    }

    #[test]
    fn seven_one_and_the_smaller_layouts_fold_down_too() {
        // 7.1: the back pair as the side one, the left side scaled by
        // 1 + 2√2.
        let mix = Downmix::new(8, None, Order::Wave);
        let k = 1.0 / (1.0 + 3.0 * H);
        assert!(close(alone(&mix, 6, 1.0), [H * k, 0.0]), "Lb");
        assert!(close(alone(&mix, 7, 1.0), [0.0, H * k]), "Rb");
        assert!(close(mix.stereo(|_| 1.0), [1.0, 1.0]));
        // 3.0 (L R C) and quad (L R Ls Rs), WAVE's defaults.
        let three = Downmix::new(3, None, Order::Wave);
        let k = 1.0 / (1.0 + H);
        assert!(close(alone(&three, 0, 1.0), [k, 0.0]));
        assert!(close(alone(&three, 2, 1.0), [H * k, H * k]));
        let quad = Downmix::new(4, None, Order::Wave);
        assert!(close(alone(&quad, 2, 1.0), [H * k, 0.0]));
        assert!(close(alone(&quad, 3, 1.0), [0.0, H * k]));
        // 2.1: the LFE dropped, the rest as it is.
        let two_one = Downmix::new(3, Some(ChannelLayout::Stereo21), Order::Wave);
        assert!(close(
            two_one.stereo(|c| [0.25, -0.5, 0.9][c]),
            [0.25, -0.5]
        ));
    }

    /// A layout the decoder states wins over the order's; one that
    /// doesn't have the frame's channels doesn't.
    #[test]
    fn a_stated_layout_says_where_the_channels_are() {
        // 4.0: L R C Cs, the back centre at -6 dB into both.
        let mix = Downmix::new(4, Some(ChannelLayout::Surround40), Order::Wave);
        let k = 1.0 / (1.0 + H + 0.5);
        assert!(close(alone(&mix, 2, 1.0), [H * k, H * k]), "C");
        assert!(close(alone(&mix, 3, 1.0), [0.5 * k, 0.5 * k]), "Cs");
        let wrong = Downmix::new(4, Some(ChannelLayout::Surround51), Order::Wave);
        assert_eq!(wrong, Downmix::new(4, None, Order::Wave));
    }

    #[test]
    fn vorbis_and_opus_put_the_centre_between_the_fronts() {
        assert_eq!(Order::of_codec("vorbis"), Order::Vorbis);
        assert_eq!(Order::of_codec("opus"), Order::Vorbis);
        assert_eq!(Order::of_codec("flac"), Order::Wave);
        // 5.1 as Vorbis has it: L C R Ls Rs LFE.
        let mix = Downmix::new(6, None, Order::Vorbis);
        let k = 1.0 / (1.0 + 2.0 * H);
        assert!(close(alone(&mix, 1, 1.0), [H * k, H * k]), "C");
        assert!(close(alone(&mix, 2, 1.0), [0.0, k]), "R");
        assert!(close(alone(&mix, 5, 1.0), [0.0, 0.0]), "LFE");
        // 3.0: L C R.
        let three = Downmix::new(3, None, Order::Vorbis);
        assert!(close(alone(&three, 2, 1.0), [0.0, 1.0 / (1.0 + H)]));
    }

    #[test]
    fn a_wave_mask_names_the_speakers() {
        // 5.1 with back surrounds (0x3F), and 5.1 with side ones (0x60F).
        for mask in [0x3F, 0x60F] {
            let mix = Downmix::of_wave_mask(6, mask);
            assert_eq!(mix, Downmix::new(6, None, Order::Wave), "{mask:#x}");
        }
        // L R and a back centre (0x103).
        let mix = Downmix::of_wave_mask(3, 0x103);
        let k = 1.0 / 1.5;
        assert!(close(alone(&mix, 2, 1.0), [0.5 * k, 0.5 * k]));
        // A mask naming fewer speakers than there are channels: the rest
        // aren't played.
        let mix = Downmix::of_wave_mask(4, 0x7);
        assert!(close(alone(&mix, 3, 1.0), [0.0, 0.0]));
        assert!(close(alone(&mix, 2, 1.0), [H / (1.0 + H), H / (1.0 + H)]));
        // No mask: WAVE's order.
        assert_eq!(
            Downmix::of_wave_mask(6, 0),
            Downmix::new(6, None, Order::Wave)
        );
    }

    #[test]
    fn of_many_channels_in_no_layout_the_first_two_play() {
        let mix = Downmix::new(10, None, Order::Wave);
        assert_eq!(mix.out_channels(), 2);
        assert!(close(mix.stereo(|c| c as f32 / 10.0 + 0.1), [0.1, 0.2]));
        let named = Downmix::new(10, Some(ChannelLayout::Surround514), Order::Wave);
        assert!(close(alone(&named, 3, 1.0), [0.0, 0.0]), "LFE");
        assert!(alone(&named, 6, 1.0)[0] > 0.0, "a height channel plays");
    }
}
