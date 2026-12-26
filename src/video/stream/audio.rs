//! The sound of MPEG-TS segments and of HLS's packed audio, as fragmented
//! MP4 has it:
//!
//! - AAC from its ADTS frames: each raw data block a sample (a frame of
//!   several split where its CRC part says the blocks start), the
//!   AudioSpecificConfig from the header, with the program config element
//!   the first block starts with where the header leaves the channels to
//!   one;
//! - MP3 (MPEG-1 or MPEG-2 audio, Layer III): each frame a sample, in an
//!   `mp4a` entry whose object type says which (0x6B, or 0x69 for MPEG-2's
//!   lower rates);
//! - AC-3: each sync frame a sample, in an `ac-3` entry with its `dac3`;
//! - E-AC-3: a sample of six blocks (the sync frames of independent
//!   substream 0 until six blocks have come, the other substreams' frames
//!   with them), in an `ec-3` entry with its `dec3`.
//!
//! Packed audio (RFC 8216, 3.4: an `.aac`, `.mp3`, `.ac3` or `.ec3`
//! segment) is the codec's frames after an ID3 tag whose `PRIV` frame
//! `com.apple.streaming.transportStreamTimestamp` gives the first one's
//! time on the 90 kHz clock; its frames are cut by oxideav-mpegts's
//! splitter, as a transport stream's are.

use super::ts::{Bits, Kind, Run, Sample, bx, es_descriptor, full};
use oxideav_mpegts::{AudioFrame, AudioFrameSplitter, AudioSyntax};

/// ADTS's sampling frequencies, by index.
const RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];

/// AC-3's and E-AC-3's rates, by `fscod`.
const AC3_RATES: [u32; 3] = [48_000, 44_100, 32_000];

/// The full-bandwidth channels of each AC-3 `acmod`.
const AC3_CHANNELS: [u16; 8] = [2, 1, 2, 3, 3, 4, 4, 5];

/// The frames a sound comes in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Syntax {
    Adts,
    Mp3,
    Ac3,
    Eac3,
}

impl Syntax {
    /// The frames of an MPEG-TS stream oxideav-mpegts names `codec`, where
    /// they're of a codec this writes.
    pub(super) fn of_codec(codec: &str) -> Option<Syntax> {
        Some(match codec {
            "aac" => Syntax::Adts,
            "mp3" => Syntax::Mp3,
            "ac3" => Syntax::Ac3,
            "eac3" => Syntax::Eac3,
            _ => return None,
        })
    }

    /// The frames of an elementary stream that starts with `b`, from its
    /// first frame's header.
    pub(super) fn sniff(b: &[u8]) -> Option<Syntax> {
        match *b {
            // The syncword, any ID, layer 0.
            [0xff, x, ..] if x & 0xf6 == 0xf0 => Some(Syntax::Adts),
            // MPEG audio's 11-bit sync, a layer.
            [0xff, x, ..] if x & 0xe0 == 0xe0 && (x >> 1) & 3 != 0 => Some(Syntax::Mp3),
            // AC-3's syncword; its `bsid` says which.
            [0x0b, 0x77, _, _, _, b5, ..] => Some(if b5 >> 3 <= 8 {
                Syntax::Ac3
            } else {
                Syntax::Eac3
            }),
            _ => None,
        }
    }

    fn splitter(self) -> AudioSyntax {
        match self {
            Syntax::Adts => AudioSyntax::AacAdts,
            Syntax::Mp3 => AudioSyntax::MpegAudio,
            Syntax::Ac3 | Syntax::Eac3 => AudioSyntax::Ac3,
        }
    }
}

/// The sound's codec settings, as its frames' headers say them, and its
/// track's language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AudioConfig {
    codec: Codec,
    rate: u32,
    channels: u16,
    /// ISO 639-2 (`und` where the stream doesn't say).
    language: [u8; 3],
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Codec {
    /// AAC: its AudioSpecificConfig.
    Aac(Vec<u8>),
    /// MPEG audio Layer III: its object type indication (0x6B: MPEG-1;
    /// 0x69: MPEG-2's lower rates, and MPEG-2.5's).
    Mp3(u8),
    /// AC-3: its `dac3` box's body.
    Ac3([u8; 3]),
    /// E-AC-3: its `dec3` box's body.
    Eac3(Vec<u8>),
}

impl AudioConfig {
    pub(crate) fn rate(&self) -> u32 {
        self.rate
    }

