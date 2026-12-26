//! Where the channels of AC-3 and E-AC-3 frames stand, which oxideav-ac3's
//! decoder doesn't say (its frames carry their samples, not their
//! channels): read from the headers of the syncframes it's sent.
//!
//! Decoded as Stipple has it (no channel count asked for: every channel of
//! the first program, its dependent substreams' too), a frame's channels
//! are either
//!
//! - the independent substream's alone (an AC-3 frame's, or E-AC-3's
//!   without dependent substreams, or with ones that only replace its
//!   channels), in WAVE's order: oxideav-ac3 puts L C R as L R C, and the
//!   LFE after the centre in 3/0 and 3/2 (5.1 is L R C LFE Ls Rs), last in
//!   the others; or
//! - where dependent substreams add channels at places the program hasn't
//!   (7.1 as 5.1 and a back pair), the independent substream's in the
//!   bitstream's order (ATSC A/52, Table 5.8: L C R Ls Rs, the LFE last),
//!   then the added ones, in the order the dependent substreams' channel
//!   maps list them (Table E2.5), or their own `acmod`'s order without one.
//!
//! The frame's channel count tells which; a count that's neither is taken
//! in WAVE's order ([`Order::Wave`]). Ls and Rs are the side pair (as 5.1
//! is in oxideav-core and ffmpeg), the rear surrounds (Lrs, Rrs) the back
//! pair, Cs the back centre, the vertical heights the top fronts and the
//! top surrounds (Lts, Rts) the top sides.

use super::downmix::{Downmix, Order};
use oxideav_core::{AudioFrame, ChannelPosition, SampleFormat};

/// The highest `bsid` the decoder takes as AC-3's syntax; E-AC-3's is 11
/// to 16.
const MAX_AC3_BSID: u8 = 10;

/// A channel's place, as A/52's Table E2.5 names it: the bit of the
/// channel map (0 the highest), and which of a pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Place {
    bit: u8,
    second: bool,
}

const fn place(bit: u8) -> Place {
    Place { bit, second: false }
}

const L: Place = place(0);
const C: Place = place(1);
const R: Place = place(2);
const LS: Place = place(3);
const RS: Place = place(4);
/// The surround of 2/1 and 3/1, which a channel map calls Cs.
const CS: Place = place(7);
const LFE: Place = place(15);

/// The bits of a channel map that name a pair.
const PAIRS: [u8; 6] = [5, 6, 9, 10, 11, 13];

impl Place {
    fn position(self) -> ChannelPosition {
        use ChannelPosition::*;
        let pair = |l, r| if self.second { r } else { l };
        match self.bit {
            0 => FrontLeft,
            1 => FrontCenter,
            2 => FrontRight,
            3 => SideLeft,
            4 => SideRight,
            5 => pair(FrontLeftOfCenter, FrontRightOfCenter),
            6 => pair(BackLeft, BackRight),
            7 => BackCenter,
            8 => TopCenter,
            // Surround direct: the side pair, as Core Audio's labels are
            // read.
            9 => pair(SideLeft, SideRight),
            10 => pair(WideLeft, WideRight),
            11 => pair(TopFrontLeft, TopFrontRight),
            12 => TopFrontCenter,
            13 => pair(TopSideLeft, TopSideRight),
            14 => LowFrequency2,
            _ => LowFrequency,
        }
    }
}

/// The channels of an `acmod` (and an LFE), in the bitstream's order.
fn coded(acmod: u8, lfe: bool) -> Vec<Place> {
    let mut at = match acmod {
        // 1+1, two programs of one channel, played as a pair.
        0 | 2 => vec![L, R],
        1 => vec![C],
        3 => vec![L, C, R],
        4 => vec![L, R, CS],
        5 => vec![L, C, R, CS],
        6 => vec![L, R, LS, RS],
        _ => vec![L, C, R, LS, RS],
    };
    if lfe {
        at.push(LFE);
    }
    at
}

/// The channels of an `acmod` (and an LFE) as the decoder gives an
/// independent substream's alone: in WAVE's order.
fn wave(acmod: u8, lfe: bool) -> Vec<Place> {
    let mut at = coded(acmod, false);
    if matches!(acmod, 3 | 5 | 7) {
        at.swap(1, 2);
    }
    if lfe {
        // After the centre in 3/0 and 3/2, last in the others.
        let after = if matches!(acmod, 3 | 7) { 3 } else { at.len() };
        at.insert(after, LFE);
    }
    at
}

/// The places a dependent substream's channel map names, in its order;
/// `None` unless that's `channels` of them.
fn mapped(chanmap: u16, channels: usize) -> Option<Vec<Place>> {
    let mut at = Vec::new();
    for bit in 0..16u8 {
        if chanmap & (0x8000 >> bit) == 0 {
            continue;
        }
        at.push(place(bit));
        if PAIRS.contains(&bit) {
            at.push(Place { bit, second: true });
        }
    }
    (at.len() == channels).then_some(at)
}

