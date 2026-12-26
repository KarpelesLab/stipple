//! The light an HDR stream says it holds: its content light level
//! (CTA-861.3's MaxCLL, the brightest pixel in it, and MaxFALL) and its
//! mastering display's (SMPTE ST 2086) peak and black. A PQ picture is tone
//! mapped from MaxCLL, else from the mastering display's peak, else from a
//! nominal 1000 cd/m² ([`YuvImage::peak_luminance`]).
//!
//! The oxideav decoders describe a stream's color signal but not these
//! (their `output_params` carry no light levels; oxideav-h265 and
//! oxideav-h264 parse the SEI messages without handing them on, oxideav-mp4
//! leaves `mdcv` and `clli` unread), so they're read here, where the stream
//! carries them:
//!
//! - HEVC's and H.264's SEI messages `mastering_display_colour_volume`
//!   (payload 137) and `content_light_level_info` (144): in an `hvcC`
//!   record's SEI arrays, and in the packets of key frames;
//! - AV1's metadata OBUs (`METADATA_TYPE_HDR_CLL` and `HDR_MDCV`): in an
//!   `av1C` record's configuration OBUs, and in key frames' temporal units;
//! - MP4's sample entry boxes `clli` and `mdcv` (and VP9's `CoLL` and
//!   `SmDm`), read from the `moov` (or a fed stream's init segment);
//! - Matroska's `MaxCLL`, `MaxFALL` and `MasteringMetadata`, which
//!   oxideav-mkv's demuxer reads ([`MkvDemuxer::video_colour`]).
//!
//! [`Lit`] wraps each video decoder: it reads the track's and the
//! container's when it opens, each key frame's as it's sent, hands the peak
//! to the software decoder (which converts some frames itself) and says it
//! on each picture that comes out without one.
//!
//! [`YuvImage::peak_luminance`]: crate::render::YuvImage::peak_luminance
//! [`MkvDemuxer::video_colour`]: oxideav_mkv::demux::MkvDemuxer::video_colour

use super::Source;
use super::mp4box;
use super::nal;
use super::player::{Coded, Decoded, FrameDecoder};
use crate::render::ExternalImage;
use crate::render::external::YuvTransfer;
use oxideav_core::CodecParameters;
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};

/// What a stream says of its light; 0 where it doesn't say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Light {
    /// MaxCLL and MaxFALL, in cd/m².
    pub(super) max_cll: u16,
    pub(super) max_fall: u16,
    /// The mastering display's peak and black, in 0.0001 cd/m².
    pub(super) mastering_max: u32,
    pub(super) mastering_min: u32,
}

impl Light {
    /// The peak a PQ picture of the stream is tone mapped from, in cd/m²:
    /// MaxCLL, else the mastering display's peak (rounded), else 0 (not
    /// said: the nominal 1000).
    pub(super) fn peak(self) -> u16 {
        if self.max_cll > 0 {
            self.max_cll
        } else {
            ((u64::from(self.mastering_max) + 5000) / 10000).min(u64::from(u16::MAX)) as u16
        }
    }

    /// These, with what `newer` says in their place.
    pub(super) fn or(self, newer: Light) -> Light {
        let pick16 = |old: u16, new: u16| if new > 0 { new } else { old };
        let pick32 = |old: u32, new: u32| if new > 0 { new } else { old };
        Light {
            max_cll: pick16(self.max_cll, newer.max_cll),
            max_fall: pick16(self.max_fall, newer.max_fall),
            mastering_max: pick32(self.mastering_max, newer.mastering_max),
            mastering_min: pick32(self.mastering_min, newer.mastering_min),
        }
    }

    /// Whether it says anything.
    pub(super) fn said(self) -> bool {
        self != Light::default()
    }