    #[cfg(all(test, not(target_arch = "wasm32")))] // (stream_tests.rs's)
    pub(crate) fn channels(&self) -> u16 {
        self.channels
    }

    pub(super) fn language(&self) -> [u8; 3] {
        self.language
    }

    /// The AudioSpecificConfig (AAC), the `dac3` or the `dec3` body.
    #[cfg(all(test, not(target_arch = "wasm32")))] // (stream_tests.rs's)
    pub(crate) fn config(&self) -> &[u8] {
        match &self.codec {
            Codec::Aac(c) | Codec::Eac3(c) => c,
            Codec::Ac3(c) => c,
            Codec::Mp3(_) => &[],
        }
    }

    /// Its sample entry: `mp4a` (AAC, MP3), `ac-3` or `ec-3`, with the box
    /// that configures its decoder.
    pub(super) fn sample_entry(&self) -> Vec<u8> {
        let (kind, config) = match &self.codec {
            // An audio stream (5), not upstream.
            Codec::Aac(asc) => (
                b"mp4a",
                full(b"esds", 0, 0, &es_descriptor(0x40, 0x15, Some(asc))),
            ),
            Codec::Mp3(oti) => (
                b"mp4a",
                full(b"esds", 0, 0, &es_descriptor(*oti, 0x15, None)),
            ),
            Codec::Ac3(dac3) => (b"ac-3", bx(b"dac3", dac3)),
            Codec::Eac3(dec3) => (b"ec-3", bx(b"dec3", dec3)),
        };
        bx(
            kind,
            &[
                &[0u8; 6][..],
                &1u16.to_be_bytes(), // data_reference_index
                &[0; 8],
                &self.channels.to_be_bytes(),
                &16u16.to_be_bytes(), // samplesize
                &[0; 4],
                &(if self.rate <= 0xffff {
                    self.rate << 16
                } else {
                    0
                })
                .to_be_bytes(),
                &config,
            ]
            .concat(),
        )
    }

    /// Whether frames of `other`'s settings go on in a track of these: the
    /// same settings, but for E-AC-3's data rate (its first access
    /// unit's).
    fn fits(&self, other: &AudioConfig) -> bool {
        match (&self.codec, &other.codec) {
            (Codec::Eac3(a), Codec::Eac3(b)) => {
                (self.rate, self.channels, self.language)
                    == (other.rate, other.channels, other.language)
                    && a.get(1).map(|x| x & 7) == b.get(1).map(|x| x & 7)
                    && a.get(2..) == b.get(2..)
            }
            _ => self == other,
        }
    }

    /// Whether an ADTS frame whose header is `bare` (its object type and
    /// rate, its channels left to a program config element it doesn't
    /// carry) goes on in a track of these: one whose element came before.
    fn fits_bare(&self, bare: [u8; 2]) -> bool {
        matches!(&self.codec, Codec::Aac(asc) if asc.len() > 2 && asc[..2] == bare)
    }
}

// --- AAC ----------------------------------------------------------------------

/// An ADTS frame, as the remux takes it.
#[derive(Debug)]
pub(crate) struct AdtsFrame<'a> {
    /// The audio object type (2: AAC-LC).
    object: u8,
    /// The index of its rate in [`RATES`].
    frequency: u8,
    /// Its channel configuration (0: a program config element says).
    channels: u8,
    /// The program config element its first block starts with, as an
    /// AudioSpecificConfig carries it, and the channels it gives.
    pce: Option<(Vec<u8>, u16)>,
    /// Its raw data blocks (the first without that element).
    pub(crate) blocks: Vec<&'a [u8]>,
}

impl AdtsFrame<'_> {
    /// The settings it says, with `language`: `None` where a program config
    /// element would say its channels and it carries none.
    pub(crate) fn config(&self, language: [u8; 3]) -> Option<AudioConfig> {
        let channels = match (self.channels, &self.pce) {
            (0, Some((_, n))) => *n,
            (0, None) => return None,
            (7, _) => 8,
            (c, _) => u16::from(c),
        };
        let mut asc = self.bare().to_vec();
        if let Some((pce, _)) = &self.pce {
            asc.extend_from_slice(pce);
        }
        Some(AudioConfig {
            codec: Codec::Aac(asc),
            rate: RATES[usize::from(self.frequency)],
            channels,
            language,
        })
    }

    /// Its AudioSpecificConfig (ISO/IEC 14496-3, 1.6.2.1) without a program
    /// config element: the object type, the rate's index, the channels and
    /// GASpecificConfig's three flags (1024 samples a frame, no core coder,
    /// no extension).
    fn bare(&self) -> [u8; 2] {
        ((u16::from(self.object) << 11)
            | (u16::from(self.frequency) << 7)
            | (u16::from(self.channels) << 3))
            .to_be_bytes()
    }
}

