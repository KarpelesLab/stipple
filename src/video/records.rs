//! AV1 and VP9 as the platforms' decoders take them: the configuration
//! records (`av1C`, `vpcC`) from what the containers give, VP9's profile
//! and bit depth from the track's pixel format, and AV1's temporal units
//! framed for a decoder of the low-overhead bitstream format.

use oxideav_core::{CodecParameters, ColorRange, PixelFormat};

/// An `AV1CodecConfigurationRecord` (MP4's `av1C` box, Matroska's
/// `CodecPrivate`), where `extradata` is one: its marker and version
/// (`0x81`), three bytes of profile, level and layout, then the
/// configuration OBUs (the sequence header).
#[cfg_attr(
    not(any(target_os = "macos", target_os = "ios", target_os = "android")),
    allow(dead_code)
)]
pub(super) fn av1c(extradata: &[u8]) -> Option<&[u8]> {
    (extradata.len() >= 4 && extradata[0] == 0x81).then_some(extradata)
}

/// An AV1 configuration's OBUs: an `av1C` record's (after its 4 bytes),
/// or the bytes as they are.
#[cfg_attr(
    not(any(target_os = "linux", target_os = "windows", test)),
    allow(dead_code)
)]
pub(super) fn av1_config_obus(extradata: &[u8]) -> &[u8] {
    match extradata {
        [0x81, _, _, _, rest @ ..] => rest,
        other => other,
    }
}

/// AV1's temporal delimiter OBU (type 2, its size field saying 0): what
/// starts each temporal unit outside a container (MP4 and Matroska leave
/// it out).
const TEMPORAL_DELIMITER: [u8; 2] = [0x12, 0x00];

/// A temporal unit as a decoder of AV1's low-overhead bitstream format
/// (section 5) takes it: a temporal delimiter, then `obus` (the
/// configuration's sequence header, given before the first unit and again
/// after a seek; empty otherwise), then the unit's own OBUs (without the
/// delimiter it may start with).
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
pub(super) fn av1_unit(data: &[u8], obus: &[u8]) -> Vec<u8> {
    let data = data.strip_prefix(&TEMPORAL_DELIMITER[..]).unwrap_or(data);
    let mut out = Vec::with_capacity(TEMPORAL_DELIMITER.len() + obus.len() + data.len());
    out.extend_from_slice(&TEMPORAL_DELIMITER);
    out.extend_from_slice(obus);
    out.extend_from_slice(data);
    out
}

/// What a VP9 stream is: its profile (0 to 3), bit depth (8, 10, 12) and
/// `vpcC` chroma subsampling (0: 4:2:0, 2: 4:2:2, 3: 4:4:4 and 4:4:0).
#[cfg_attr(
    not(any(target_os = "macos", target_os = "ios", target_os = "linux", test)),
    allow(dead_code)
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Vp9Layout {
    pub(super) profile: u8,
    pub(super) bit_depth: u8,
    pub(super) chroma: u8,
}

/// The layout of a VP9 stream decoded to `format` (the track's pixel
/// format, which the demuxers read from the first key frame's header);
/// profile 0 (8-bit 4:2:0) where it's unknown.
#[cfg_attr(
    not(any(target_os = "macos", target_os = "ios", target_os = "linux", test)),
    allow(dead_code)
)]
pub(super) fn vp9_layout(format: Option<PixelFormat>) -> Vp9Layout {
    use PixelFormat as F;
    let bit_depth = match format {
        Some(F::Yuv420P10Le | F::Yuv422P10Le | F::Yuv444P10Le | F::Yuv440P10Le | F::Gbrp10Le) => 10,
        Some(F::Yuv420P12Le | F::Yuv422P12Le | F::Yuv444P12Le | F::Yuv440P12Le | F::Gbrp12Le) => 12,
        _ => 8,
    };
    let chroma = match format {
        // RGB: profile 1 or 3, its planes whole.
        Some(f) if f.is_rgb() => 3,
        Some(f) => match f.chroma_subsampling() {
            None | Some((1, 1)) => 0,
            Some((1, 0)) => 2,
            Some(_) => 3,
        },
        None => 0,
    };
    let profile = match (bit_depth, chroma) {
        (8, 0) => 0,
        (8, _) => 1,
        (_, 0) => 2,
        _ => 3,
    };
    Vp9Layout {
        profile,
        bit_depth,
        chroma,
    }
}