    /// What a track's configuration record says: an `hvcC`'s SEI arrays,
    /// an `av1C`'s configuration OBUs.
    pub(super) fn of_track(params: &CodecParameters) -> Light {
        let x = &params.extradata;
        match params.codec_id.as_str() {
            "hevc" | "h265" => nal::hvcc_units(x)
                .into_iter()
                .fold(Light::default(), |l, unit| l.or(hevc_unit(unit))),
            "av1" => av1_obus(super::records::av1_config_obus(x)),
            _ => Light::default(),
        }
    }

    /// What an MP4 track's sample entry says (its `clli` and `mdcv` boxes,
    /// or VP9's `CoLL` and `SmDm`).
    pub(super) fn of_mp4(track: &mp4box::Track) -> Light {
        Light::of_boxes(track.light)
    }

    /// What MP4's light boxes say: the content light level (MaxCLL,
    /// MaxFALL) and the mastering display's peak and black (0.0001 cd/m²).
    fn of_boxes(boxes: mp4box::LightBoxes) -> Light {
        let (max_cll, max_fall) = boxes.content.unwrap_or_default();
        let (mastering_max, mastering_min) = boxes.mastering.unwrap_or_default();
        Light {
            max_cll,
            max_fall,
            mastering_max,
            mastering_min,
        }
    }

    /// What a Matroska track's `Colour` says.
    pub(super) fn of_mkv(colour: &oxideav_mkv::demux::VideoColour) -> Light {
        let nits = |v: Option<u64>| v.map_or(0, |v| v.min(u64::from(u16::MAX)) as u16);
        // cd/m² as a float, to 0.0001 cd/m².
        let tenk = |v: Option<f64>| {
            v.filter(|v| v.is_finite() && *v > 0.0)
                .map_or(0, |v| (v * 10000.0).round().min(f64::from(u32::MAX)) as u32)
        };
        let m = colour.mastering_metadata();
        Light {
            max_cll: nits(colour.max_cll()),
            max_fall: nits(colour.max_fall()),
            mastering_max: tenk(m.and_then(|m| m.luminance_max())),
            mastering_min: tenk(m.and_then(|m| m.luminance_min())),
        }
    }
}

/// What the container of `source` (`"mp4"`, `"matroska"`, `"webm"`) says
/// of stream `stream`'s light: MP4's sample entry boxes, Matroska's
/// `Colour`. Read again from the source (the demuxers that play it don't
/// hand these on), so only where it matters: a stream of more than 8 bits,
/// or one its container says is PQ or HLG.
pub(super) fn of_container(
    source: &Source,
    container: &str,
    params: &CodecParameters,
    stream: u32,
) -> Light {
    let transfer = params.color_signal.transfer.code_point();
    if super::records::bit_depth(params) <= 8 && !matches!(transfer, 16 | 18) {
        return Light::default();
    }
    match container {
        "mp4" => {
            let traks = match source {
                Source::Bytes(b) => mp4box::child(b, b"moov").map(|m| mp4box::moov_tracks(m.body)),
                Source::File(p) => super::sound::file_moov(p).map(|m| mp4box::moov_tracks(&m)),
            };
            // (The demuxer numbers the tracks in order: taken where the
            // kinds agree.)
            traks
                .and_then(|t| t.into_iter().nth(stream as usize))
                .filter(|t| t.kind == mp4box::Kind::Video)
                .map_or_else(Light::default, |t| Light::of_mp4(&t))
        }
        "matroska" | "webm" => {
            let ctx = super::player::context();
            super::player::open_input(source)
                .ok()
                .and_then(|input| oxideav_mkv::demux::open_typed(input, &ctx.codecs).ok())
                .and_then(|mkv| mkv.video_colour(stream).map(Light::of_mkv))
                .unwrap_or_default()
        }
        _ => Light::default(),
    }
}

