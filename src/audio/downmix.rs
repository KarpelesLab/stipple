//! Where a stream's channels stand, and how they reach the speakers an
//! output has.
//!
//! A stream keeps up to eight channels as they are ([`Downmix`]), each
//! named by where its speaker stands ([`Speakers`]). The mixer plays them
//! on the output's own channels where it has them (a 5.1 receiver plays
//! 5.1 as it is) and folds the rest into those it has ([`Route`]): a
//! missing centre at −3 dB into the front left and right, a missing side
//! pair into the back pair (or the other way round) as it is, and where
//! there's neither each surround at −3 dB into its front side, the LFE
//! dropped. That is ITU-R BS.775's fold-down of 5.1 to stereo, `L + C/√2
//! + Ls/√2` on the left, and what the Web Audio specification's
//! "speakers" down-mix and ffmpeg's resampler (for float output) do. It
//! isn't scaled down so a full-scale frame can't clip: front-only sound
//! plays as loud as a stereo source's, and the mixer's limiter takes the
//! rare frame that would go over (see `docs/audio.md`).
//!
//! A single back centre goes at −3 dB into a back or side pair, else at
//! −6 dB into the fronts (the surround's −3 dB, shared); the inner fronts
//! (`Lc`, `Rc`) and the wides into their front side as they are; the
//! height channels as the surrounds, at −3 dB into the ear-level speaker
//! below them; a second LFE into the LFE.
//!
//! Where each channel stands is the decoder's word where it gives one (a
//! layout it states), the file's (a WAVE file's channel mask), or else
//! the order the codec puts them in: Vorbis's for Vorbis and Opus (the
//! centre between the fronts, the LFE last), WAVE's for everything else
//! ([`ChannelLayout::from_count`]: 3.0, quad, 5.0, 5.1, 6.1, 7.1). A
//! stream of more than eight channels is folded into 7.1 as it's decoded;
//! of more than eight in no known layout, the first two play as the left
//! and the right.

use oxideav_core::{ChannelLayout, ChannelPosition};
use std::fmt;

/// −3 dB.
const HALF_POWER: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// The most channels a stream keeps, and an output plays.
pub(crate) const MAX_CHANNELS: usize = 8;

/// One frame of a voice: its channels' samples, the rest zero.
pub(crate) type Frame = [f32; MAX_CHANNELS];

/// Where each channel of a frame stands, one to eight of them; `None` for
/// a channel nobody knows the place of (it isn't played).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Speakers {
    len: u8,
    at: [Option<ChannelPosition>; MAX_CHANNELS],
}

impl fmt::Debug for Speakers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(
                self.positions()
                    .iter()
                    .map(|p| p.map_or("?", |p| p.label())),
            )
            .finish()
    }
}

impl Speakers {
    /// Front left and right.
    pub(crate) const STEREO: Speakers = Speakers {
        len: 2,
        at: [
            Some(ChannelPosition::FrontLeft),
            Some(ChannelPosition::FrontRight),
            None,
            None,
            None,
            None,
            None,
            None,
        ],
    };

    /// 7.1 (L R C LFE Ls Rs Lb Rb): what a stream of more channels is
    /// folded into.
    const BED: Speakers = {
        use ChannelPosition::*;
        Speakers {
            len: 8,
            at: [
                Some(FrontLeft),
                Some(FrontRight),
                Some(FrontCenter),
                Some(LowFrequency),
                Some(SideLeft),
                Some(SideRight),
                Some(BackLeft),
                Some(BackRight),
            ],
        }
    };

    /// Channels at `at`, in order; `None` for none or more than eight.
    pub(crate) fn new(at: &[Option<ChannelPosition>]) -> Option<Speakers> {
        if at.is_empty() || at.len() > MAX_CHANNELS {
            return None;
        }
        let mut s = Speakers {
            len: at.len() as u8,
            at: [None; MAX_CHANNELS],
        };
        s.at[..at.len()].copy_from_slice(at);
        Some(s)
    }

