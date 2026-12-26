//! Just enough of ISO BMFF (MP4) to stream fragmented MP4 without a
//! demuxer: walking boxes, what an init segment's tracks are (their kind,
//! timescale and RFC 6381 codec string, which Media Source Extensions want),
//! a media segment's decode time (`tfdt`), and moving a `tfhd`'s explicit
//! base offset for a segment read somewhere else than where it was cut
//! from. The native player demuxes with oxideav-mp4; the web hands the
//! bytes to the browser, which only needs these.

use std::fmt::Write as _;

/// One box: its type, its body, and where the box starts in the bytes it
/// was read from.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Mp4Box<'a> {
    pub(crate) kind: [u8; 4],
    pub(crate) body: &'a [u8],
    /// The box's first byte (its size field), in the bytes walked.
    pub(crate) start: usize,
    /// Where its body starts, in the bytes walked.
    pub(crate) body_start: usize,
}

/// The boxes of `bytes`, in order, up to the first that doesn't fit.
pub(crate) fn boxes(bytes: &[u8]) -> impl Iterator<Item = Mp4Box<'_>> {
    let mut at = 0usize;
    std::iter::from_fn(move || {
        let head = bytes.get(at..at.checked_add(8)?)?;
        let size32 = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let kind = [head[4], head[5], head[6], head[7]];
        let (size, header) = match size32 {
            0 => (bytes.len() - at, 8),
            1 => {
                let big = bytes.get(at + 8..at + 16)?;
                let s = u64::from_be_bytes(big.try_into().ok()?);
                (usize::try_from(s).ok()?, 16)
            }
            s => (s as usize, 8),
        };
        if size < header {
            return None;
        }
        let end = at.checked_add(size)?;
        let body = bytes.get(at + header..end)?;
        let b = Mp4Box {
            kind,
            body,
            start: at,
            body_start: at + header,
        };
        at = end;
        Some(b)
    })
}

/// The first child box of kind `kind` in `body`.
pub(crate) fn child<'a>(body: &'a [u8], kind: &[u8; 4]) -> Option<Mp4Box<'a>> {
    boxes(body).find(|b| &b.kind == kind)
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn be64(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// What a track of an init segment is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Video,
    Audio,
    Other,
}

/// A track of an init segment (or of a whole file's `moov`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Track {
    pub(crate) id: u32,
    pub(crate) kind: Kind,
    pub(crate) timescale: u32,
    /// Its codec as RFC 6381 says (`avc1.64001F`, `mp4a.40.2`), where the
    /// sample entry is one this knows.
    pub(crate) codec: Option<String>,
    /// Its language: `elng`'s BCP 47 tag, else `mdhd`'s ISO 639-2 code (as
    /// written; `"und"` too).
    pub(crate) language: Option<String>,
    /// Its name: `udta`'s `name`, else the handler's (`hdlr`), as written.
    pub(crate) name: Option<String>,
    /// `tkhd` says it's enabled (the track a player plays by default).
    pub(crate) enabled: bool,
    /// An audio sample entry's channels and rate.
    pub(crate) channels: Option<u16>,
    pub(crate) sample_rate: Option<u32>,
    /// What a video sample entry's boxes say of its light
    /// ([`light_boxes`]).
    pub(crate) light: LightBoxes,
}

/// What a video sample entry says of its light: its content light level
/// (MaxCLL and MaxFALL, in cd/m²) and its mastering display's peak and
/// black (in 0.0001 cd/m²), where it has the boxes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LightBoxes {
    pub(crate) content: Option<(u16, u16)>,
    pub(crate) mastering: Option<(u32, u32)>,
}

/// The tracks of an init segment (`ftyp` and `moov`); `None` without a
/// `moov`.
pub(crate) fn init_tracks(bytes: &[u8]) -> Option<Vec<Track>> {
    let moov = child(bytes, b"moov")?;
    Some(moov_tracks(moov.body))
}