/// A syncframe's header, as far as this needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Header {
    /// E-AC-3's syntax.
    enhanced: bool,
    /// Of an independent substream (an AC-3 frame's is), and which.
    independent: bool,
    substream: u8,
    acmod: u8,
    lfe: bool,
    /// A dependent substream's channel map, where it has one.
    chanmap: Option<u16>,
    /// Its bytes (E-AC-3's; 0 for AC-3, whose program is its one frame).
    len: usize,
}

impl Header {
    fn channels(&self) -> usize {
        coded(self.acmod, false).len() + usize::from(self.lfe)
    }
}

/// Bits read from the top of each byte.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn u(&mut self, n: usize) -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..n {
            let byte = *self.data.get(self.at / 8)?;
            v = v << 1 | u32::from(byte >> (7 - self.at % 8) & 1);
            self.at += 1;
        }
        Some(v)
    }
}

/// The header of the syncframe `data` starts with (ATSC A/52, 5.3.2 and
/// E.1.2.2: as far as `lfeon`, and a dependent substream's `chanmap`).
fn header(data: &[u8]) -> Option<Header> {
    if data.get(..2)? != [0x0b, 0x77] {
        return None;
    }
    let bsid = data.get(5)? >> 3;
    let mut b = Bits { data, at: 16 };
    if bsid <= MAX_AC3_BSID {
        // crc1, fscod, frmsizecod, bsid, bsmod.
        b.u(16 + 8 + 8)?;
        let acmod = b.u(3)? as u8;
        // cmixlev, surmixlev, dsurmod.
        let skip = [acmod & 1 != 0 && acmod != 1, acmod & 4 != 0, acmod == 2];
        b.u(2 * skip.iter().filter(|s| **s).count())?;
        return Some(Header {
            enhanced: false,
            independent: true,
            substream: 0,
            acmod,
            lfe: b.u(1)? == 1,
            chanmap: None,
            len: 0,
        });
    }
    if bsid > 16 {
        return None;
    }
    let (kind, substream, size) = (b.u(2)?, b.u(3)? as u8, b.u(11)? as usize);
    // fscod, and fscod2 or numblkscod.
    b.u(4)?;
    let (acmod, lfe) = (b.u(3)? as u8, b.u(1)? == 1);
    b.u(5)?; // bsid
    // dialnorm and compr, twice for 1+1.
    for _ in 0..if acmod == 0 { 2 } else { 1 } {
        b.u(5)?;
        if b.u(1)? == 1 {
            b.u(8)?;
        }
    }
    let chanmap = if kind == 1 && b.u(1)? == 1 {
        Some(b.u(16)? as u16)
    } else {
        None
    };
    (kind != 3).then_some(Header {
        enhanced: true,
        independent: kind != 1,
        substream,
        acmod,
        lfe,
        chanmap,
        len: (size + 1) * 2,
    })
}

/// A program's channels, as its syncframes' headers say them.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Program {
    /// The independent substream's `acmod` and LFE.
    acmod: u8,
    lfe: bool,
    /// The places dependent substreams add to it, in order.
    added: Vec<Place>,
}

impl Program {
    /// The first program of the syncframes in `data` (an MP4 sample, a
    /// Matroska block, an elementary stream's packet): an AC-3 frame, or
    /// E-AC-3's independent substream 0 with the dependent substreams
    /// that follow it. `None` where there's none to read.
    fn of(data: &[u8]) -> Option<Program> {
        let start = data.windows(2).position(|w| w == [0x0b, 0x77])?;
        let mut at = start;
        // The first frame of independent substream 0.
        let first = loop {
            let h = header(data.get(at..)?)?;
            if !h.enhanced || (h.independent && h.substream == 0) {
                break h;
            }
            at += h.len;
        };
        let mut program = Program {
            acmod: first.acmod,
            lfe: first.lfe,
            added: Vec::new(),
        };
        if !first.enhanced {
            return Some(program);
        }
        let mut places = coded(first.acmod, first.lfe);
        at += first.len;
        while let Some(h) = data.get(at..).and_then(header) {
            if h.independent {
                break;
            }
            at += h.len;
            // A map that doesn't name each of its channels isn't decoded.
            let named = match h.chanmap {
                Some(map) => mapped(map, h.channels()),
                None => Some(coded(h.acmod, h.lfe)),
            };
            // A channel at a place the program has replaces it; one at a
            // new place extends it.
            for p in named.into_iter().flatten() {
                if !places.contains(&p) {
                    places.push(p);
                    program.added.push(p);
                }
            }
        }
        Some(program)
    }