    /// `channels` channels as a channel mask names them, bit by bit from
    /// the lowest: WAVE's `dwChannelMask` (`WAVEFORMATEXTENSIBLE`, a WAVE
    /// file's or a Windows mix format's) and AAudio's channel masks, which
    /// share their first eighteen bits. Channels past what it names stand
    /// nowhere known. `None` for more than eight channels.
    pub(crate) fn of_mask(channels: usize, mask: u32) -> Option<Speakers> {
        let mut named = MASK
            .iter()
            .enumerate()
            .filter(|(bit, _)| mask & (1 << bit) != 0)
            .map(|(_, p)| Some(*p));
        let at: Vec<_> = (0..channels).map(|_| named.next().flatten()).collect();
        Self::new(&at)
    }

    /// The channel mask that names these channels, in its order; `None`
    /// where one isn't named by any bit or the bits aren't in order (a
    /// mask can't say that).
    #[cfg_attr(not(any(test, target_os = "windows")), allow(dead_code))]
    pub(crate) fn mask(&self) -> Option<u32> {
        let mut mask = 0u32;
        let mut last = None;
        for p in self.positions() {
            let bit = MASK.iter().position(|m| Some(*m) == *p)?;
            if last.is_some_and(|l| bit <= l) {
                return None;
            }
            last = Some(bit);
            mask |= 1 << bit;
        }
        Some(mask)
    }

    /// Channels in a frame.
    pub(crate) fn len(&self) -> usize {
        usize::from(self.len)
    }

    /// Where each channel stands.
    pub(crate) fn positions(&self) -> &[Option<ChannelPosition>] {
        &self.at[..self.len()]
    }

    /// The channel at `p`.
    pub(crate) fn find(&self, p: ChannelPosition) -> Option<usize> {
        self.positions().iter().position(|q| *q == Some(p))
    }

    /// The front left and right channels, which an output needs (stereo
    /// and mono sounds play there).
    pub(crate) fn fronts(&self) -> Option<(usize, usize)> {
        Some((
            self.find(ChannelPosition::FrontLeft)?,
            self.find(ChannelPosition::FrontRight)?,
        ))
    }

    /// These as an output's speakers: what a device says it has, kept if
    /// it has a front left and right and more than they; stereo otherwise.
    pub(crate) fn output(self) -> Speakers {
        if self.len() > 2 && self.fronts().is_some() {
            self
        } else {
            Self::STEREO
        }
    }
}

/// The speakers a channel mask names, bit by bit from the lowest: WAVE's
/// eighteen, then AAudio's (`AAUDIO_CHANNEL_TOP_SIDE_LEFT` and on).
const MASK: [ChannelPosition; 26] = {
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
        TopSideLeft,
        TopSideRight,
        BottomFrontLeft,
        BottomFrontCenter,
        BottomFrontRight,
        LowFrequency2,
        WideLeft,
        WideRight,
    ]
};

/// Where a channel at `p` goes among `to`'s channels, and at what gain:
/// at most two of them (see the [module](self)).
fn reach(p: ChannelPosition, to: &Speakers) -> [Option<(usize, f32)>; 2] {
    use ChannelPosition::*;
    if let Some(i) = to.find(p) {
        return [Some((i, 1.0)), None];
    }
    let one = |q: ChannelPosition, g: f32| to.find(q).map(|i| [Some((i, g)), None]);
    let pair = |a: ChannelPosition, b: ChannelPosition, g: f32| match (to.find(a), to.find(b)) {
        (Some(i), Some(j)) => Some([Some((i, g)), Some((j, g))]),
        _ => None,
    };
    let reached = match p {
        FrontCenter => pair(FrontLeft, FrontRight, HALF_POWER),
        FrontLeftOfCenter | WideLeft => one(FrontLeft, 1.0),
        FrontRightOfCenter | WideRight => one(FrontRight, 1.0),
        SideLeft => one(BackLeft, 1.0).or_else(|| one(FrontLeft, HALF_POWER)),
        SideRight => one(BackRight, 1.0).or_else(|| one(FrontRight, HALF_POWER)),
        BackLeft => one(SideLeft, 1.0).or_else(|| one(FrontLeft, HALF_POWER)),
        BackRight => one(SideRight, 1.0).or_else(|| one(FrontRight, HALF_POWER)),
        BackCenter => pair(BackLeft, BackRight, HALF_POWER)
            .or_else(|| pair(SideLeft, SideRight, HALF_POWER))
            .or_else(|| pair(FrontLeft, FrontRight, 0.5)),
        TopFrontLeft | BottomFrontLeft => one(FrontLeft, HALF_POWER),
        TopFrontRight | BottomFrontRight => one(FrontRight, HALF_POWER),
        TopSideLeft => one(SideLeft, HALF_POWER)
            .or_else(|| one(BackLeft, HALF_POWER))
            .or_else(|| one(FrontLeft, HALF_POWER)),
        TopSideRight => one(SideRight, HALF_POWER)
            .or_else(|| one(BackRight, HALF_POWER))
            .or_else(|| one(FrontRight, HALF_POWER)),
        TopBackLeft => one(BackLeft, HALF_POWER)
            .or_else(|| one(SideLeft, HALF_POWER))
            .or_else(|| one(FrontLeft, HALF_POWER)),
        TopBackRight => one(BackRight, HALF_POWER)
            .or_else(|| one(SideRight, HALF_POWER))
            .or_else(|| one(FrontRight, HALF_POWER)),
        TopFrontCenter | BottomFrontCenter => {
            one(FrontCenter, HALF_POWER).or_else(|| pair(FrontLeft, FrontRight, 0.5))
        }
        TopCenter | TopBackCenter => pair(FrontLeft, FrontRight, 0.5),
        LowFrequency2 => one(LowFrequency, 1.0),
        // The LFE where there's none, and a speaker this doesn't know of,
        // aren't played.
        _ => None,
    };
    reached.unwrap_or([None, None])
}