/// An ADTS frame (ISO/IEC 13818-7, 6.2): its settings and its raw data
/// blocks, if it's one this writes. A frame of several blocks has them
/// split where its `adts_header_error_check` says they start (each after
/// the first, from the first's start; a CRC after each); without a CRC
/// nothing says where they start, and it isn't written.
pub(crate) fn adts(frame: &[u8]) -> Option<AdtsFrame<'_>> {
    // The syncword, any ID, layer 0.
    if frame.len() < 7 || frame[0] != 0xff || frame[1] & 0xf6 != 0xf0 {
        return None;
    }
    let crc = frame[1] & 1 == 0;
    let frequency = (frame[2] >> 2) & 0x0f;
    let channels = ((frame[2] & 1) << 2) | (frame[3] >> 6);
    let len = (usize::from(frame[3] & 3) << 11)
        | (usize::from(frame[4]) << 3)
        | usize::from(frame[5] >> 5);
    // The blocks after the first.
    let more = usize::from(frame[6] & 3);
    if usize::from(frequency) >= RATES.len() {
        return None;
    }
    let frame = frame.get(..len)?;
    let mut blocks = match (more, crc) {
        (0, false) => vec![frame.get(7..)?],
        (0, true) => vec![frame.get(9..)?],
        (_, false) => return None,
        (_, true) => {
            // raw_data_block_position[1..], then the header's CRC.
            let first = 7 + 2 * more + 2;
            let mut starts = vec![first];
            for k in 0..more {
                let at = 7 + 2 * k;
                let position = frame.get(at..at + 2)?;
                starts.push(first + usize::from(u16::from_be_bytes([position[0], position[1]])));
            }
            starts.push(len);
            // Each ends where the next starts, less its CRC.
            starts
                .windows(2)
                .map(|w| frame.get(w[0]..w[1].checked_sub(2)?))
                .collect::<Option<Vec<_>>>()?
        }
    };
    let pce = if channels == 0 {
        pce(blocks[0]).map(|(asc, count, taken)| {
            blocks[0] = &blocks[0][taken..];
            (asc, count)
        })
    } else {
        None
    };
    if blocks.iter().any(|b| b.is_empty()) {
        return None;
    }
    Some(AdtsFrame {
        object: (frame[2] >> 6) + 1,
        frequency,
        channels,
        pce,
        blocks,
    })
}

/// Writes bits, the first the highest.
#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    bits: usize,
}

impl BitWriter {
    fn put(&mut self, value: u64, n: u32) {
        for i in (0..n).rev() {
            if self.bits % 8 == 0 {
                self.bytes.push(0);
            }
            if let Some(last) = self.bytes.last_mut() {
                *last |= (((value >> i) & 1) as u8) << (7 - self.bits % 8);
            }
            self.bits += 1;
        }
    }

    /// To the next byte.
    fn align(&mut self) {
        self.bits = self.bytes.len() * 8;
    }
}

/// A program config element at the start of a raw data block (ISO/IEC
/// 14496-3, 4.4.1.1: its `id_syn_ele` 5 first): written again as an
/// AudioSpecificConfig carries it (its byte alignment from its own start,
/// which a 2-byte AudioSpecificConfig before it keeps on a byte), the
/// channels it gives, and the bytes it takes in the block (its alignment
/// the block's, its comment bytes last: it ends on a byte).
fn pce(block: &[u8]) -> Option<(Vec<u8>, u16, usize)> {
    struct Copier<'a> {
        r: Bits<'a>,
        w: BitWriter,
    }
    impl Copier<'_> {
        fn copy(&mut self, n: u32) -> Option<u64> {
            let v = self.r.u(n)?;
            self.w.put(v, n);
            Some(v)
        }
    }
    let mut c = Copier {
        r: Bits::new(block),
        w: BitWriter::default(),
    };
    if c.r.u(3)? != 5 {
        return None;
    }
    // element_instance_tag, object_type, sampling_frequency_index.
    c.copy(10)?;
    let (front, side, back) = (c.copy(4)?, c.copy(4)?, c.copy(4)?);
    let (lfe, assoc, cc) = (c.copy(2)?, c.copy(3)?, c.copy(4)?);
    // The mono and stereo mixdowns' elements, the matrix mixdown.
    for n in [4, 4, 3] {
        if c.copy(1)? == 1 {
            c.copy(n)?;
        }
    }
    let mut count = 0u16;
    for _ in 0..front + side + back {
        // Whether it's a channel pair, its tag.
        count += 1 + c.copy(1)? as u16;
        c.copy(4)?;
    }
    count += lfe as u16;
    for _ in 0..lfe + assoc {
        c.copy(4)?;
    }
    for _ in 0..cc {
        c.copy(5)?;
    }
    c.r.align();
    c.w.align();
    for _ in 0..c.copy(8)? {
        c.copy(8)?;
    }
    Some((c.w.bytes, count, c.r.position() / 8))
}