    /// Where a frame's `channels` stand.
    fn positions(&self, channels: usize) -> Vec<Option<ChannelPosition>> {
        let alone = wave(self.acmod, self.lfe);
        let at = if channels == alone.len() {
            alone
        } else {
            let mut all = coded(self.acmod, self.lfe);
            all.extend_from_slice(&self.added);
            if all.len() != channels {
                return Order::Wave.positions(channels);
            }
            all
        };
        at.into_iter().map(|p| Some(p.position())).collect()
    }
}

/// Follows what an AC-3 or E-AC-3 decoder is sent, to say where the
/// channels of the frames it gives stand.
#[derive(Debug, Default)]
pub(crate) struct Ac3Channels {
    /// The program the last packet sent carried.
    program: Option<Program>,
    /// The program has changed since a frame was fitted to it.
    changed: bool,
}

impl Ac3Channels {
    /// For a decoder of `codec`: AC-3's and E-AC-3's.
    pub(crate) fn of_codec(codec: &str) -> Option<Self> {
        matches!(codec, "ac3" | "eac3").then(Self::default)
    }

    /// The decoder is sent `packet`.
    pub(crate) fn sent(&mut self, packet: &[u8]) {
        if let Some(p) = Program::of(packet)
            && self.program.as_ref() != Some(&p)
        {
            self.program = Some(p);
            self.changed = true;
        }
    }