/// How a frame's channels reach another layout's: each tap a channel's
/// sample into one of the other's, at a gain.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Route {
    /// (from, to, gain).
    taps: Vec<(u8, u8, f32)>,
}

impl Route {
    /// From channels at `from` to `to`'s.
    pub(crate) fn new(from: &[Option<ChannelPosition>], to: &Speakers) -> Route {
        let mut taps = Vec::new();
        for (c, p) in from.iter().enumerate().take(usize::from(u8::MAX)) {
            let Some(p) = p else { continue };
            for (o, g) in reach(*p, to).into_iter().flatten() {
                taps.push((c as u8, o as u8, g));
            }
        }
        Route { taps }
    }

    /// Add a frame whose samples `sample` reads (by channel) into `out`.
    #[inline]
    pub(crate) fn add(&self, sample: impl Fn(usize) -> f32, out: &mut [f32]) {
        for &(from, to, g) in &self.taps {
            out[usize::from(to)] += sample(usize::from(from)) * g;
        }
    }

    /// The gain from channel `from` into channel `to` (for tests).
    #[cfg(test)]
    pub(crate) fn gain(&self, from: usize, to: usize) -> f32 {
        self.taps
            .iter()
            .filter(|t| usize::from(t.0) == from && usize::from(t.1) == to)
            .map(|t| t.2)
            .sum()
    }
}

/// The channels a voice plays a stream of channels at `from` in, on an
/// output of `output`'s speakers: stereo for one or two (mono in both)
/// and on a stereo output, where the stream is folded down as it's read;
/// else the stream's own (stereo for more than eight).
pub(crate) fn voice_speakers(from: &[Option<ChannelPosition>], output: &Speakers) -> Speakers {
    if from.len() <= 2 || output.len() <= 2 {
        return Speakers::STEREO;
    }
    Speakers::new(from).unwrap_or(Speakers::STEREO)
}

/// How a stream's frames become a voice's (see [`voice_speakers`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Fit {
    /// As they are, this many channels.
    Same(usize),
    /// One channel, played in both fronts (these channels).
    Mono(usize, usize),
    Route(Route),
}

impl Fit {
    /// For frames of channels at `from`, into `to`'s.
    pub(crate) fn new(from: &[Option<ChannelPosition>], to: &Speakers) -> Fit {
        if from.len() == 1 {
            let (l, r) = to.fronts().unwrap_or((0, 1.min(to.len() - 1)));
            return Fit::Mono(l, r);
        }
        if Speakers::new(from).is_some_and(|f| f == *to) {
            return Fit::Same(from.len());
        }
        Fit::Route(Route::new(from, to))
    }

    /// A frame of the stream's, its samples read by `sample` (by
    /// channel), as the voice's.
    #[inline]
    pub(crate) fn frame(&self, sample: impl Fn(usize) -> f32) -> Frame {
        let mut f = [0.0; MAX_CHANNELS];
        match self {
            Fit::Same(n) => {
                for (c, x) in f[..*n].iter_mut().enumerate() {
                    *x = sample(c);
                }
            }
            Fit::Mono(l, r) => {
                let x = sample(0);
                f[*l] = x;
                f[*r] = x;
            }
            Fit::Route(route) => route.add(sample, &mut f),
        }
        f
    }
}

