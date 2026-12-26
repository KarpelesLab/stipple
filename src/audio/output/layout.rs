//! What each output API says of its device's speakers, read into
//! [`Speakers`]: plain data in, so it's tested everywhere, whatever the
//! platform. `None` where it says nothing the mixer can use (no more than
//! two channels, no front left and right, more than eight, a layout this
//! doesn't know): the output then plays in stereo.

use crate::audio::downmix::{MAX_CHANNELS, Order, Speakers};
use oxideav_core::ChannelPosition;

/// `kAudioChannelLayoutTag_UseChannelDescriptions`.
const CA_USE_DESCRIPTIONS: u32 = 0;
/// `kAudioChannelLayoutTag_UseChannelBitmap`.
const CA_USE_BITMAP: u32 = 1 << 16;

/// The speaker of a Core Audio channel label (`kAudioChannelLabel_*`).
fn core_audio_label(label: u32) -> Option<ChannelPosition> {
    use ChannelPosition::*;
    Some(match label {
        1 | 38 => FrontLeft,
        2 | 39 => FrontRight,
        3 => FrontCenter,
        4 => LowFrequency,
        // Left and right surround (5.1's, and 7.1's sides), and the
        // direct ones.
        5 | 10 => SideLeft,
        6 | 11 => SideRight,
        7 => FrontLeftOfCenter,
        8 => FrontRightOfCenter,
        9 => BackCenter,
        12 => TopCenter,
        13 => TopFrontLeft,
        14 => TopFrontCenter,
        15 => TopFrontRight,
        16 => TopBackLeft,
        17 => TopBackCenter,
        18 => TopBackRight,
        // Rear surround: 7.1's back pair.
        33 => BackLeft,
        34 => BackRight,
        35 => WideLeft,
        36 => WideRight,
        37 => LowFrequency2,
        _ => return None,
    })
}

/// The channels of a Core Audio layout tag other than the two that say
/// to look elsewhere, as labels: the MPEG layouts and a few more.
fn core_audio_tag(tag: u32) -> Option<&'static [u32]> {
    // (L 1, R 2, C 3, LFE 4, Ls 5, Rs 6, Lc 7, Rc 8, Cs 9, Rls 33, Rrs 34)
    Some(match tag {
        t if t == (101 << 16) | 2 || t == (102 << 16) | 2 => &[1, 2],
        t if t == (108 << 16) | 4 => &[1, 2, 5, 6],
        t if t == (113 << 16) | 3 => &[1, 2, 3],
        t if t == (114 << 16) | 3 => &[3, 1, 2],
        t if t == (115 << 16) | 4 => &[1, 2, 3, 9],
        t if t == (116 << 16) | 4 => &[3, 1, 2, 9],
        t if t == (117 << 16) | 5 => &[1, 2, 3, 5, 6],
        t if t == (118 << 16) | 5 => &[1, 2, 5, 6, 3],
        t if t == (119 << 16) | 5 => &[1, 3, 2, 5, 6],
        t if t == (120 << 16) | 5 => &[3, 1, 2, 5, 6],
        t if t == (121 << 16) | 6 => &[1, 2, 3, 4, 5, 6],
        t if t == (122 << 16) | 6 => &[1, 2, 5, 6, 3, 4],
        t if t == (123 << 16) | 6 => &[1, 3, 2, 5, 6, 4],
        t if t == (124 << 16) | 6 => &[3, 1, 2, 5, 6, 4],
        t if t == (125 << 16) | 7 => &[1, 2, 3, 4, 5, 6, 9],
        t if t == (126 << 16) | 8 => &[1, 2, 3, 4, 5, 6, 7, 8],
        t if t == (127 << 16) | 8 => &[3, 7, 8, 1, 2, 5, 6, 4],
        t if t == (128 << 16) | 8 => &[1, 2, 3, 4, 5, 6, 33, 34],
        _ => return None,
    })
}

/// Channels at `at`, those after the last one known dropped (a device's
/// unused channels), as an output's; `None` unless that's more than two
/// with a front left and right among them.
fn output(mut at: Vec<Option<ChannelPosition>>) -> Option<Speakers> {
    while at.last().is_some_and(Option::is_none) {
        at.pop();
    }
    let s = Speakers::new(&at)?;
    (s.len() > 2 && s.output() == s).then_some(s)
}