/// The tracks of a `moov` box's body, in order (those that can't be read
/// left out).
pub(crate) fn moov_tracks(moov: &[u8]) -> Vec<Track> {
    boxes(moov)
        .filter(|b| &b.kind == b"trak")
        .filter_map(|trak| track(trak.body))
        .collect()
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

/// A string as boxes hold them: up to its NUL, if it has one.
fn c_string(b: &[u8]) -> Option<String> {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    let s = String::from_utf8_lossy(&b[..end]).trim().to_owned();
    (!s.is_empty()).then_some(s)
}

fn track(trak: &[u8]) -> Option<Track> {
    let tkhd = child(trak, b"tkhd")?.body;
    // Version 1 has 64-bit times before the id.
    let id = be32(tkhd, if tkhd.first() == Some(&1) { 20 } else { 12 })?;
    let enabled = be32(tkhd, 0).is_some_and(|f| f & 1 != 0);
    let mdia = child(trak, b"mdia")?.body;
    let mdhd = child(mdia, b"mdhd")?.body;
    let v1 = mdhd.first() == Some(&1);
    let timescale = be32(mdhd, if v1 { 20 } else { 12 })?;
    // Three letters of five bits each (each less 0x60), below a pad bit.
    let packed = be16(mdhd, if v1 { 32 } else { 20 }).filter(|&p| p != 0);
    let iso = packed.and_then(|p| {
        let letters = [(p >> 10) & 0x1F, (p >> 5) & 0x1F, p & 0x1F].map(|c| c as u8 + 0x60);
        letters
            .iter()
            .all(u8::is_ascii_lowercase)
            .then(|| String::from_utf8_lossy(&letters).into_owned())
    });
    let elng = child(mdia, b"elng").and_then(|e| c_string(e.body.get(4..)?));
    let hdlr = child(mdia, b"hdlr");
    let handler = hdlr.and_then(|h| h.body.get(8..12));
    let kind = match handler {
        Some(b"vide") => Kind::Video,
        Some(b"soun") => Kind::Audio,
        _ => Kind::Other,
    };
    // The handler's name, NUL-terminated (QuickTime's: counted, its first
    // byte its length).
    let handler_name = hdlr.and_then(|h| {
        let n = h.body.get(24..)?;
        match n.first() {
            Some(&len) if usize::from(len) + 1 == n.len() && len > 0 => c_string(&n[1..]),
            _ => c_string(n),
        }
    });
    // `udta`'s `name`: the string itself (ffmpeg's track title).
    let udta_name = child(trak, b"udta")
        .and_then(|u| child(u.body, b"name"))
        .and_then(|n| c_string(n.body));
    let stsd = child(mdia, b"minf")
        .and_then(|m| child(m.body, b"stbl"))
        .and_then(|s| child(s.body, b"stsd"));
    // (Version and flags, then the entry count.)
    let entry = stsd.and_then(|s| boxes(s.body.get(8..)?).next());
    let codec = entry.as_ref().and_then(|e| codec_string(e, kind));
    // An audio sample entry: six reserved bytes and a reference index, two
    // versions' words, then the channels, the sample size, two more, and
    // the rate in 16.16.
    let audio = entry.filter(|_| kind == Kind::Audio);
    let channels = audio.and_then(|e| be16(e.body, 16)).filter(|&c| c > 0);
    let sample_rate = audio
        .and_then(|e| be32(e.body, 24))
        .map(|r| r >> 16)
        .filter(|&r| r > 0);
    // A visual sample entry's child boxes, after its 78 bytes of fields.
    let light = entry
        .filter(|_| kind == Kind::Video)
        .and_then(|e| e.body.get(78..))
        .map(light_boxes)
        .unwrap_or_default();
    Some(Track {
        id,
        kind,
        timescale,
        codec,
        language: elng.or(iso),
        name: udta_name.or(handler_name),
        enabled,
        channels,
        sample_rate,
        light,
    })
}

/// What a visual sample entry's child boxes say of its light: the content
/// light level (`clli`: MaxCLL and MaxFALL; VP9's full box `CoLL`), and the
/// mastering display's peak and black in 0.0001 cd/m² (`mdcv`, as HEVC's
/// SEI has them after the primaries and white point; VP9's full box
/// `SmDm`, in 24.8 and 18.14 fixed point cd/m²).
pub(crate) fn light_boxes(children: &[u8]) -> LightBoxes {
    let pair16 = |b: &[u8]| Some((be16(b, 0)?, be16(b, 2)?));
    let content = child(children, b"clli")
        .and_then(|c| pair16(c.body))
        .or_else(|| child(children, b"CoLL").and_then(|c| pair16(c.body.get(4..)?)));
    let mastering = child(children, b"mdcv")
        .and_then(|m| Some((be32(m.body, 16)?, be32(m.body, 20)?)))
        .or_else(|| {
            let b = child(children, b"SmDm")?.body.get(4..)?;
            let (max, min) = (u64::from(be32(b, 16)?), u64::from(be32(b, 20)?));
            let max = (max * 10000 / 256).min(u64::from(u32::MAX)) as u32;
            Some((max, (min * 10000 / 16384) as u32))
        });
    LightBoxes { content, mastering }
}

/// The codec an RFC 6381 audio codec string names, as Stipple names it
/// (`mp4a.40.2` is `"aac"`).
pub(crate) fn audio_codec(codec: &str) -> Option<&'static str> {
    Some(match codec {
        c if c.starts_with("mp4a.40") => "aac",
        "mp4a.6B" | "mp4a.69" => "mp3",
        "opus" => "opus",
        "flac" => "flac",
        "ac-3" => "ac-3",
        "ec-3" => "ec-3",
        _ => return None,
    })
}