// --- MP3, AC-3, E-AC-3 -----------------------------------------------------------

/// An MPEG audio frame's settings, if it's Layer III (ISO/IEC 11172-3,
/// 2.4.1.3; 13818-3's lower rates; MPEG-2.5's lowest).
fn mp3(frame: &[u8], language: [u8; 3]) -> Option<AudioConfig> {
    let [0xff, b1, b2, b3, ..] = *frame else {
        return None;
    };
    // The sync's last bits; the version (3: MPEG-1, 2: MPEG-2, 0: 2.5),
    // the layer (1: III), the rate's index.
    let (version, layer, index) = ((b1 >> 3) & 3, (b1 >> 1) & 3, usize::from((b2 >> 2) & 3));
    if b1 & 0xe0 != 0xe0 || layer != 1 || version == 1 || index == 3 || b2 >> 4 == 15 {
        return None;
    }
    let base = [44_100, 48_000, 32_000][index];
    let (rate, oti) = match version {
        3 => (base, 0x6b),
        2 => (base / 2, 0x69),
        _ => (base / 4, 0x69),
    };
    Some(AudioConfig {
        codec: Codec::Mp3(oti),
        rate,
        // Mode 3 is a single channel.
        channels: if b3 >> 6 == 3 { 1 } else { 2 },
        language,
    })
}

/// What an AC-3 or E-AC-3 sync frame's header says that an access unit and
/// a `dac3` or `dec3` need.
#[derive(Clone, Copy, Debug)]
struct SyncFrame {
    /// Of an independent substream (an AC-3 frame's is), and which.
    independent: bool,
    substream: u8,
    /// Its audio blocks (of 256 samples).
    blocks: u32,
    fscod: u8,
    rate: u32,
    bsid: u8,
    bsmod: u8,
    acmod: u8,
    lfeon: u8,
    /// AC-3's `frmsizecod`.
    size_code: u8,
    /// A dependent substream's channel map, where it has one.
    chanmap: Option<u16>,
}

impl SyncFrame {
    fn channels(&self) -> u16 {
        AC3_CHANNELS[usize::from(self.acmod)] + u16::from(self.lfeon)
    }

    /// Of independent substream 0: the frames an access unit counts its
    /// blocks by.
    fn leads(&self) -> bool {
        self.independent && self.substream == 0
    }
}

/// An AC-3 sync frame's header (ATSC A/52, 5.3.1 and 5.3.2): as far as
/// `lfeon`.
fn ac3_frame(frame: &[u8]) -> Option<SyncFrame> {
    if frame.get(..2)? != [0x0b, 0x77] {
        return None;
    }
    // After the syncword and `crc1`.
    let mut b = Bits::new(frame.get(4..)?);
    let (fscod, size_code) = (b.u(2)? as u8, b.u(6)? as u8);
    let (bsid, bsmod, acmod) = (b.u(5)? as u8, b.u(3)? as u8, b.u(3)? as u8);
    if fscod == 3 || size_code >= 38 || bsid > 8 {
        return None;
    }
    // cmixlev, surmixlev, dsurmod.
    if acmod & 1 != 0 && acmod != 1 {
        b.skip(2)?;
    }
    if acmod & 4 != 0 {
        b.skip(2)?;
    }
    if acmod == 2 {
        b.skip(2)?;
    }
    Some(SyncFrame {
        independent: true,
        substream: 0,
        blocks: 6,
        fscod,
        rate: AC3_RATES[usize::from(fscod)],
        bsid,
        bsmod,
        acmod,
        lfeon: b.u(1)? as u8,
        size_code,
        chanmap: None,
    })
}