/// A Core Audio `AudioChannelLayout`, as its bytes (macOS: the device's
/// `kAudioDevicePropertyPreferredChannelLayout`): its tag, its bitmap,
/// and its channel descriptions (label, flags, three coordinates each),
/// in the device's channel order.
#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
pub(crate) fn core_audio(bytes: &[u8]) -> Option<Speakers> {
    let u32_at = |at: usize| -> Option<u32> {
        Some(u32::from_ne_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
    };
    let tag = u32_at(0)?;
    let labels: Vec<u32> = match tag {
        CA_USE_DESCRIPTIONS => {
            let n = u32_at(8)? as usize;
            if n > 64 {
                return None;
            }
            (0..n).map(|i| u32_at(12 + 20 * i)).collect::<Option<_>>()?
        }
        CA_USE_BITMAP => {
            let bitmap = u32_at(4)?;
            // Bit `b` is label `b + 1`, for the first eighteen.
            (0..18)
                .filter(|b| bitmap & (1 << b) != 0)
                .map(|b| b + 1)
                .collect()
        }
        tag => core_audio_tag(tag)?.to_vec(),
    };
    output(labels.into_iter().map(core_audio_label).collect())
}

/// An iOS audio route's channels (`AVAudioSession`): the `count` it gives
/// (`outputNumberOfChannels`), named in order by the labels of its
/// outputs' channels (each port's `channels`, an
/// `AVAudioSessionChannelDescription`'s `channelLabel`: Core Audio's).
/// Channels it doesn't label stand nowhere known.
#[cfg_attr(not(any(test, target_os = "ios")), allow(dead_code))]
pub(crate) fn ios_route(count: isize, labels: &[u32]) -> Option<Speakers> {
    let count = usize::try_from(count).ok()?;
    if count <= 2 {
        return None;
    }
    let at = (0..count)
        .map(|i| labels.get(i).and_then(|&l| core_audio_label(l)))
        .collect();
    output(at)
}

/// A Windows mix format (`IAudioClient::GetMixFormat`'s `WAVEFORMATEX`),
/// as its bytes: a `WAVEFORMATEXTENSIBLE`'s channel mask says where its
/// channels stand.
#[cfg_attr(not(any(test, target_os = "windows")), allow(dead_code))]
pub(crate) fn wave_format(bytes: &[u8]) -> Option<Speakers> {
    let u16_at = |at: usize| -> Option<u16> {
        Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
    };
    let tag = u16_at(0)?;
    let channels = usize::from(u16_at(2)?);
    // WAVE_FORMAT_EXTENSIBLE, with its 22 bytes past the base.
    if tag != 0xFFFE || u16_at(16)? < 22 {
        return None;
    }
    let mask = u32::from_le_bytes(bytes.get(20..24)?.try_into().ok()?);
    if mask == 0 || channels > MAX_CHANNELS || (mask.count_ones() as usize) < channels {
        return None;
    }
    output(Speakers::of_mask(channels, mask)?.positions().to_vec())
}

/// The speaker of an ALSA channel position (`SND_CHMAP_*`, its flags in
/// the high bits left out).
fn alsa_position(pos: u32) -> Option<ChannelPosition> {
    use ChannelPosition::*;
    Some(match pos & 0xFFFF {
        3 => FrontLeft,
        4 => FrontRight,
        // Rear: the back pair.
        5 | 14 => BackLeft,
        6 | 15 => BackRight,
        7 => FrontCenter,
        8 | 32 => LowFrequency,
        9 => SideLeft,
        10 => SideRight,
        11 => BackCenter,
        12 => FrontLeftOfCenter,
        13 => FrontRightOfCenter,
        16 => WideLeft,
        17 => WideRight,
        18 | 22 => TopFrontLeft,
        19 | 24 => TopFrontCenter,
        20 | 23 => TopFrontRight,
        21 => TopCenter,
        25 => TopBackLeft,
        26 => TopBackRight,
        27 => TopBackCenter,
        30 => TopSideLeft,
        31 => TopSideRight,
        33 => LowFrequency2,
        34 => BottomFrontCenter,
        35 => BottomFrontLeft,
        36 => BottomFrontRight,
        // Unknown, none, mono, and the top fronts of centre.
        _ => return None,
    })
}

/// An ALSA channel map's positions (`snd_pcm_chmap_t`), as an output's.
#[cfg_attr(
    not(any(test, target_os = "linux", target_os = "fullrust")),
    allow(dead_code)
)]
pub(crate) fn alsa_map(positions: &[u32]) -> Option<Speakers> {
    output(positions.iter().map(|&p| alsa_position(p)).collect())
}

/// The best of the channel maps a PCM offers (`snd_pcm_query_chmaps`:
/// each its type, `SND_CHMAP_TYPE_*`, and its positions): the one with
/// the most speakers known, of those that are an output's.
#[cfg_attr(
    not(any(test, target_os = "linux", target_os = "fullrust")),
    allow(dead_code)
)]
pub(crate) fn alsa_maps(maps: &[(u32, Vec<u32>)]) -> Option<Speakers> {
    maps.iter()
        // FIXED, VAR or PAIRED; not NONE.
        .filter(|(kind, _)| (1..=3).contains(kind))
        .filter_map(|(_, positions)| alsa_map(positions))
        .max_by_key(|s| {
            let known = s.positions().iter().flatten().count();
            (known, std::cmp::Reverse(s.len()))
        })
}