/// A sample entry's codec string.
fn codec_string(entry: &Mp4Box<'_>, kind: Kind) -> Option<String> {
    // The fields before a sample entry's child boxes.
    let skip = match kind {
        Kind::Video => 78,
        // QuickTime's sound descriptions 1 and 2 are longer.
        Kind::Audio => match entry.body.get(8..10) {
            Some([0, 1]) => 44,
            Some([0, 2]) => 64,
            _ => 28,
        },
        Kind::Other => return None,
    };
    let children = entry.body.get(skip..)?;
    let config = |k: &[u8; 4]| child(children, k).map(|b| b.body);
    match &entry.kind {
        b"avc1" | b"avc3" => {
            let c = config(b"avcC")?;
            let name = std::str::from_utf8(&entry.kind).ok()?;
            Some(format!(
                "{name}.{:02X}{:02X}{:02X}",
                c.get(1)?,
                c.get(2)?,
                c.get(3)?
            ))
        }
        b"hvc1" | b"hev1" => {
            let c = config(b"hvcC")?;
            let name = std::str::from_utf8(&entry.kind).ok()?;
            hevc_string(name, c)
        }
        b"av01" => {
            let c = config(b"av1C")?;
            let (b1, b2) = (*c.get(1)?, *c.get(2)?);
            let profile = b1 >> 5;
            let level = b1 & 0x1F;
            let tier = if b2 & 0x80 != 0 { 'H' } else { 'M' };
            let depth = match (b2 & 0x40 != 0, b2 & 0x20 != 0) {
                (true, true) => 12,
                (true, false) => 10,
                _ => 8,
            };
            Some(format!("av01.{profile}.{level:02}{tier}.{depth:02}"))
        }
        b"vp09" => {
            let c = config(b"vpcC")?;
            // Version 1: version and flags, then profile, level, bit depth.
            let depth = c.get(6)? >> 4;
            Some(format!("vp09.{:02}.{:02}.{depth:02}", c.get(4)?, c.get(5)?))
        }
        b"mp4a" => {
            let esds = config(b"esds")?;
            mp4a_string(esds.get(4..)?)
        }
        b"Opus" => Some("opus".into()),
        b"fLaC" => Some("flac".into()),
        b"ac-3" => Some("ac-3".into()),
        b"ec-3" => Some("ec-3".into()),
        _ => None,
    }
}

/// `hvc1.1.6.L93.B0`: ISO/IEC 14496-15, annex E.
fn hevc_string(name: &str, c: &[u8]) -> Option<String> {
    let b1 = *c.get(1)?;
    let space = ["", "A", "B", "C"][usize::from(b1 >> 6)];
    let tier = if b1 & 0x20 != 0 { 'H' } else { 'L' };
    let profile = b1 & 0x1F;
    let compat = be32(c, 2)?.reverse_bits();
    let level = *c.get(12)?;
    let mut s = format!("{name}.{space}{profile}.{compat:X}.{tier}{level}");
    let constraints = c.get(6..12)?;
    let used = constraints
        .iter()
        .rposition(|&b| b != 0)
        .map_or(0, |i| i + 1);
    for b in &constraints[..used] {
        let _ = write!(s, ".{b:X}");
    }
    Some(s)
}