/// A `vpcC` box's payload for a VP9 track (version 1: its version and
/// flags, then the `VPCodecConfigurationRecord`): MP4's as it is, else
/// made from what the track says (Matroska's `CodecPrivate` is a list of
/// features, often empty: its profile, level and bit depth are taken
/// where it has them): the layout from the pixel format, the level from
/// the picture's size, the colors from its signal.
#[cfg_attr(
    not(any(target_os = "macos", target_os = "ios", test)),
    allow(dead_code)
)]
pub(super) fn vpcc(params: &CodecParameters) -> Vec<u8> {
    let x = &params.extradata;
    if x.len() >= 12 && x[..4] == [1, 0, 0, 0] {
        return x.clone();
    }
    let mut layout = vp9_layout(params.pixel_format);
    let (w, h) = (params.width.unwrap_or(0), params.height.unwrap_or(0));
    let mut level = vp9_level(u64::from(w) * u64::from(h));
    // Matroska's features: an ID, a length, the value.
    let mut at = 0;
    while let (Some(&id), Some(&len)) = (x.get(at), x.get(at + 1)) {
        let value = x.get(at + 2..at + 2 + usize::from(len));
        match (id, value) {
            (1, Some(&[p])) if p <= 3 => layout.profile = p,
            (2, Some(&[l])) if l > 0 => level = l,
            (3, Some(&[d])) if matches!(d, 8 | 10 | 12) => layout.bit_depth = d,
            _ => {}
        }
        at += 2 + usize::from(len);
    }
    let signal = params.color_signal;
    let full = u8::from(signal.range == ColorRange::Full);
    vec![
        1,
        0,
        0,
        0,
        layout.profile,
        level,
        layout.bit_depth << 4 | layout.chroma << 1 | full,
        signal.primaries.0,
        signal.transfer.0,
        signal.matrix.0,
        // No codec initialization data.
        0,
        0,
    ]
}

/// The bits a sample of a stream's luma has (8, 10 or 12), as far as what
/// the container gives says: its pixel format where the demuxer says it,
/// else its configuration record (`hvcC`'s `bitDepthLumaMinus8`, `av1C`'s
/// `high_bitdepth` and `twelve_bit`, `vpcC`'s bit depth, an `avcC`'s High
/// profile extension); 8 where nothing says otherwise.
#[cfg_attr(
    not(any(target_os = "macos", target_os = "ios", test)),
    allow(dead_code)
)]
pub(super) fn bit_depth(params: &CodecParameters) -> u8 {
    use PixelFormat as F;
    match params.pixel_format {
        Some(
            F::Yuv420P10Le
            | F::Yuv422P10Le
            | F::Yuv444P10Le
            | F::Yuv440P10Le
            | F::Gray10Le
            | F::Gbrp10Le,
        ) => return 10,
        Some(
            F::Yuv420P12Le
            | F::Yuv422P12Le
            | F::Yuv444P12Le
            | F::Yuv440P12Le
            | F::Gray12Le
            | F::Gbrp12Le,
        ) => return 12,
        Some(_) => return 8,
        None => {}
    }
    let x = &params.extradata;
    let depth = match params.codec_id.as_str() {
        // configurationVersion 1, then 16 bytes before the luma's depth.
        "hevc" | "h265" if x.len() >= 23 && x[0] == 1 => Some((x[17] & 7) + 8),
        "av1" => av1c(x).map(|r| match (r[2] & 0x40 != 0, r[2] & 0x20 != 0) {
            (true, true) => 12,
            (true, false) => 10,
            _ => 8,
        }),
        "vp9" => vpcc(params).get(6).map(|b| b >> 4),
        "h264" => avcc_depth(x),
        _ => None,
    };
    depth.filter(|d| matches!(d, 8..=12)).unwrap_or(8)
}