/// What an AAudio stream opened without a channel count says
/// (`AAudioStream_getChannelCount`, and `AAudioStream_getChannelMask` from
/// API 32; 0 without it): the mask's speakers, else Android's usual ones
/// for that many channels (quad, 5.1 and 7.1 with back surrounds).
#[cfg_attr(not(any(test, target_os = "android")), allow(dead_code))]
pub(crate) fn aaudio(count: i32, mask: u32) -> Option<Speakers> {
    let count = usize::try_from(count).ok()?;
    if !(3..=MAX_CHANNELS).contains(&count) {
        return None;
    }
    // (AAUDIO_CHANNEL_INVALID is -1: all bits.)
    let mask = if mask != 0 && mask != u32::MAX && mask.count_ones() as usize == count {
        mask
    } else {
        match count {
            3 => 0x7,
            4 => 0x33,
            5 => 0x37,
            6 => 0x3F,
            7 => 0x13F,
            _ => 0x63F,
        }
    };
    output(Speakers::of_mask(count, mask)?.positions().to_vec())
}

/// The channels to have Web Audio's destination take, of the most it can
/// (`AudioDestinationNode.maxChannelCount`): those its "speakers"
/// interpretation names, 5.1 (L R C LFE SL SR) or quad (L R SL SR).
#[cfg_attr(not(any(test, target_arch = "wasm32")), allow(dead_code))]
pub(crate) fn web(max: u32) -> Option<Speakers> {
    let n = match max {
        6.. => 6,
        4 | 5 => 4,
        _ => return None,
    };
    output(Order::Wave.positions(n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ChannelPosition::*;

    fn at(s: Option<Speakers>) -> Vec<Option<ChannelPosition>> {
        s.expect("speakers").positions().to_vec()
    }

    const FIVE_ONE: [Option<ChannelPosition>; 6] = [
        Some(FrontLeft),
        Some(FrontRight),
        Some(FrontCenter),
        Some(LowFrequency),
        Some(SideLeft),
        Some(SideRight),
    ];

    /// An `AudioChannelLayout` with these channel descriptions' labels.
    fn descriptions(labels: &[u32]) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&0u32.to_ne_bytes());
        b.extend_from_slice(&0u32.to_ne_bytes());
        b.extend_from_slice(&(labels.len() as u32).to_ne_bytes());
        for l in labels {
            b.extend_from_slice(&l.to_ne_bytes());
            b.extend_from_slice(&0u32.to_ne_bytes());
            b.extend_from_slice(&[0; 12]);
        }
        b
    }

    fn tagged(tag: u32, bitmap: u32) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&tag.to_ne_bytes());
        b.extend_from_slice(&bitmap.to_ne_bytes());
        b.extend_from_slice(&0u32.to_ne_bytes());
        b
    }

    #[test]
    fn a_core_audio_layout_says_where_its_channels_are() {
        // A 5.1 receiver's descriptions, in its channel order.
        assert_eq!(at(core_audio(&descriptions(&[1, 2, 3, 4, 5, 6]))), FIVE_ONE);
        // 7.1: the rear surrounds are the back pair.
        let seven = at(core_audio(&descriptions(&[1, 2, 3, 4, 5, 6, 33, 34])));
        assert_eq!(seven[6..], [Some(BackLeft), Some(BackRight)]);
        // An interface's unused channels after its stereo pair: stereo;
        // a stereo device: stereo; nothing to read: stereo.
        let unknown = u32::MAX;
        assert_eq!(core_audio(&descriptions(&[1, 2, unknown, unknown])), None);
        assert_eq!(core_audio(&descriptions(&[1, 2])), None);
        assert_eq!(core_audio(&[0; 6]), None);
        // An unknown channel between known ones stays, silent.
        let gap = at(core_audio(&descriptions(&[1, 2, unknown, 3])));
        assert_eq!(gap[2], None);
        // A bitmap (L R C LFE Ls Rs) and a tag (MPEG 5.1 C: L C R Ls Rs
        // LFE).
        assert_eq!(at(core_audio(&tagged(1 << 16, 0x3F))), FIVE_ONE);
        let c = at(core_audio(&tagged((123 << 16) | 6, 0)));
        assert_eq!((c[1], c[5]), (Some(FrontCenter), Some(LowFrequency)));
        assert_eq!(core_audio(&tagged((101 << 16) | 2, 0)), None);
        assert_eq!(core_audio(&tagged((999 << 16) | 6, 0)), None);
    }

    #[test]
    fn an_ios_route_says_where_its_channels_are() {
        // HDMI to a 5.1 receiver, its labels in channel order.
        assert_eq!(at(ios_route(6, &[1, 2, 3, 4, 5, 6])), FIVE_ONE);
        // Eight channels asked for, six labelled: the six.
        assert_eq!(at(ios_route(8, &[1, 2, 3, 4, 5, 6])), FIVE_ONE);
        // More labels than channels (two ports): the first `count`.
        let quad = at(ios_route(4, &[1, 2, 5, 6, 1, 2]));
        assert_eq!(quad[2..], [Some(SideLeft), Some(SideRight)]);
        // Stereo; channels no label names (discrete, unknown); nothing.
        assert_eq!(ios_route(2, &[1, 2]), None);
        let discrete = 1 << 16;
        assert_eq!(ios_route(6, &[discrete; 6]), None);
        assert_eq!(ios_route(6, &[u32::MAX; 6]), None);
        assert_eq!(ios_route(6, &[]), None);
        assert_eq!(ios_route(-1, &[1, 2, 3]), None);
    }

    /// A `WAVEFORMATEXTENSIBLE` of `channels`, its mask `mask`.
    fn extensible(channels: u16, mask: u32) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&0xFFFEu16.to_le_bytes());
        b.extend_from_slice(&channels.to_le_bytes());
        b.extend_from_slice(&48_000u32.to_le_bytes());
        b.extend_from_slice(&(48_000 * 4 * u32::from(channels)).to_le_bytes());
        b.extend_from_slice(&(4 * channels).to_le_bytes());
        b.extend_from_slice(&32u16.to_le_bytes());
        b.extend_from_slice(&22u16.to_le_bytes());
        b.extend_from_slice(&32u16.to_le_bytes());
        b.extend_from_slice(&mask.to_le_bytes());
        b.extend_from_slice(&[0; 16]);
        b
    }

    #[test]
    fn a_windows_mix_format_says_where_its_channels_are() {
        assert_eq!(at(wave_format(&extensible(6, 0x60F))), FIVE_ONE);
        let back = at(wave_format(&extensible(8, 0x63F)));
        assert_eq!(back[4..6], [Some(BackLeft), Some(BackRight)]);
        assert_eq!(wave_format(&extensible(2, 0x3)), None);
        // No mask, or too few speakers in it for the channels.
        assert_eq!(wave_format(&extensible(6, 0)), None);
        assert_eq!(wave_format(&extensible(6, 0xF)), None);
        // A plain WAVEFORMATEX (no mask), or cut short.
        let mut plain = extensible(6, 0x60F);
        plain[0..2].copy_from_slice(&3u16.to_le_bytes());
        assert_eq!(wave_format(&plain), None);
        assert_eq!(wave_format(&extensible(6, 0x60F)[..20]), None);
    }

    #[test]
    fn alsa_channel_maps_say_where_the_channels_are() {
        // FL FR FC LFE SL SR, and a flag in the high bits.
        let map = [3, 4, 7, 8, 9 | 1 << 16, 10];
        assert_eq!(at(alsa_map(&map)), FIVE_ONE);
        assert_eq!(alsa_map(&[3, 4]), None);
        assert_eq!(alsa_map(&[2]), None, "mono");
        // An HDMI sink's maps: the one with the most speakers known.
        let maps = vec![
            (2, vec![3, 4]),
            (2, vec![3, 4, 5, 6]),
            (2, vec![3, 4, 7, 8, 5, 6]),
            (2, vec![3, 4, 7, 8, 5, 6, 0, 0]),
            (0, vec![3, 4, 7, 8, 5, 6, 9, 10]),
        ];
        let best = at(alsa_maps(&maps));
        assert_eq!(best.len(), 6);
        assert_eq!(best[4], Some(BackLeft));
        assert_eq!(alsa_maps(&[(1, vec![3, 4])]), None);
        assert_eq!(alsa_maps(&[]), None);
    }

    #[test]
    fn aaudio_says_its_channels_by_count_and_mask() {
        // API 32's mask: 5.1 with side surrounds.
        assert_eq!(at(aaudio(6, 0x60F)), FIVE_ONE);
        // No mask (before API 32), or one that doesn't fit: Android's 5.1.
        let usual = at(aaudio(6, 0));
        assert_eq!(usual[4..], [Some(BackLeft), Some(BackRight)]);
        assert_eq!(at(aaudio(6, u32::MAX)), usual);
        assert_eq!(at(aaudio(8, 0)).len(), 8);
        assert_eq!(aaudio(2, 0x3), None);
        assert_eq!(aaudio(0, 0), None);
        assert_eq!(aaudio(12, 0), None);
    }

    #[test]
    fn web_audio_takes_five_one_or_quad() {
        assert_eq!(at(web(8)), FIVE_ONE);
        assert_eq!(at(web(6)), FIVE_ONE);
        assert_eq!(at(web(4))[2..], [Some(SideLeft), Some(SideRight)]);
        assert_eq!(web(2), None);
        assert_eq!(web(0), None);
    }
}