/// `mp4a.40.2` from an `esds` body (after its version and flags).
fn mp4a_string(es: &[u8]) -> Option<String> {
    // MPEG-4 descriptors: a tag, a length in 7-bit groups, the body.
    fn descriptor(b: &[u8]) -> Option<(u8, &[u8], &[u8])> {
        let tag = *b.first()?;
        let mut len = 0usize;
        let mut i = 1;
        loop {
            let byte = *b.get(i)?;
            len = (len << 7) | usize::from(byte & 0x7F);
            i += 1;
            if byte & 0x80 == 0 || i > 4 {
                break;
            }
        }
        let body = b.get(i..i.checked_add(len)?)?;
        Some((tag, body, &b[i + len..]))
    }
    let (tag, es_body, _) = descriptor(es)?;
    if tag != 0x03 {
        return None;
    }
    // ES_ID, then flags saying what optional fields follow.
    let flags = *es_body.get(2)?;
    let mut at = 3;
    if flags & 0x80 != 0 {
        at += 2;
    }
    if flags & 0x40 != 0 {
        at += 1 + usize::from(*es_body.get(at)?);
    }
    if flags & 0x20 != 0 {
        at += 2;
    }
    let (tag, config, _) = descriptor(es_body.get(at..)?)?;
    if tag != 0x04 {
        return None;
    }
    let oti = *config.first()?;
    if oti != 0x40 {
        return Some(format!("mp4a.{oti:02X}"));
    }
    // The AudioSpecificConfig's object type: 5 bits, 31 escaping to 6 more.
    let aot = descriptor(config.get(13..)?)
        .filter(|d| d.0 == 0x05)
        .and_then(|(_, asc, _)| {
            let a = *asc.first()?;
            let t = a >> 3;
            if t == 31 {
                let b = *asc.get(1)?;
                Some(32 + (((a & 0x07) << 3) | (b >> 5)))
            } else {
                Some(t)
            }
        })
        .unwrap_or(2);
    Some(format!("mp4a.40.{aot}"))
}

/// The MIME type Media Source Extensions take for an init segment's tracks
/// of `kinds`: `video/mp4; codecs="avc1.64001F,mp4a.40.2"`. `None` when a
/// track's codec isn't known here.
pub(crate) fn mime(tracks: &[Track], kinds: &[Kind]) -> Option<String> {
    let used: Vec<&Track> = tracks.iter().filter(|t| kinds.contains(&t.kind)).collect();
    if used.is_empty() {
        return None;
    }
    let codecs = used
        .iter()
        .map(|t| t.codec.clone())
        .collect::<Option<Vec<_>>>()?;
    let video = used.iter().any(|t| t.kind == Kind::Video);
    Some(format!(
        "{}/mp4; codecs=\"{}\"",
        if video { "video" } else { "audio" },
        codecs.join(",")
    ))
}

/// The decode time (`tfdt`) of track `id`'s first fragment in a media
/// segment, in the track's timescale.
pub(crate) fn decode_time(segment: &[u8], id: u32) -> Option<u64> {
    for moof in boxes(segment).filter(|b| &b.kind == b"moof") {
        for traf in boxes(moof.body).filter(|b| &b.kind == b"traf") {
            let Some(tfhd) = child(traf.body, b"tfhd") else {
                continue;
            };
            if be32(tfhd.body, 4) != Some(id) {
                continue;
            }
            let tfdt = child(traf.body, b"tfdt")?.body;
            return if tfdt.first() == Some(&1) {
                be64(tfdt, 4)
            } else {
                be32(tfdt, 4).map(u64::from)
            };
        }
    }
    None
}

/// For a media segment read at `offset` in other bytes (after its init
/// segment, as the demuxer is given it): each `tfhd` that states its base
/// offset (a file position, where the segment was cut from) is given the
/// position its `moof` now has. A writer that states it (ffmpeg without
/// `default_base_moof`) states its `moof`'s own position, which is what the
/// sample offsets count from. Whether anything was changed.
#[cfg_attr(any(not(feature = "video"), target_arch = "wasm32"), allow(dead_code))]
pub(crate) fn rebase(segment: &mut [u8], offset: usize) -> bool {
    let mut writes = Vec::new();
    for moof in boxes(segment).filter(|b| &b.kind == b"moof") {
        for traf in boxes(moof.body).filter(|b| &b.kind == b"traf") {
            let Some(tfhd) = child(traf.body, b"tfhd") else {
                continue;
            };
            let flags = be32(tfhd.body, 0).unwrap_or(0) & 0x00FF_FFFF;
            if flags & 1 != 0 && tfhd.body.len() >= 16 {
                // Body offsets are relative to the box walked: moof's
                // body, then traf's body.
                let at = moof.body_start + traf.body_start + tfhd.body_start + 8;
                writes.push((at, (offset + moof.start) as u64));
            }
        }
    }
    for (at, value) in &writes {
        segment[*at..*at + 8].copy_from_slice(&value.to_be_bytes());
    }
    !writes.is_empty()
}