/// The luma's depth an `avcC` record's High profile extension says (after
/// its parameter sets: the chroma format, then `bit_depth_luma_minus8`).
fn avcc_depth(r: &[u8]) -> Option<u8> {
    if r.first() != Some(&1) || !matches!(r.get(1)?, 100 | 110 | 122 | 144) {
        return None;
    }
    let mut at = 5;
    // The SPSs (a count in five bits), then the PPSs (in eight).
    for mask in [0x1F, 0xFF] {
        let n = r.get(at)? & mask;
        at += 1;
        for _ in 0..n {
            let len = usize::from(u16::from_be_bytes([*r.get(at)?, *r.get(at + 1)?]));
            at += 2 + len;
        }
    }
    Some((r.get(at + 1)? & 7) + 8)
}

/// The lowest VP9 level (as `vpcC` writes it: 10 for 1, 41 for 4.1) whose
/// pictures are `samples` luma samples or more, at its higher rate.
fn vp9_level(samples: u64) -> u8 {
    const LEVELS: [(u64, u8); 8] = [
        (36_864, 10),
        (73_728, 11),
        (122_880, 20),
        (245_760, 21),
        (552_960, 30),
        (983_040, 31),
        (2_228_224, 41),
        (8_912_896, 51),
    ];
    LEVELS
        .iter()
        .find(|&&(max, _)| samples <= max)
        .map_or(61, |&(_, level)| level)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxideav_core::{CodecId, ColorSignal};

    #[test]
    fn an_av1_configuration_gives_its_record_and_obus() {
        // av1C: marker and version, profile and level, flags, no delay;
        // then a sequence header OBU.
        let av1c_record = [0x81, 0x00, 0x0c, 0x00, 0x0a, 0x0b, 0x00];
        assert_eq!(av1c(&av1c_record), Some(&av1c_record[..]));
        assert_eq!(av1_config_obus(&av1c_record), &[0x0a, 0x0b, 0x00]);
        // Bare OBUs are no record, and are the OBUs.
        assert_eq!(av1c(&[0x0a, 0x0b]), None);
        assert_eq!(av1_config_obus(&[0x0a, 0x0b]), &[0x0a, 0x0b]);
    }

    /// A stream's depth: its pixel format, else its record's; 8 where
    /// neither says.
    #[test]
    fn a_streams_bit_depth_comes_from_its_format_or_its_record() {
        let with = |codec: &str, extradata: Vec<u8>, format: Option<PixelFormat>| {
            let mut p = CodecParameters::video(CodecId::new(codec));
            p.extradata = extradata;
            p.pixel_format = format;
            bit_depth(&p)
        };
        assert_eq!(with("hevc", vec![], Some(PixelFormat::Yuv420P10Le)), 10);
        assert_eq!(with("hevc", vec![], Some(PixelFormat::Yuv444P12Le)), 12);
        assert_eq!(with("hevc", vec![], Some(PixelFormat::Yuv420P)), 8);
        assert_eq!(with("hevc", vec![], None), 8, "nothing says: 8");
        // hvcC: Main 10's bitDepthLumaMinus8 of 2 (its reserved bits set).
        let mut hvcc = vec![0u8; 23];
        hvcc[0] = 1;
        hvcc[17] = 0xF8 | 2;
        assert_eq!(with("hevc", hvcc.clone(), None), 10);
        hvcc[17] = 0xF8;
        assert_eq!(with("h265", hvcc, None), 8);
        // av1C: high_bitdepth, and twelve_bit.
        assert_eq!(with("av1", vec![0x81, 0x00, 0x40, 0x00], None), 10);
        assert_eq!(with("av1", vec![0x81, 0x00, 0x60, 0x00], None), 12);
        assert_eq!(with("av1", vec![0x81, 0x00, 0x0c, 0x00], None), 8);
        // vpcC: profile 2, 10 bits.
        let vpcc_record = vec![1, 0, 0, 0, 2, 31, 0xA0, 9, 16, 9, 0, 0];
        assert_eq!(with("vp9", vpcc_record, None), 10);
        // avcC, High 10: one SPS and one PPS, then the chroma format and
        // bit_depth_luma_minus8 2.
        let avcc = vec![
            1, 110, 0, 30, 0xFF, 0xE1, 0, 2, 0x67, 0x6E, 1, 0, 1, 0x68, 0xFD, 0xFA, 0xF8,
        ];
        assert_eq!(with("h264", avcc, None), 10);
        let main = vec![1, 77, 0, 30, 0xFF, 0xE1, 0, 2, 0x67, 0x4D, 1, 0, 1, 0x68];
        assert_eq!(with("h264", main, None), 8);
    }

    #[test]
    fn an_av1_unit_is_led_by_a_temporal_delimiter_once() {
        let frame = [0x32, 0x01, 0xaa];
        assert_eq!(
            av1_unit(&frame, &[0x0a, 0x00]),
            [0x12, 0x00, 0x0a, 0x00, 0x32, 0x01, 0xaa]
        );
        // A unit that has its delimiter keeps one.
        assert_eq!(
            av1_unit(&[0x12, 0x00, 0x32, 0x01, 0xaa], &[]),
            [0x12, 0x00, 0x32, 0x01, 0xaa]
        );
    }

    #[test]
    fn vp9_layouts_follow_the_pixel_format() {
        let of = |f| {
            let l = vp9_layout(Some(f));
            (l.profile, l.bit_depth, l.chroma)
        };
        assert_eq!(of(PixelFormat::Yuv420P), (0, 8, 0));
        assert_eq!(of(PixelFormat::Yuv444P), (1, 8, 3));
        assert_eq!(of(PixelFormat::Yuv422P), (1, 8, 2));
        assert_eq!(of(PixelFormat::Yuv420P10Le), (2, 10, 0));
        assert_eq!(of(PixelFormat::Yuv444P12Le), (3, 12, 3));
        assert_eq!(vp9_layout(None).profile, 0);
    }

    fn vp9_params(extradata: Vec<u8>, w: u32, h: u32) -> CodecParameters {
        let mut p = CodecParameters::video(CodecId::new("vp9"));
        p.extradata = extradata;
        p.width = Some(w);
        p.height = Some(h);
        p
    }

    #[test]
    fn a_vpcc_record_is_mp4s_or_made_from_the_track() {
        // MP4's box payload, as it is.
        let mp4 = vec![1, 0, 0, 0, 0, 31, 0x80, 1, 1, 1, 0, 0];
        assert_eq!(vpcc(&vp9_params(mp4.clone(), 1280, 720)), mp4);

        // Matroska's (no CodecPrivate): profile 0, 8 bits, 4:2:0, the
        // level from the size, BT.709 limited range from the signal.
        let mut p = vp9_params(Vec::new(), 1920, 1080);
        p.pixel_format = Some(PixelFormat::Yuv420P);
        p.color_signal = ColorSignal::from_code_points(1, 1, 1, false);
        assert_eq!(vpcc(&p), [1, 0, 0, 0, 0, 41, 0x80, 1, 1, 1, 0, 0]);

        // 10 bits from the pixel format, full range; the level from
        // Matroska's features (ID 2, one byte).
        let mut p = vp9_params(vec![2, 1, 50], 160, 120);
        p.pixel_format = Some(PixelFormat::Yuv420P10Le);
        p.color_signal = ColorSignal::from_code_points(9, 16, 9, true);
        assert_eq!(vpcc(&p), [1, 0, 0, 0, 2, 50, 0xa1, 9, 16, 9, 0, 0]);
    }

    #[test]
    fn vp9_levels_follow_the_picture_size() {
        assert_eq!(vp9_level(160 * 120), 10);
        assert_eq!(vp9_level(640 * 360), 21);
        assert_eq!(vp9_level(1280 * 720), 31);
        assert_eq!(vp9_level(3840 * 2160), 51);
        assert_eq!(vp9_level(7680 * 4320), 61);
    }
}