    /// The decoder gave `frame`, its samples interleaved in `format`:
    /// `mix` takes as many channels as it has, where they stand.
    pub(crate) fn fit(&mut self, frame: &AudioFrame, format: SampleFormat, mix: &mut Downmix) {
        let per_channel = frame.samples as usize * format.bytes_per_sample();
        let bytes = frame.data.first().map_or(0, Vec::len);
        let channels = bytes.checked_div(per_channel).unwrap_or(0);
        if channels == 0 || channels * per_channel != bytes {
            return;
        }
        if !self.changed && channels == mix.channels() {
            return;
        }
        self.changed = false;
        let at = match &self.program {
            Some(p) => p.positions(channels),
            None => Order::Wave.positions(channels),
        };
        *mix = Downmix::at(&at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ChannelPosition::*;

    /// Bits written from the top of each byte.
    #[derive(Default)]
    struct Writer {
        bytes: Vec<u8>,
        bits: usize,
    }

    impl Writer {
        fn put(&mut self, v: u32, n: usize) -> &mut Self {
            for i in (0..n).rev() {
                if self.bits.is_multiple_of(8) {
                    self.bytes.push(0);
                }
                let bit = (v >> i & 1) as u8;
                *self.bytes.last_mut().unwrap() |= bit << (7 - self.bits % 8);
                self.bits += 1;
            }
            self
        }
    }

    /// An AC-3 syncframe's header of `acmod` (48 kHz, 192 kbit/s).
    fn ac3(acmod: u32, lfe: bool) -> Vec<u8> {
        let mut w = Writer::default();
        w.put(0x0b77, 16).put(0, 16).put(0, 2).put(20, 6);
        w.put(8, 5).put(0, 3).put(acmod, 3);
        if acmod & 1 != 0 && acmod != 1 {
            w.put(0, 2);
        }
        if acmod & 4 != 0 {
            w.put(0, 2);
        }
        if acmod == 2 {
            w.put(0, 2);
        }
        w.put(u32::from(lfe), 1).put(0, 32);
        w.bytes
    }

    /// An E-AC-3 syncframe of `len` bytes (its header, then zeros): of
    /// independent substream `substream`, or a dependent one with its
    /// channel map.
    fn eac3(dependent: bool, substream: u32, acmod: u32, lfe: bool, map: Option<u16>) -> Vec<u8> {
        let len = 64;
        let mut w = Writer::default();
        w.put(0x0b77, 16)
            .put(u32::from(dependent), 2)
            .put(substream, 3);
        w.put(len / 2 - 1, 11)
            .put(0, 2)
            .put(3, 2)
            .put(acmod, 3)
            .put(u32::from(lfe), 1);
        w.put(16, 5).put(27, 5).put(0, 1);
        if acmod == 0 {
            w.put(27, 5).put(0, 1);
        }
        if dependent {
            match map {
                Some(m) => w.put(1, 1).put(u32::from(m), 16),
                None => w.put(0, 1),
            };
        }
        let mut b = w.bytes;
        b.resize(len as usize, 0);
        b
    }

    fn at(program: &Program, channels: usize) -> Vec<ChannelPosition> {
        program
            .positions(channels)
            .into_iter()
            .map(|p| p.unwrap())
            .collect()
    }

    #[test]
    fn an_ac3_frame_is_in_waves_order() {
        let five_one = Program::of(&ac3(7, true)).unwrap();
        assert_eq!(
            at(&five_one, 6),
            [
                FrontLeft,
                FrontRight,
                FrontCenter,
                LowFrequency,
                SideLeft,
                SideRight
            ]
        );
        let five = Program::of(&ac3(7, false)).unwrap();
        assert_eq!(at(&five, 5)[2..], [FrontCenter, SideLeft, SideRight]);
        // 3/1 with an LFE: the LFE last; 2/0 with one: after the pair.
        let three_one = Program::of(&ac3(5, true)).unwrap();
        assert_eq!(
            at(&three_one, 5),
            [FrontLeft, FrontRight, FrontCenter, BackCenter, LowFrequency]
        );
        let two_one = Program::of(&ac3(2, true)).unwrap();
        assert_eq!(at(&two_one, 3), [FrontLeft, FrontRight, LowFrequency]);
        assert_eq!(at(&Program::of(&ac3(1, false)).unwrap(), 1), [FrontCenter]);
        // A count that isn't the program's: WAVE's order for it.
        assert_eq!(five_one.positions(2), Order::Wave.positions(2));
        // Junk before the frame is passed over; no frame at all is none.
        let late = [&[0, 1, 2][..], &ac3(6, false)].concat();
        assert_eq!(Program::of(&late).unwrap().acmod, 6);
        assert_eq!(Program::of(&[0; 16]), None);
    }

    #[test]
    fn dependent_substreams_extend_the_program_where_they_add_places() {
        // 7.1: independent 5.1, then a back pair by the channel map (bit
        // 6, Lrs/Rrs).
        let unit = [
            eac3(false, 0, 7, true, None),
            eac3(true, 0, 2, false, Some(0x0200)),
        ]
        .concat();
        let seven_one = Program::of(&unit).unwrap();
        assert_eq!(
            at(&seven_one, 8),
            [
                FrontLeft,
                FrontCenter,
                FrontRight,
                SideLeft,
                SideRight,
                LowFrequency,
                BackLeft,
                BackRight
            ]
        );
        // The dependent substream left out (the decoder couldn't take it):
        // the 5.1 alone, in WAVE's order.
        assert_eq!(at(&seven_one, 6)[2..4], [FrontCenter, LowFrequency]);
        // Without a map, its own acmod's places: L and R replace the
        // program's, which stays as it was.
        let replaced = [eac3(false, 0, 7, true, None), eac3(true, 0, 2, false, None)].concat();
        let replaced = Program::of(&replaced).unwrap();
        assert!(replaced.added.is_empty());
        assert_eq!(at(&replaced, 6)[..3], [FrontLeft, FrontRight, FrontCenter]);
        // A map whose count isn't its channels' is left out, and so is
        // another program (independent substream 1) after it.
        let other = [
            eac3(false, 0, 2, false, None),
            eac3(true, 0, 2, false, Some(0x0200 | 0x0100)),
            eac3(false, 1, 7, true, None),
            eac3(true, 1, 2, false, Some(0x0200)),
        ]
        .concat();
        assert_eq!(Program::of(&other).unwrap().added, []);
        // A wide pair, then an LFE2: in the map's order.
        let wide = [
            eac3(false, 0, 7, true, None),
            eac3(true, 0, 2, false, Some(0x0020)),
            eac3(true, 1, 1, false, Some(0x0002)),
        ]
        .concat();
        assert_eq!(
            at(&Program::of(&wide).unwrap(), 9)[6..],
            [WideLeft, WideRight, LowFrequency2]
        );
    }

    #[test]
    fn a_frame_is_fitted_by_its_channel_count() {
        let frame = |channels: usize| AudioFrame {
            samples: 256,
            pts: None,
            data: vec![vec![0; 256 * 4 * channels]],
        };
        let mut c = Ac3Channels::of_codec("eac3").unwrap();
        // The container said two.
        let mut mix = Downmix::new(2, None, Order::Wave);
        c.sent(&eac3(false, 0, 7, true, None));
        c.fit(&frame(6), SampleFormat::F32, &mut mix);
        assert_eq!(mix.channels(), 6);
        assert_eq!(mix.speakers().find(LowFrequency), Some(3));
        // Bytes that aren't whole frames of whole channels change nothing.
        let mut odd = frame(6);
        odd.data[0].pop();
        c.fit(&odd, SampleFormat::F32, &mut mix);
        assert_eq!(mix.channels(), 6);
        // Another program from the next packet on.
        c.sent(&ac3(2, false));
        c.fit(&frame(2), SampleFormat::F32, &mut mix);
        assert_eq!(
            mix.speakers().positions(),
            [Some(FrontLeft), Some(FrontRight)]
        );
        assert!(Ac3Channels::of_codec("aac").is_none());
    }
}