/// An E-AC-3 sync frame's header (ATSC A/52, E.1.2.1 and E.1.2.2): as far as
/// `bsmod`, which follows the mixing metadata (0 where its
/// informational metadata isn't there); an AC-3 frame among them as
/// independent substream 0.
fn eac3_frame(frame: &[u8]) -> Option<SyncFrame> {
    if frame.get(..2)? != [0x0b, 0x77] {
        return None;
    }
    if frame.get(5)? >> 3 <= 8 {
        return ac3_frame(frame);
    }
    let mut b = Bits::new(&frame[2..]);
    // strmtyp (0 and 2: independent, 1: dependent), substreamid, frmsiz.
    let (kind, substream) = (b.u(2)?, b.u(3)? as u8);
    b.skip(11)?;
    let fscod = b.u(2)? as u8;
    let (rate, numblkscod) = if fscod == 3 {
        // fscod2: the half rates, six blocks.
        (*[24_000, 22_050, 16_000].get(b.u(2)? as usize)?, 3)
    } else {
        (AC3_RATES[usize::from(fscod)], b.u(2)?)
    };
    let (acmod, lfeon, bsid) = (b.u(3)? as u8, b.u(1)? as u8, b.u(5)? as u8);
    if kind == 3 || !(11..=16).contains(&bsid) {
        return None;
    }
    let blocks = [1, 2, 3, 6][numblkscod as usize];
    // dialnorm and compr, twice for a dual mono program.
    for _ in 0..if acmod == 0 { 2 } else { 1 } {
        b.skip(5)?;
        if b.u(1)? == 1 {
            b.skip(8)?;
        }
    }
    let chanmap = if kind == 1 && b.u(1)? == 1 {
        Some(b.u(16)? as u16)
    } else {
        None
    };
    let bsmod = eac3_bsmod(&mut b, kind, acmod, lfeon, numblkscod, blocks).unwrap_or(0);
    Some(SyncFrame {
        independent: kind != 1,
        substream,
        blocks,
        fscod,
        rate,
        bsid,
        bsmod,
        acmod,
        lfeon,
        size_code: 0,
        chanmap,
    })
}

/// An E-AC-3 frame's `bsmod`: past its mixing metadata (`mixmdate`), in
/// its informational metadata (`infomdate`), 0 without it.
fn eac3_bsmod(
    b: &mut Bits<'_>,
    kind: u64,
    acmod: u8,
    lfeon: u8,
    numblkscod: u64,
    blocks: u32,
) -> Option<u8> {
    let flag = |b: &mut Bits<'_>, n: usize| -> Option<()> {
        if b.u(1)? == 1 {
            b.skip(n)?;
        }
        Some(())
    };
    if b.u(1)? == 1 {
        if acmod > 2 {
            b.skip(2)?; // dmixmod
        }
        if acmod & 1 != 0 && acmod > 2 {
            b.skip(6)?; // ltrtcmixlev, lorocmixlev
        }
        if acmod & 4 != 0 {
            b.skip(6)?; // ltrtsurmixlev, lorosurmixlev
        }
        if lfeon == 1 {
            flag(b, 5)?; // lfemixlevcod
        }
        if kind == 0 {
            flag(b, 6)?; // pgmscl
            if acmod == 0 {
                flag(b, 6)?; // pgmscl2
            }
            flag(b, 6)?; // extpgmscl
            match b.u(2)? {
                1 => b.skip(5)?, // premixcmpsel, drcsrc, premixcmpscl
                2 => b.skip(12)?,
                3 => {
                    let len = b.u(5)? as usize;
                    b.skip(8 * (len + 2))?;
                }
                _ => {}
            }
            if acmod < 2 {
                flag(b, 14)?; // panmean, paninfo
                if acmod == 0 {
                    flag(b, 14)?;
                }
            }
            if b.u(1)? == 1 {
                // The blocks' mixing configurations.
                if numblkscod == 0 {
                    b.skip(5)?;
                } else {
                    for _ in 0..blocks {
                        flag(b, 5)?;
                    }
                }
            }
        }
    }
    if b.u(1)? == 1 {
        return Some(b.u(3)? as u8);
    }
    Some(0)
}