/// `samples` (interleaved frames of `from`'s channels) as stereo where
/// they are more than two; one or two channels as they are.
pub(crate) fn fold_to_stereo(from: &Speakers, samples: Vec<f32>) -> Vec<f32> {
    let n = from.len();
    if n <= 2 {
        return samples;
    }
    let route = Route::new(from.positions(), &Speakers::STEREO);
    let mut out = Vec::with_capacity(samples.len() / n * 2);
    for f in samples.chunks_exact(n) {
        let mut lr = [0.0f32; 2];
        route.add(|c| f[c], &mut lr);
        out.extend_from_slice(&lr);
    }
    out
}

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
    pub(crate) fn positions(self, channels: usize) -> Vec<Option<ChannelPosition>> {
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
            Order::Vorbis if channels > 2 => vorbis,
            _ => u16::try_from(channels)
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

/// What a stream's frames of some channels become as they're decoded: up
/// to eight as they are, where they stand; more folded into 7.1 (or, in
/// no known layout, their first two kept as stereo).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Downmix {
    /// Samples in a frame of the stream.
    channels: usize,
    /// The channels that come out, where they stand.
    out: Speakers,
    /// How the stream's channels make them; `None`: as they are.
    route: Option<Route>,
}

impl Downmix {
    /// For frames of `channels` in `layout` (the decoder's or the file's,
    /// where it gives one with as many channels), else in `order`.
    pub(crate) fn new(channels: usize, layout: Option<ChannelLayout>, order: Order) -> Self {
        let channels = channels.max(1);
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
        let mut named = MASK[..18]
            .iter()
            .enumerate()
            .filter(|(bit, _)| mask & (1 << bit) != 0)
            .map(|(_, p)| Some(*p));
        let at: Vec<_> = (0..channels).map(|_| named.next().flatten()).collect();
        Self::at(&at)
    }