/// A NAL unit's payload without its emulation prevention bytes (the `03`
/// after two zero bytes).
fn rbsp(unit: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(unit.len());
    let mut zeros = 0;
    for &b in unit {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

/// What an HEVC NAL unit says: a prefix SEI's (type 39) light levels.
fn hevc_unit(unit: &[u8]) -> Light {
    match unit {
        [h, _, rest @ ..] if (h >> 1) & 0x3F == 39 => sei(&rbsp(rest)),
        _ => Light::default(),
    }
}

/// What an H.264 NAL unit says: an SEI's (type 6) light levels.
fn h264_unit(unit: &[u8]) -> Light {
    match unit {
        [h, rest @ ..] if h & 0x1F == 6 => sei(&rbsp(rest)),
        _ => Light::default(),
    }
}

/// The light levels an SEI RBSP's messages say (H.264 D.1, HEVC D.2: each
/// message's type and size in bytes of 255 and a last one, then its
/// payload): `mastering_display_colour_volume` (137: three primaries and
/// the white point, then the peak and the black in 0.0001 cd/m²) and
/// `content_light_level_info` (144: MaxCLL, MaxFALL).
fn sei(b: &[u8]) -> Light {
    let mut light = Light::default();
    let mut at = 0;
    // A number as SEI writes it: 255s, then the rest.
    let number = |at: &mut usize| -> Option<usize> {
        let mut n = 0usize;
        loop {
            let v = *b.get(*at)?;
            *at += 1;
            n += usize::from(v);
            if v != 0xFF {
                return Some(n);
            }
        }
    };
    // (The trailing bits, 0x80 and any zeros after, end it.)
    while at < b.len() && !(b[at] == 0x80 && b[at + 1..].iter().all(|&z| z == 0)) {
        let (Some(kind), Some(size)) = (number(&mut at), number(&mut at)) else {
            break;
        };
        let Some(payload) = b.get(at..at + size) else {
            break;
        };
        at += size;
        let be16 = |i: usize| u16::from_be_bytes([payload[i], payload[i + 1]]);
        let be32 = |i: usize| {
            u32::from_be_bytes([payload[i], payload[i + 1], payload[i + 2], payload[i + 3]])
        };
        match kind {
            137 if size >= 24 => {
                light.mastering_max = be32(16);
                light.mastering_min = be32(20);
            }
            144 if size >= 4 => {
                light.max_cll = be16(0);
                light.max_fall = be16(2);
            }
            _ => {}
        }
    }
    light
}

/// An unsigned LEB128 number (AV1's `leb128()`) at `*at`, moved past.
fn leb128(b: &[u8], at: &mut usize) -> Option<u64> {
    let mut n = 0u64;
    for i in 0..8 {
        let v = *b.get(*at)?;
        *at += 1;
        n |= u64::from(v & 0x7F) << (7 * i);
        if v & 0x80 == 0 {
            return Some(n);
        }
    }
    None
}

/// The light levels AV1 OBUs say (the low-overhead format's, as MP4 and
/// Matroska carry them): a metadata OBU's (type 5) `HDR_CLL` (1: MaxCLL,
/// MaxFALL) and `HDR_MDCV` (2: three primaries and the white point, then
/// the peak in 24.8 and the black in 18.14 fixed point cd/m²).
fn av1_obus(b: &[u8]) -> Light {
    let mut light = Light::default();
    let mut at = 0;
    while at < b.len() {
        let header = b[at];
        let kind = (header >> 3) & 0x0F;
        at += 1 + usize::from(header & 4 != 0);
        let size = if header & 2 != 0 {
            match leb128(b, &mut at) {
                Some(n) => n as usize,
                None => break,
            }
        } else {
            b.len().saturating_sub(at)
        };
        let Some(obu) = b.get(at..at.saturating_add(size)) else {
            break;
        };
        at += size;
        if kind != 5 {
            continue;
        }
        let mut p = 0;
        let Some(metadata) = leb128(obu, &mut p) else {
            continue;
        };
        let rest = &obu[p..];
        let be32 = |i: usize| Some(u32::from_be_bytes(rest.get(i..i + 4)?.try_into().ok()?));
        match metadata {
            1 if rest.len() >= 4 => {
                light.max_cll = u16::from_be_bytes([rest[0], rest[1]]);
                light.max_fall = u16::from_be_bytes([rest[2], rest[3]]);
            }
            2 => {
                if let (Some(max), Some(min)) = (be32(16), be32(20)) {
                    light.mastering_max =
                        (u64::from(max) * 10000 / 256).min(u64::from(u32::MAX)) as u32;
                    light.mastering_min = (u64::from(min) * 10000 / 16384) as u32;
                }
            }
            _ => {}
        }
    }
    light
}

/// How a codec's packets are read for light levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Units {
    /// HEVC's or H.264's NAL units, each led by its length in so many bytes.
    Hevc(usize),
    H264(usize),
    /// AV1's OBUs.
    Av1,
    /// Nothing to read (VP9, MPEG-2: their container says, if anything).
    None,
}

impl Units {
    fn of(params: &CodecParameters) -> Units {
        let x = &params.extradata;
        let len = |n: i32| usize::try_from(n).unwrap_or(4);
        match params.codec_id.as_str() {
            "hevc" | "h265" => nal::parse_hvcc(x).map_or(Units::None, |(_, n)| Units::Hevc(len(n))),
            "h264" => nal::parse_avcc(x).map_or(Units::None, |(_, n)| Units::H264(len(n))),
            "av1" => Units::Av1,
            _ => Units::None,
        }
    }

    /// What a packet says.
    fn read(self, data: &[u8]) -> Light {
        match self {
            Units::Hevc(n) => nal::split_units(data, n)
                .into_iter()
                .fold(Light::default(), |l, u| l.or(hevc_unit(u))),
            Units::H264(n) => nal::split_units(data, n)
                .into_iter()
                .fold(Light::default(), |l, u| l.or(h264_unit(u))),
            Units::Av1 => av1_obus(data),
            Units::None => Light::default(),
        }
    }
}

/// Say `peak` (cd/m²) on `image` where it's a PQ picture that says none
/// yet and nothing else holds it (a decoder's picture, just made).
pub(super) fn say_peak(image: &mut Arc<ExternalImage>, peak: u16) {
    if peak == 0 || image.yuv_transfer() != YuvTransfer::Pq || image.yuv_peak_luminance().is_some()
    {
        return;
    }
    if let Some(image) = Arc::get_mut(image) {
        image.set_peak_luminance(peak);
    }
}

/// A video decoder whose stream's light levels are read as it goes (see
/// the module's notes): the peak they say is put on each picture it gives
/// out and shared with the software decoder through `peak`.
pub(super) struct Lit {
    inner: Box<dyn FrameDecoder>,
    units: Units,
    light: Light,
    peak: Arc<AtomicU16>,
}

impl Lit {
    /// `inner`, decoding `params`' stream, whose track and container say
    /// `light`; `peak` the software decoder's to share.
    pub(super) fn new(
        inner: Box<dyn FrameDecoder>,
        params: &CodecParameters,
        light: Light,
        peak: Arc<AtomicU16>,
    ) -> Lit {
        peak.store(light.peak(), Ordering::Relaxed);
        Lit {
            inner,
            units: Units::of(params),
            light,
            peak,
        }
    }
}

impl FrameDecoder for Lit {
    fn send(&mut self, packet: Coded<'_>) -> Result<(), super::VideoError> {
        // (Light levels go with the random access points.)
        if packet.key {
            let said = self.units.read(packet.data);
            if said.said() {
                self.light = self.light.or(said);
                self.peak.store(self.light.peak(), Ordering::Relaxed);
            }
        }
        self.inner.send(packet)
    }

    fn receive(&mut self) -> Vec<Decoded> {
        let mut frames = self.inner.receive();
        let peak = self.peak.load(Ordering::Relaxed);
        for f in &mut frames {
            say_peak(&mut f.image, peak);
        }
        frames
    }

    fn flush(&mut self) -> Result<(), super::VideoError> {
        self.inner.flush()
    }

    fn reset(&mut self) -> Result<(), super::VideoError> {
        self.inner.reset()
    }

    fn reorder_depth(&self) -> usize {
        self.inner.reorder_depth()
    }

    fn name(&self) -> &'static str {
        self.inner.name()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SEI messages: the mastering display's peak and black (with an
    /// emulation prevention byte in them) and the content light level,
    /// each beside other messages, in HEVC's prefix SEI and H.264's SEI.
    #[test]
    fn sei_messages_say_the_light() {
        // An HEVC prefix SEI: a recovery point (6, 1 byte), the mastering
        // display (137, 24 bytes: primaries, white, 4000 and 0.005 cd/m²),
        // the light level (144: 1000, 400), the trailing bits.
        let mut mdcv = vec![0x33; 16];
        mdcv.extend(40_000_000u32.to_be_bytes());
        mdcv.extend(50u32.to_be_bytes());
        let mut payload = vec![6, 1, 0x80, 137, 24];
        payload.extend(&mdcv);
        payload.extend([144, 4, 0x03, 0xE8, 0x01, 0x90, 0x80]);
        // Escaped as a NAL unit: 00 00 0x inside gets a 03.
        let mut escaped = Vec::new();
        let mut zeros = 0;
        for &b in &payload {
            if zeros >= 2 && b <= 3 {
                escaped.push(3);
                zeros = 0;
            }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            escaped.push(b);
        }
        assert!(escaped.len() > payload.len(), "the black's zeros escaped");
        assert_eq!(rbsp(&escaped), payload);
        let want = Light {
            max_cll: 1000,
            max_fall: 400,
            mastering_max: 40_000_000,
            mastering_min: 50,
        };
        let hevc = [vec![39 << 1, 1], escaped.clone()].concat();
        assert_eq!(hevc_unit(&hevc), want);
        let h264 = [vec![6], escaped].concat();
        assert_eq!(h264_unit(&h264), want);
        // MaxCLL first, else the mastering display's peak.
        assert_eq!(want.peak(), 1000);
        let mastering = Light { max_cll: 0, ..want };
        assert_eq!(mastering.peak(), 4000);
        assert_eq!(Light::default().peak(), 0);
        // Other units say nothing: a slice, a suffix SEI, a short one.
        assert_eq!(hevc_unit(&[1 << 1, 1, 0x80]), Light::default());
        assert_eq!(
            hevc_unit(&[40 << 1, 1, 144, 4, 3, 0xE8, 1, 0x90]),
            Light::default()
        );
        assert_eq!(hevc_unit(&[39 << 1]), Light::default());
        // A message cut short says nothing, and stops the reading.
        assert_eq!(sei(&[144, 4, 0x03]), Light::default());
    }

    /// AV1's metadata OBUs: the content light level, and the mastering
    /// display's peak in 24.8 and black in 18.14 fixed point; other OBUs
    /// and other metadata say nothing.
    #[test]
    fn av1_metadata_says_the_light() {
        let obu = |kind: u8, body: &[u8]| {
            let mut o = vec![(kind << 3) | 2, body.len() as u8];
            o.extend(body);
            o
        };
        let mut mdcv = vec![2]; // HDR_MDCV
        mdcv.extend([0x44; 16]);
        mdcv.extend((600u32 << 8).to_be_bytes());
        mdcv.extend((16384u32 / 100).to_be_bytes()); // 0.01 cd/m²
        let unit = [
            obu(1, &[0x0A, 0x0B]),             // a sequence header
            obu(5, &[1, 0x02, 0x58, 0, 0x64]), // HDR_CLL: 600, 100
            obu(5, &mdcv),
            obu(5, &[4, 1, 2, 3]), // a timecode
            obu(6, &[0; 3]),       // a frame
        ]
        .concat();
        let light = av1_obus(&unit);
        assert_eq!((light.max_cll, light.max_fall), (600, 100));
        assert_eq!(light.mastering_max, 6_000_000);
        assert!(light.mastering_min.abs_diff(100) <= 1, "{light:?}");
        assert_eq!(Units::Av1.read(&unit), light);
        assert_eq!(av1_obus(&obu(6, &[0; 3])), Light::default());
        // A size past the end stops the reading.
        assert_eq!(av1_obus(&[(5 << 3) | 2, 9, 1, 0]), Light::default());
    }

    /// MP4's sample entry boxes, through `mp4box`: `clli` and `mdcv`, and
    /// VP9's full boxes `CoLL` and `SmDm` (its peak in 24.8 fixed point).
    #[test]
    fn mp4_boxes_say_the_light() {
        let b = |kind: &[u8; 4], body: &[u8]| {
            let mut o = ((body.len() + 8) as u32).to_be_bytes().to_vec();
            o.extend(kind);
            o.extend(body);
            o
        };
        let mut mdcv = vec![0x11; 16];
        mdcv.extend(10_000_000u32.to_be_bytes());
        mdcv.extend(500u32.to_be_bytes());
        let children = [b(b"clli", &[0x02, 0x58, 0, 0x64]), b(b"mdcv", &mdcv)].concat();
        let light = Light::of_boxes(mp4box::light_boxes(&children));
        assert_eq!(
            light,
            Light {
                max_cll: 600,
                max_fall: 100,
                mastering_max: 10_000_000,
                mastering_min: 500,
            }
        );
        let mut smdm = vec![0, 0, 0, 0];
        smdm.extend([0x22; 16]);
        smdm.extend((4000u32 << 8).to_be_bytes());
        smdm.extend((16384u32 / 200).to_be_bytes());
        let vp9 = [
            b(b"CoLL", &[0, 0, 0, 0, 0x03, 0xE8, 0x01, 0x90]),
            b(b"SmDm", &smdm),
        ]
        .concat();
        let boxes = mp4box::light_boxes(&vp9);
        assert_eq!(boxes.content, Some((1000, 400)));
        let (max, min) = boxes.mastering.unwrap();
        assert_eq!(max, 40_000_000);
        assert!(min.abs_diff(50) <= 1, "{min}");
        assert_eq!(mp4box::light_boxes(&[]), mp4box::LightBoxes::default());
    }

    /// Matroska's `Colour` as oxideav-mkv's demuxer reads it: a file made
    /// by its muxer with MaxCLL and a mastering display says them back.
    #[test]
    fn a_matroska_colour_says_the_light() {
        use oxideav_core::{CodecId, Muxer, StreamInfo, TimeBase};
        use oxideav_mkv::mux::{MkvMasteringMetadata, MkvMuxer, MkvVideoColour};
        use std::io::{Cursor, Seek, SeekFrom, Write};
        use std::sync::Mutex;
        /// A buffer the muxer writes and the test reads after.
        #[derive(Clone, Default)]
        struct Shared(Arc<Mutex<Cursor<Vec<u8>>>>);
        impl Write for Shared {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().write(b)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        impl Seek for Shared {
            fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
                self.0.lock().unwrap().seek(to)
            }
        }
        let mut params = CodecParameters::video(CodecId::new("vp9"));
        params.width = Some(64);
        params.height = Some(48);
        let stream = StreamInfo {
            index: 0,
            time_base: TimeBase::new(1, 1000),
            duration: None,
            start_time: Some(0),
            params,
        };
        let out = Shared::default();
        let mut mux = MkvMuxer::new_matroska(Box::new(out.clone()), &[stream]).unwrap();
        mux.set_video_colour(
            0,
            MkvVideoColour {
                max_cll: Some(750),
                max_fall: Some(200),
                mastering_metadata: Some(MkvMasteringMetadata {
                    luminance_max: Some(1500.0),
                    luminance_min: Some(0.005),
                    ..MkvMasteringMetadata::default()
                }),
                ..MkvVideoColour::default()
            },
        )
        .unwrap();
        mux.write_header().unwrap();
        mux.write_trailer().unwrap();
        drop(mux);
        let bytes = out.0.lock().unwrap().get_ref().clone();
        let ctx = super::super::player::context();
        let input = Box::new(Cursor::new(bytes));
        let mkv = oxideav_mkv::demux::open_typed(input, &ctx.codecs).unwrap();
        let light = Light::of_mkv(mkv.video_colour(0).unwrap());
        assert_eq!(
            light,
            Light {
                max_cll: 750,
                max_fall: 200,
                mastering_max: 15_000_000,
                mastering_min: 50,
            }
        );
    }

    /// The committed HDR10 clip (`gray-pq-hevc10-cll.mp4`: x265 told of a
    /// 4000 cd/m² mastering display and a MaxCLL of 1000) says its light in
    /// its `hvcC`'s SEI arrays and in its first key frame: MaxCLL 1000,
    /// MaxFALL 400, the display's 4000 and 0.005 cd/m². Its peak is MaxCLL's
    /// 1000, not the display's 4000.
    ///
    /// Made with ffmpeg 9 and x265 4 from `gray.yuv`, three 64×48 frames
    /// of 10-bit limited-range grays 509, 573 and 723 (PQ's 100, 203 and
    /// 1000 cd/m²) in stripes 24, 24 and 16 wide, chroma neutral (as
    /// `gray-pq-hevc10.mp4`), with `info=0` to leave x265's own SEI out:
    ///
    /// ```text
    /// ffmpeg -color_primaries bt2020 -color_trc smpte2084 -colorspace bt2020nc \
    ///   -color_range tv -f rawvideo -pix_fmt yuv420p10le -s 64x48 -r 10 -i gray.yuv \
    ///   -c:v libx265 -profile:v main10 -pix_fmt yuv420p10le -x265-params \
    ///   "qp=4:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc:range=limited:\
    ///   master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(40000000,50):\
    ///   max-cll=1000,400:info=0" -tag:v hvc1 -movflags +write_colr gray-pq-hevc10-cll.mp4
    /// ```
    #[test]
    fn the_hdr10_clip_says_its_light() {
        use oxideav_core::{Error, MediaType};
        let clip: &[u8] = include_bytes!("testdata/gray-pq-hevc10-cll.mp4");
        let source = Source::Bytes(clip.into());
        let (mut demuxer, container) = super::super::player::open_demuxer(&source).unwrap();
        let info = demuxer
            .streams()
            .iter()
            .find(|s| s.params.media_type == MediaType::Video)
            .unwrap()
            .clone();
        let want = Light {
            max_cll: 1000,
            max_fall: 400,
            mastering_max: 40_000_000,
            mastering_min: 50,
        };
        assert_eq!(Light::of_track(&info.params), want, "its hvcC");
        assert_eq!(want.peak(), 1000);
        assert_eq!(super::super::records::bit_depth(&info.params), 10);
        // No `mdcv` or `clli` box: the container says nothing.
        assert_eq!(
            of_container(&source, container, &info.params, info.index),
            Light::default()
        );
        let units = Units::of(&info.params);
        assert_eq!(units, Units::Hevc(4));
        let mut keys = 0;
        loop {
            match demuxer.next_packet() {
                Ok(p) if p.flags.keyframe => {
                    assert_eq!(units.read(&p.data), want, "key frame {keys}");
                    keys += 1;
                }
                Ok(p) => assert!(!units.read(&p.data).said()),
                Err(Error::Eof) => break,
                Err(e) => panic!("{e}"),
            }
        }
        assert!(keys >= 1);
    }

    /// The HDR10 clip played (decoded here): every picture says the peak
    /// its stream does, 1000 cd/m²; the clip that says none, none (the
    /// nominal 1000 then).
    #[cfg(feature = "hevc")]
    #[test]
    fn the_hdr10_clips_pictures_say_its_peak() {
        use super::super::player::Stream;
        for (clip, want) in [
            (
                &include_bytes!("testdata/gray-pq-hevc10-cll.mp4")[..],
                Some(1000),
            ),
            (&include_bytes!("testdata/gray-pq-hevc10.mp4")[..], None),
        ] {
            let mut s = Stream::open(Source::Bytes(clip.into()), false).unwrap();
            let mut frames = 0;
            while let Some(f) = s.next().unwrap() {
                assert_eq!(f.image.yuv_transfer(), YuvTransfer::Pq);
                assert_eq!(f.image.yuv_peak_luminance(), want, "frame {frames}");
                let yuv = f.image.yuv_image().unwrap();
                assert_eq!(yuv.yuv_peak_luminance(), want, "frame {frames}'s picture");
                frames += 1;
            }
            assert_eq!(frames, 3);
        }
    }

    /// A decoder's pictures say the stream's peak once it's known, the
    /// track's at once: a PQ picture that says none takes it, one that says
    /// its own keeps it, an SDR one is left as it is; the software decoder
    /// shares it.
    #[test]
    fn a_decoders_pictures_say_the_streams_peak() {
        use crate::geometry::PhysicalSize;
        use crate::render::{YuvFormat, YuvImage};
        use std::time::Duration;
        /// A decoder giving out the pictures it holds.
        struct Holding(Vec<Arc<ExternalImage>>);
        impl FrameDecoder for Holding {
            fn send(&mut self, _: Coded<'_>) -> Result<(), super::super::VideoError> {
                Ok(())
            }
            fn receive(&mut self) -> Vec<Decoded> {
                self.0
                    .drain(..)
                    .map(|image| Decoded {
                        time: Duration::ZERO,
                        image,
                    })
                    .collect()
            }
            fn flush(&mut self) -> Result<(), super::super::VideoError> {
                Ok(())
            }
            fn reset(&mut self) -> Result<(), super::super::VideoError> {
                Ok(())
            }
            fn reorder_depth(&self) -> usize {
                0
            }
            fn name(&self) -> &'static str {
                "holding"
            }
        }
        let picture = |transfer, peak| {
            let image = YuvImage::new(YuvFormat::I420, PhysicalSize::new(2, 2))
                .transfer(transfer)
                .peak_luminance(peak);
            Arc::new(ExternalImage::from_yuv(Arc::new(image)))
        };
        let pictures = vec![
            picture(YuvTransfer::Pq, 0),
            picture(YuvTransfer::Pq, 300),
            picture(YuvTransfer::Sdr, 0),
        ];
        let mut params = CodecParameters::video(oxideav_core::CodecId::new("hevc"));
        params.extradata = vec![0; 23];
        params.extradata[0] = 1;
        params.extradata[21] = 3;
        let peak = Arc::new(AtomicU16::new(0));
        let track = Light {
            mastering_max: 6_000_000,
            ..Light::default()
        };
        let mut lit = Lit::new(Box::new(Holding(pictures)), &params, track, peak.clone());
        assert_eq!(peak.load(Ordering::Relaxed), 600, "the track's, at once");
        // A key frame's SEI: MaxCLL 800.
        let sei = [0, 0, 0, 8, 39 << 1, 1, 144, 4, 0x03, 0x20, 0, 0x64];
        lit.send(Coded {
            data: &sei,
            pts: None,
            key: true,
        })
        .unwrap();
        assert_eq!(
            peak.load(Ordering::Relaxed),
            800,
            "MaxCLL over the display's"
        );
        let out = lit.receive();
        let said: Vec<_> = out.iter().map(|d| d.image.yuv_peak_luminance()).collect();
        assert_eq!(said, [Some(800), Some(300), None]);
        // The picture it is says it too.
        let yuv = out[0].image.yuv_image().unwrap();
        assert_eq!(yuv.yuv_peak_luminance(), Some(800));
        assert_eq!(lit.name(), "holding");
    }
}