/// An AC-3 frame's settings, with its `dac3` (ETSI TS 102 366, F.4).
fn ac3(frame: &[u8], language: [u8; 3]) -> Option<AudioConfig> {
    let f = ac3_frame(frame)?;
    let mut w = BitWriter::default();
    w.put(u64::from(f.fscod), 2);
    w.put(u64::from(f.bsid), 5);
    w.put(u64::from(f.bsmod), 3);
    w.put(u64::from(f.acmod), 3);
    w.put(u64::from(f.lfeon), 1);
    // bit_rate_code, five reserved bits.
    w.put(u64::from(f.size_code >> 1), 5);
    w.put(0, 5);
    Some(AudioConfig {
        codec: Codec::Ac3(w.bytes.try_into().ok()?),
        rate: f.rate,
        channels: f.channels(),
        language,
    })
}

/// The channels a dependent substream's channel map adds, as `dec3`'s
/// `chan_loc` says them (ETSI TS 102 366, F.6.2.13: Lc/Rc, Lrs/Rrs, Cs,
/// Ts, Lsd/Rsd, Lw/Rw, Lvh/Rvh, Cvh, LFE2, the first the highest), from
/// the map's (A/52, E.1.3.1.8: L, C, R, Ls, Rs, then those, Lts/Rts and
/// LFE2 among them, LFE; its first bit the highest).
fn chan_loc(chanmap: u16) -> u16 {
    (((chanmap >> 3) & 0xff) << 1) | ((chanmap >> 1) & 1)
}

/// How many channels `chan_loc` says (the pairs two each).
fn chan_loc_count(loc: u16) -> u16 {
    // Lc/Rc, Lrs/Rrs, Lsd/Rsd, Lw/Rw, Lvh/Rvh.
    let pairs = 0b1_1001_1100_u16;
    (0..9)
        .map(|i| {
            let bit = 1 << (8 - i);
            match (loc & bit != 0, pairs & bit != 0) {
                (false, _) => 0,
                (true, true) => 2,
                (true, false) => 1,
            }
        })
        .sum()
}

/// An E-AC-3 access unit's settings (its frames' headers, its bytes), with
/// its `dec3` (ETSI TS 102 366, F.6): the data rate, then each independent
/// substream with the dependent ones after it.
fn eac3(unit: &[(SyncFrame, &[u8])], language: [u8; 3]) -> Option<AudioConfig> {
    let first = unit.first()?.0;
    let bytes: usize = unit.iter().map(|(_, f)| f.len()).sum();
    let blocks: u32 = unit
        .iter()
        .filter(|(h, _)| h.leads())
        .map(|(h, _)| h.blocks)
        .sum();
    let data_rate =
        (bytes as u64 * 8 * u64::from(first.rate) / (u64::from(blocks.max(1)) * 256) / 1000)
            .min(0x1fff);
    // Each independent substream once (a unit of several frames has
    // substream 0's again), and its dependent substreams.
    let mut subs: Vec<(SyncFrame, u64, u16)> = Vec::new();
    let mut seen: Vec<(usize, u8)> = Vec::new();
    let mut current = None;
    for (h, _) in unit {
        if h.independent {
            let at = match subs.iter().position(|s| s.0.substream == h.substream) {
                Some(at) => at,
                None => {
                    subs.push((*h, 0, 0));
                    subs.len() - 1
                }
            };
            current = Some(at);
        } else if let Some(at) = current
            && !seen.contains(&(at, h.substream))
        {
            seen.push((at, h.substream));
            subs[at].1 += 1;
            subs[at].2 |= h.chanmap.map_or(0, chan_loc);
        }
    }
    if subs.len() > 8 {
        return None;
    }
    let mut w = BitWriter::default();
    w.put(data_rate, 13);
    w.put(subs.len() as u64 - 1, 3);
    for (h, dependents, loc) in &subs {
        w.put(u64::from(h.fscod), 2);
        w.put(u64::from(h.bsid), 5);
        w.put(0, 2); // reserved, asvc
        w.put(u64::from(h.bsmod), 3);
        w.put(u64::from(h.acmod), 3);
        w.put(u64::from(h.lfeon), 1);
        w.put(0, 3);
        w.put((*dependents).min(15), 4);
        if *dependents > 0 {
            w.put(u64::from(*loc), 9);
        } else {
            w.put(0, 1);
        }
    }
    let (_, _, loc) = subs.first()?;
    Some(AudioConfig {
        codec: Codec::Eac3(w.bytes),
        rate: first.rate,
        channels: first.channels() + chan_loc_count(*loc),
        language,
    })
}