    /// For frames whose channels stand at `positions` (`None`: not
    /// played): a decoder's that says where they are its own way.
    pub(crate) fn at(positions: &[Option<ChannelPosition>]) -> Self {
        let channels = positions.len().max(1);
        if let Some(out) = Speakers::new(positions) {
            return Self {
                channels,
                out,
                route: None,
            };
        }
        // More than eight: into 7.1, or the first two where nothing else
        // is known.
        let out = if positions[2..].iter().all(Option::is_none) {
            Speakers::STEREO
        } else {
            Speakers::BED
        };
        Self {
            channels,
            out,
            route: Some(Route::new(positions, &out)),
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

    /// Samples in a frame of what comes out: one to eight.
    pub(crate) fn out_channels(&self) -> usize {
        self.out.len()
    }

    /// Where the channels that come out stand.
    pub(crate) fn speakers(&self) -> Speakers {
        self.out
    }

    /// A frame of the stream, its samples read by `sample` (by channel),
    /// onto `out` as what comes out.
    #[inline]
    pub(crate) fn fold(&self, sample: impl Fn(usize) -> f32, out: &mut Vec<f32>) {
        match &self.route {
            None => out.extend((0..self.channels).map(sample)),
            Some(route) => {
                let mut f: Frame = [0.0; MAX_CHANNELS];
                route.add(sample, &mut f);
                out.extend_from_slice(&f[..self.out.len()]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ChannelPosition::*;

    const H: f32 = HALF_POWER;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-6
    }

    /// Where a frame with `v` in channel `c` alone of `from` lands in
    /// `to`.
    fn alone(from: &[Option<ChannelPosition>], to: &Speakers, c: usize) -> Vec<f32> {
        let mut out = vec![0.0; to.len()];
        Route::new(from, to).add(|i| if i == c { 1.0 } else { 0.0 }, &mut out);
        out
    }

    fn wave(n: usize) -> Vec<Option<ChannelPosition>> {
        Order::Wave.positions(n)
    }

    fn speakers(n: usize) -> Speakers {
        Speakers::new(&wave(n)).unwrap()
    }

    #[test]
    fn one_to_eight_channels_come_out_as_they_are() {
        let mono = Downmix::new(1, None, Order::Wave);
        assert_eq!(mono.out_channels(), 1);
        let mut out = Vec::new();
        mono.fold(|_| 0.5, &mut out);
        assert_eq!(out, [0.5]);
        let stereo = Downmix::new(2, Some(ChannelLayout::Stereo), Order::Vorbis);
        assert_eq!(stereo.speakers(), Speakers::STEREO);
        let six = Downmix::new(6, None, Order::Wave);
        assert_eq!((six.channels(), six.out_channels()), (6, 6));
        assert_eq!(six.speakers(), speakers(6));
        let mut out = Vec::new();
        six.fold(|c| c as f32, &mut out);
        assert_eq!(out, [0.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
        // Vorbis's 5.1: the centre second, the LFE last.
        let vorbis = Downmix::new(6, None, Order::Vorbis).speakers();
        assert_eq!(vorbis.find(FrontCenter), Some(1));
        assert_eq!(vorbis.find(LowFrequency), Some(5));
    }

    /// 5.1 into stereo as BS.775 has it, not scaled down: L + C/√2 +
    /// Ls/√2 on the left, the LFE dropped.
    #[test]
    fn five_one_folds_down_to_stereo_as_bs775_has_it() {
        let to = Speakers::STEREO;
        let from = wave(6);
        assert_eq!(alone(&from, &to, 0), [1.0, 0.0], "L");
        assert_eq!(alone(&from, &to, 1), [0.0, 1.0], "R");
        assert_eq!(alone(&from, &to, 2), [H, H], "C");
        assert_eq!(alone(&from, &to, 3), [0.0, 0.0], "LFE");
        assert_eq!(alone(&from, &to, 4), [H, 0.0], "Ls");
        assert_eq!(alone(&from, &to, 5), [0.0, H], "Rs");
        let folded = fold_to_stereo(&speakers(6), vec![0.1, 0.2, 0.3, 0.9, 0.5, 0.6]);
        assert!(close(folded[0], 0.1 + H * 0.3 + H * 0.5));
        assert!(close(folded[1], 0.2 + H * 0.3 + H * 0.6));
        // 7.1: the backs too, at -3 dB into their side.
        let from = wave(8);
        assert_eq!(alone(&from, &to, 6), [H, 0.0], "Lb");
        assert_eq!(alone(&from, &to, 7), [0.0, H], "Rb");
        // 3.0 and quad, WAVE's defaults; 2.1 drops its LFE.
        assert_eq!(alone(&wave(3), &to, 2), [H, H]);
        assert_eq!(alone(&wave(4), &to, 3), [0.0, H]);
        let two_one = Downmix::new(3, Some(ChannelLayout::Stereo21), Order::Wave).speakers();
        assert_eq!(alone(two_one.positions(), &to, 2), [0.0, 0.0]);
    }

    /// On an output with more speakers, each channel plays on its own;
    /// one the output lacks goes to the nearest it has.
    #[test]
    fn surround_plays_on_the_outputs_own_channels() {
        let five_one = speakers(6);
        let route = Route::new(&wave(6), &five_one);
        for c in 0..6 {
            for o in 0..6 {
                let want = if c == o { 1.0 } else { 0.0 };
                assert_eq!(route.gain(c, o), want, "{c} into {o}");
            }
        }
        // 7.1 on 5.1 (with side surrounds): the backs join the sides.
        let route = Route::new(&wave(8), &five_one);
        assert_eq!(route.gain(6, 4), 1.0, "Lb into Ls");
        assert_eq!(route.gain(7, 5), 1.0, "Rb into Rs");
        // 5.1 with back surrounds on a 5.1 with side ones, and back.
        let back = Speakers::of_mask(6, 0x3F).unwrap();
        assert_eq!(back.find(BackLeft), Some(4));
        let route = Route::new(back.positions(), &five_one);
        assert_eq!(route.gain(4, 4), 1.0);
        let route = Route::new(five_one.positions(), &back);
        assert_eq!(route.gain(5, 5), 1.0);
        // 5.1 on quad: the centre into the fronts, the LFE dropped.
        let quad = speakers(4);
        let route = Route::new(&wave(6), &quad);
        assert_eq!((route.gain(2, 0), route.gain(2, 1)), (H, H));
        assert!((0..4).all(|o| route.gain(3, o) == 0.0));
        // 6.1's back centre on 7.1: into the back pair at -3 dB.
        let route = Route::new(&wave(7), &speakers(8));
        assert_eq!((route.gain(4, 6), route.gain(4, 7)), (H, H));
    }

    /// A layout the decoder states wins over the order's; one that
    /// doesn't have the frame's channels doesn't.
    #[test]
    fn a_stated_layout_says_where_the_channels_are() {
        // 4.0: L R C Cs, the back centre at -6 dB into both on stereo.
        let mix = Downmix::new(4, Some(ChannelLayout::Surround40), Order::Wave);
        assert_eq!(
            alone(mix.speakers().positions(), &Speakers::STEREO, 3),
            [0.5, 0.5]
        );
        let wrong = Downmix::new(4, Some(ChannelLayout::Surround51), Order::Wave);
        assert_eq!(wrong, Downmix::new(4, None, Order::Wave));
    }

    #[test]
    fn vorbis_and_opus_put_the_centre_between_the_fronts() {
        assert_eq!(Order::of_codec("vorbis"), Order::Vorbis);
        assert_eq!(Order::of_codec("opus"), Order::Vorbis);
        assert_eq!(Order::of_codec("flac"), Order::Wave);
        let to = Speakers::STEREO;
        let from = Order::Vorbis.positions(6);
        assert_eq!(alone(&from, &to, 1), [H, H], "C");
        assert_eq!(alone(&from, &to, 2), [0.0, 1.0], "R");
        assert_eq!(alone(&from, &to, 5), [0.0, 0.0], "LFE");
        assert_eq!(Order::Vorbis.positions(2), wave(2));
    }

    #[test]
    fn a_mask_names_the_speakers() {
        // 5.1 with back surrounds (0x3F), and with side ones (0x60F).
        let back = Speakers::of_mask(6, 0x3F).unwrap();
        let side = Speakers::of_mask(6, 0x60F).unwrap();
        assert_eq!(side, speakers(6));
        assert_eq!(back.find(BackRight), Some(5));
        assert_eq!((back.mask(), side.mask()), (Some(0x3F), Some(0x60F)));
        // AAudio's bits past WAVE's: the wides.
        let wide = Speakers::of_mask(4, 0x0300_0003).unwrap();
        assert_eq!(wide.find(WideRight), Some(3));
        // A mask naming fewer speakers than there are channels.
        let short = Speakers::of_mask(4, 0x7).unwrap();
        assert_eq!(short.positions()[3], None);
        assert_eq!(short.mask(), None);
        assert_eq!(Speakers::of_mask(9, 0x63F), None);
        // A WAVE file's: L R and a back centre (0x103).
        let mix = Downmix::of_wave_mask(3, 0x103);
        assert_eq!(mix.speakers().find(BackCenter), Some(2));
        assert_eq!(
            Downmix::of_wave_mask(6, 0),
            Downmix::new(6, None, Order::Wave)
        );
    }

    #[test]
    fn an_output_needs_its_fronts_and_more_than_two() {
        assert_eq!(speakers(6).output(), speakers(6));
        assert_eq!(speakers(2).output(), Speakers::STEREO);
        let no_fronts = Speakers::new(&[Some(FrontCenter), Some(SideLeft), Some(SideRight)]);
        assert_eq!(no_fronts.unwrap().output(), Speakers::STEREO);
        assert_eq!(Speakers::new(&[None; 9]), None);
    }

    #[test]
    fn more_than_eight_channels_fold_into_seven_one() {
        let mix = Downmix::new(10, Some(ChannelLayout::Surround514), Order::Wave);
        assert_eq!(mix.out_channels(), 8);
        let mut out = Vec::new();
        // The top front left alone: at -3 dB into the front left.
        mix.fold(|c| if c == 6 { 1.0 } else { 0.0 }, &mut out);
        assert!(close(out[0], H) && out[1..].iter().all(|&x| x == 0.0));
        // In no known layout, the first two.
        let mix = Downmix::new(10, None, Order::Wave);
        assert_eq!(mix.speakers(), Speakers::STEREO);
        let mut out = Vec::new();
        mix.fold(|c| c as f32 / 10.0 + 0.1, &mut out);
        assert!(close(out[0], 0.1) && close(out[1], 0.2));
    }
}