/// E-AC-3's sync frames as access units of six blocks: from a frame of
/// independent substream 0 until six of its blocks have come, the other
/// substreams' frames with them (those before the first left out). Each
/// with its time, its first frame's.
#[allow(clippy::type_complexity)] // (frames and their headers, a time)
fn eac3_units<'a>(
    frames: impl Iterator<Item = (&'a [u8], Option<i64>)>,
) -> Vec<(Vec<(SyncFrame, &'a [u8])>, Option<i64>)> {
    let mut out: Vec<(Vec<(SyncFrame, &[u8])>, Option<i64>, u32)> = Vec::new();
    for (frame, pts) in frames {
        let Some(h) = eac3_frame(frame) else {
            continue;
        };
        match out.last_mut() {
            Some(unit) if !h.leads() || unit.2 < 6 => {
                if h.leads() {
                    unit.2 += h.blocks;
                }
                unit.0.push((h, frame));
            }
            _ if h.leads() => out.push((vec![(h, frame)], pts, h.blocks)),
            _ => {}
        }
    }
    out.into_iter().map(|(u, pts, _)| (u, pts)).collect()
}

// --- Samples --------------------------------------------------------------------

/// What a frame (or an E-AC-3 access unit) gives: its settings, its
/// samples (an ADTS frame's raw data blocks), its time.
struct Unit {
    said: Said,
    samples: Vec<Vec<u8>>,
    /// Each sample's samples (per channel).
    duration: u32,
    pts: Option<i64>,
}

enum Said {
    Config(AudioConfig),
    /// An ADTS frame whose channels a program config element before it
    /// gave: its header's AudioSpecificConfig without one.
    Bare([u8; 2]),
}

/// The sound's samples, from its frames in order (each with its time on
/// the 90 kHz clock where it says one), and the settings they're written
/// with: the first frame's, its time the run's; else `last`'s for ADTS
/// frames whose channels a program config element in an earlier segment
/// gave. Frames of other settings are left out.
pub(super) fn samples<'a>(
    frames: impl Iterator<Item = (&'a [u8], Option<i64>)>,
    syntax: Syntax,
    language: [u8; 3],
    last: Option<&AudioConfig>,
) -> (Option<AudioConfig>, Option<Run>) {
    let units: Vec<Unit> = match syntax {
        Syntax::Adts => frames
            .filter_map(|(frame, pts)| {
                let f = adts(frame)?;
                let said = match f.config(language) {
                    Some(c) => Said::Config(c),
                    None => Said::Bare(f.bare()),
                };
                Some(Unit {
                    said,
                    samples: f.blocks.iter().map(|b| b.to_vec()).collect(),
                    duration: 1024,
                    pts,
                })
            })
            .collect(),
        Syntax::Mp3 => frames
            .filter_map(|(frame, pts)| {
                let c = mp3(frame, language)?;
                let duration = if matches!(c.codec, Codec::Mp3(0x6b)) {
                    1152
                } else {
                    576
                };
                Some(Unit {
                    said: Said::Config(c),
                    samples: vec![frame.to_vec()],
                    duration,
                    pts,
                })
            })
            .collect(),
        Syntax::Ac3 => frames
            .filter_map(|(frame, pts)| {
                Some(Unit {
                    said: Said::Config(ac3(frame, language)?),
                    samples: vec![frame.to_vec()],
                    duration: 1536,
                    pts,
                })
            })
            .collect(),
        Syntax::Eac3 => eac3_units(frames)
            .into_iter()
            .filter_map(|(unit, pts)| {
                let blocks: u32 = unit
                    .iter()
                    .filter(|(h, _)| h.leads())
                    .map(|(h, _)| h.blocks)
                    .sum();
                Some(Unit {
                    said: Said::Config(eac3(&unit, language)?),
                    samples: vec![unit.iter().flat_map(|(_, f)| f.iter().copied()).collect()],
                    duration: blocks * 256,
                    pts,
                })
            })
            .collect(),
    };
    let mut config: Option<AudioConfig> = None;
    let mut base = 0;
    let mut out = Vec::new();
    for unit in units {
        match &config {
            None => {
                // Timed from the first that says when.
                let Some(pts) = unit.pts else {
                    continue;
                };
                let c = match unit.said {
                    Said::Config(c) => c,
                    Said::Bare(bare) => match last.filter(|l| l.fits_bare(bare)) {
                        Some(l) => l.clone(),
                        None => continue,
                    },
                };
                config = Some(c);
                base = pts;
            }
            Some(first) => {
                let fits = match &unit.said {
                    Said::Config(c) => first.fits(c),
                    Said::Bare(bare) => first.fits_bare(*bare),
                };
                if !fits {
                    continue;
                }
            }
        }
        for data in unit.samples {
            out.push(Sample {
                data,
                dts: 0,
                duration: unit.duration,
                offset: 0,
                sync: true,
            });
        }
    }
    let run = (!out.is_empty()).then_some(Run {
        kind: Kind::Audio,
        track: 0,
        base,
        samples: out,
    });
    (config, run)
}

// --- Packed audio ------------------------------------------------------------------

/// The owner of the `PRIV` frame that times HLS's packed audio.
const TIMESTAMP_OWNER: &[u8] = b"com.apple.streaming.transportStreamTimestamp\0";

/// Packed audio's parts: the time its ID3 tags give (the first frame's, 33
/// bits on the 90 kHz clock), and what follows them (an ID3v1 tag at the
/// end left out).
pub(crate) fn packed(mut b: &[u8]) -> (Option<i64>, &[u8]) {
    let mut time = None;
    while let [b'I', b'D', b'3', major, _, flags, s0, s1, s2, s3, ..] = *b {
        let size = syncsafe([s0, s1, s2, s3]);
        let body = b.get(10..10 + size).unwrap_or(&b[10..]);
        time = time.or_else(|| id3_time(body, major, flags));
        // A footer (ID3v2.4) after it.
        let footer = if major == 4 && flags & 0x10 != 0 {
            10
        } else {
            0
        };
        b = b.get(10 + size + footer..).unwrap_or(&[]);
    }
    if let Some(end) = b.len().checked_sub(128)
        && b[end..].starts_with(b"TAG")
    {
        b = &b[..end];
    }
    (time, b)
}

/// Four bytes of seven bits each.
fn syncsafe(b: [u8; 4]) -> usize {
    b.iter()
        .fold(0usize, |n, &x| (n << 7) | usize::from(x & 0x7f))
}

/// The time an ID3v2.3 or v2.4 tag's body (`major` its version) gives in
/// HLS's `PRIV` frame.
fn id3_time(mut body: &[u8], major: u8, flags: u8) -> Option<i64> {
    if !matches!(major, 3 | 4) {
        return None;
    }
    let size = |b: &[u8]| -> Option<usize> {
        let b: [u8; 4] = b.get(..4)?.try_into().ok()?;
        Some(if major == 4 {
            syncsafe(b)
        } else {
            u32::from_be_bytes(b) as usize
        })
    };
    if flags & 0x40 != 0 {
        // An extended header: v2.4's size counts itself, v2.3's doesn't.
        let n = size(body)?;
        body = body.get(if major == 4 { n } else { n + 4 }..)?;
    }
    // Frames until the padding: an ID, a size, two bytes of flags.
    while body.len() >= 10 && body[0] != 0 {
        let n = size(&body[4..])?;
        let data = body.get(10..10 + n)?;
        if &body[..4] == b"PRIV"
            && let Some(stamp) = data.strip_prefix(TIMESTAMP_OWNER)
        {
            let stamp: [u8; 8] = stamp.get(..8)?.try_into().ok()?;
            return Some((u64::from_be_bytes(stamp) & 0x1_ffff_ffff) as i64);
        }
        body = &body[10 + n..];
    }
    None
}

/// The frames of packed audio's elementary stream `es` (which starts with
/// one), cut as an MPEG-TS demuxer cuts a stream's: each with its time on
/// the 90 kHz clock, the first's `at`, the others' after it. A frame cut
/// short at the end is left out.
pub(super) fn split(es: &[u8], syntax: Syntax, at: i64) -> Vec<AudioFrame> {
    AudioFrameSplitter::new(syntax.splitter()).push(es, Some(at))
}

/// Whether `es` (packed audio's frames) is MPEG audio of another layer
/// than III.
pub(super) fn other_layer(es: &[u8]) -> bool {
    matches!(*es, [0xff, x, ..] if x & 0xe0 == 0xe0 && (x >> 1) & 3 > 1)
}
