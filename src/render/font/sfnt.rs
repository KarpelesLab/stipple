//! A minimal `sfnt` (TrueType / OpenType) header reader: just the tables that
//! font matching and decoration metrics need (`name`, `OS/2`, `post`, `head`,
//! `hhea`), read either from bytes in memory or straight from a file without
//! loading the whole font.
//!
//! Shaping and outlines stay with `oxideav-scribe`; this only answers "which
//! family, weight and slant is this face, is it monospaced, and where do its
//! underline and strikeout go".

use std::io::{Read, Seek, SeekFrom};

/// What [`read_faces`] learns about one face.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct FaceInfo {
    /// Typographic family (name ID 16), else the legacy family (ID 1).
    pub family: String,
    /// Typographic subfamily (ID 17), else the legacy subfamily (ID 2).
    pub subfamily: String,
    /// `OS/2.usWeightClass`, 400 when absent.
    pub weight: u16,
    /// `OS/2.usWidthClass`: 5 is normal, lower condensed, higher expanded.
    pub width: u16,
    /// Italic or oblique (`OS/2.fsSelection` bits 0/9, `head.macStyle` bit 1,
    /// or a non-zero `post.italicAngle`).
    pub italic: bool,
    /// `post.isFixedPitch`, or a PANOSE "monospaced" proportion.
    pub monospace: bool,
    /// `true` for CFF-outline (`OTTO`) faces.
    pub cff: bool,
    /// `OS/2.ulUnicodeRange1..4`: the Unicode blocks the font says it is
    /// usable for, one bit each (bit 13 is Arabic, 24 Thai); zero when it
    /// says nothing. Which font to try for a script (see `system.rs`); what
    /// a font really covers is its `cmap` ([`has_char`]).
    pub ranges: [u32; 4],
    pub metrics: RawMetrics,
    /// Its glyphs are in Apple's `hvgl` table alone, which isn't drawn
    /// here: no `glyf`, `CFF `, `CFF2` or bitmaps. PingFang's faces in
    /// `PingFangUI.ttc` on macOS 26 and iOS 26 are.
    pub undrawable: bool,
}

impl FaceInfo {
    /// Whether the font declares the Unicode block of OS/2 range `bit`.
    pub(crate) fn declares(&self, bit: u8) -> bool {
        self.ranges
            .get(bit as usize / 32)
            .is_some_and(|word| word & (1 << (bit % 32)) != 0)
    }
}

/// Decoration and cell metrics in font units (y up, as the font stores them).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct RawMetrics {
    pub units_per_em: u16,
    /// Line metrics: `hhea`'s, or `OS/2`'s typographic ones when the font
    /// sets USE_TYPO_METRICS.
    pub ascender: i16,
    pub descender: i16,
    pub line_gap: i16,
    pub advance_width_max: u16,
    /// `post.underlinePosition` (negative: below the baseline).
    pub underline_position: i16,
    pub underline_thickness: i16,
    /// `OS/2.yStrikeoutPosition` / `yStrikeoutSize`.
    pub strikeout_position: i16,
    pub strikeout_size: i16,
    /// `OS/2.sxHeight` / `sCapHeight` (version 2+), 0 when absent.
    pub x_height: i16,
    pub cap_height: i16,
}

const TTCF: u32 = u32::from_be_bytes(*b"ttcf");
const OTTO: u32 = u32::from_be_bytes(*b"OTTO");

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        b.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        b.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

fn bei16(b: &[u8], at: usize) -> Option<i16> {
    be16(b, at).map(|v| v as i16)
}

/// Random access to a font's bytes: `read(offset, len)`.
pub(crate) trait Source {
    fn read(&mut self, offset: u64, len: usize) -> Option<Vec<u8>>;
}

impl Source for &[u8] {
    fn read(&mut self, offset: u64, len: usize) -> Option<Vec<u8>> {
        let start = usize::try_from(offset).ok()?;
        self.get(start..start.checked_add(len)?).map(<[u8]>::to_vec)
    }
}

/// A file read on demand, never in full.
pub(crate) struct FileSource(pub std::fs::File);

impl Source for FileSource {
    fn read(&mut self, offset: u64, len: usize) -> Option<Vec<u8>> {
        // Tables this reader wants are small; refuse anything absurd.
        if len > 4 << 20 {
            return None;
        }
        self.0.seek(SeekFrom::Start(offset)).ok()?;
        let mut buf = vec![0; len];
        self.0.read_exact(&mut buf).ok()?;
        Some(buf)
    }
}

/// The number of faces in a font file: the subfont count of a collection,
/// else 1. `None` when the data isn't an sfnt.
pub(crate) fn face_count(src: &mut impl Source) -> Option<u32> {
    let head = src.read(0, 12)?;
    match be32(&head, 0)? {
        TTCF => Some(be32(&head, 8)?.min(256)),
        0x0001_0000 | OTTO | 0x7472_7565 /* 'true' */ => Some(1),
        _ => None,
    }
}

/// A face's table directory: where each of its tables is in the file.
struct Directory {
    /// The sfnt version tag (`OTTO` for CFF outlines).
    version: u32,
    /// The 16-byte table records.
    records: Vec<u8>,
}

impl Directory {
    /// The directory of face `index` of the font in `src` (0 for a
    /// single-face file).
    fn read(src: &mut impl Source, index: u32) -> Option<Self> {
        let head = src.read(0, 12)?;
        let offset = if be32(&head, 0)? == TTCF {
            if index >= be32(&head, 8)? {
                return None;
            }
            let at = src.read(12 + 4 * index as u64, 4)?;
            be32(&at, 0)? as u64
        } else {
            0
        };
        let dir = src.read(offset, 12)?;
        let version = be32(&dir, 0)?;
        let num_tables = be16(&dir, 4)? as usize;
        let records = src.read(offset + 12, num_tables * 16)?;
        Some(Self { version, records })
    }

    /// Whether the face has table `tag`.
    fn has(&self, tag: &[u8; 4]) -> bool {
        let (records, _) = self.records.as_chunks::<16>();
        records.iter().any(|r| &r[..4] == tag)
    }

    /// Table `tag`'s bytes.
    fn load(&self, src: &mut impl Source, tag: &[u8; 4]) -> Option<Vec<u8>> {
        let (records, _) = self.records.as_chunks::<16>();
        let r = records.iter().find(|r| &r[..4] == tag)?;
        src.read(be32(r, 8)? as u64, be32(r, 12)? as usize)
    }
}

/// Read face `index` of the font in `src` (0 for a single-face file).
pub(crate) fn read_face(src: &mut impl Source, index: u32) -> Option<FaceInfo> {
    let dir = Directory::read(src, index)?;
    let version = dir.version;
    let undrawable = dir.has(b"hvgl")
        && ![b"glyf", b"CFF ", b"CFF2", b"sbix", b"CBDT"]
            .iter()
            .any(|tag| dir.has(tag));
    let mut load = |tag: &[u8; 4]| dir.load(src, tag);
    let headt = load(b"head")?;
    let hhea = load(b"hhea");
    let os2 = load(b"OS/2");
    let post = load(b"post");
    let name = load(b"name");

    let mut info = FaceInfo {
        weight: 400,
        width: 5,
        cff: version == OTTO,
        undrawable,
        ..FaceInfo::default()
    };
    let m = &mut info.metrics;
    m.units_per_em = be16(&headt, 18).filter(|u| *u > 0).unwrap_or(1000);
    let mac_style = be16(&headt, 44).unwrap_or(0);
    if let Some(h) = &hhea {
        m.ascender = bei16(h, 4).unwrap_or(0);
        m.descender = bei16(h, 6).unwrap_or(0);
        m.line_gap = bei16(h, 8).unwrap_or(0);
        m.advance_width_max = be16(h, 10).unwrap_or(0);
    }
    let mut italic = mac_style & 2 != 0;
    if let Some(o) = &os2 {
        info.weight = be16(o, 4).filter(|w| (1..=1000).contains(w)).unwrap_or(400);
        info.width = be16(o, 6).filter(|w| (1..=9).contains(w)).unwrap_or(5);
        m.strikeout_size = bei16(o, 26).unwrap_or(0);
        m.strikeout_position = bei16(o, 28).unwrap_or(0);
        for (i, word) in info.ranges.iter_mut().enumerate() {
            *word = be32(o, 42 + 4 * i).unwrap_or(0);
        }
        // PANOSE: Latin text family (2) with a monospaced proportion (9).
        if o.get(32) == Some(&2) && o.get(35) == Some(&9) {
            info.monospace = true;
        }
        let fs_selection = be16(o, 62).unwrap_or(0);
        italic |= fs_selection & (1 | 1 << 9) != 0;
        // USE_TYPO_METRICS: the font asks for its typographic line metrics
        // rather than `hhea`'s.
        if fs_selection & (1 << 7) != 0
            && let (Some(a), Some(d), Some(g)) = (bei16(o, 68), bei16(o, 70), bei16(o, 72))
            && a > 0
        {
            (m.ascender, m.descender, m.line_gap) = (a, d, g);
        }
        if be16(o, 0).unwrap_or(0) >= 2 {
            m.x_height = bei16(o, 86).unwrap_or(0);
            m.cap_height = bei16(o, 88).unwrap_or(0);
        }
    }
    if let Some(p) = &post {
        let angle = be32(p, 4).unwrap_or(0) as i32;
        italic |= angle.unsigned_abs() > 0x8000; // more than half a degree
        m.underline_position = bei16(p, 8).unwrap_or(0);
        m.underline_thickness = bei16(p, 10).unwrap_or(0);
        info.monospace |= be32(p, 12).unwrap_or(0) != 0;
    }
    info.italic = italic;
    if let Some(n) = &name {
        let typographic = name_string(n, 16);
        info.family = typographic
            .clone()
            .or_else(|| name_string(n, 1))
            .unwrap_or_default();
        info.subfamily = if typographic.is_some() {
            name_string(n, 17).or_else(|| name_string(n, 2))
        } else {
            name_string(n, 2)
        }
        .unwrap_or_default();
    }
    Some(info)
}

/// Read every face of the font in `src`.
pub(crate) fn read_faces(src: &mut impl Source) -> Vec<(u32, FaceInfo)> {
    let n = face_count(src).unwrap_or(0);
    (0..n)
        .filter_map(|i| read_face(src, i).map(|f| (i, f)))
        .collect()
}

/// Whether face `index` of the font in `src` has a glyph for `c`: its `cmap`
/// table is read and nothing else, so asking a 20 MB collection costs a few
/// hundred kilobytes at most.
pub(crate) fn has_char(src: &mut impl Source, index: u32, c: char) -> bool {
    Directory::read(src, index)
        .and_then(|dir| dir.load(src, b"cmap"))
        .is_some_and(|cmap| cmap_glyph(&cmap, c as u32).is_some())
}

/// The glyph a `cmap` table maps `c` to, from its Unicode subtable: the
/// full-repertoire one (format 12) where there is one, else the Basic
/// Multilingual Plane's (format 4). `None` for no glyph (or glyph 0, the
/// missing-glyph box). Format 13, which maps whole ranges to one "last
/// resort" glyph, isn't a font having the character, and isn't read.
fn cmap_glyph(cmap: &[u8], c: u32) -> Option<u32> {
    let count = be16(cmap, 2)? as usize;
    let mut best: Option<(u8, usize)> = None;
    for i in 0..count {
        let r = 4 + i * 8;
        let (platform, encoding) = (be16(cmap, r)?, be16(cmap, r + 2)?);
        let offset = be32(cmap, r + 4)? as usize;
        let rank = match (platform, encoding, be16(cmap, offset)) {
            (3, 10, Some(12)) | (0, _, Some(12)) => 0,
            (3, 1, Some(4)) | (0, _, Some(4)) => 1,
            _ => continue,
        };
        if best.is_none_or(|(r, _)| rank < r) {
            best = Some((rank, offset));
        }
    }
    let (rank, at) = best?;
    let glyph = if rank == 0 {
        // Groups of (first character, last character, first glyph), sorted.
        // (No more of them than the table has room for.)
        let groups = (be32(cmap, at + 12)? as usize).min(cmap.len() / 12);
        let group = |i: usize| at + 16 + i * 12;
        let (mut lo, mut hi) = (0, groups);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if be32(cmap, group(mid) + 4)? < c {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo == groups {
            return None;
        }
        let start = be32(cmap, group(lo))?;
        if start > c {
            return None;
        }
        be32(cmap, group(lo) + 8)?.checked_add(c - start)?
    } else {
        // Segments of (last, first, delta, offset into the glyph array),
        // each array `segments` long, sorted by last character.
        let c = u16::try_from(c).ok()?;
        let segments = be16(cmap, at + 6)? as usize / 2;
        let ends = at + 14;
        let starts = ends + 2 * segments + 2;
        let deltas = starts + 2 * segments;
        let offsets = deltas + 2 * segments;
        let (mut lo, mut hi) = (0, segments);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if be16(cmap, ends + 2 * mid)? < c {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo == segments {
            return None;
        }
        let start = be16(cmap, starts + 2 * lo)?;
        if start > c {
            return None;
        }
        let delta = be16(cmap, deltas + 2 * lo)?;
        let offset = be16(cmap, offsets + 2 * lo)? as usize;
        let glyph = if offset == 0 {
            c.wrapping_add(delta)
        } else {
            // The offset counts from its own place in the offsets array.
            let at = offsets + 2 * lo + offset + 2 * (c - start) as usize;
            match be16(cmap, at)? {
                0 => 0,
                g => g.wrapping_add(delta),
            }
        };
        glyph as u32
    };
    (glyph != 0).then_some(glyph)
}

/// Name `id` from a `name` table, preferring US English Windows (Unicode)
/// records, then Unicode-platform and English Mac Roman ones, then Windows
/// records in another language, then Mac Roman ones in another language.
///
/// English first, the name Core Text gives the family: Geeza Pro,
/// Damascus, Al Bayan and four others on macOS have their English name in
/// a Mac record alone, and Windows records in Arabic, Urdu or Hindi.
fn name_string(table: &[u8], id: u16) -> Option<String> {
    let count = be16(table, 2)? as usize;
    let storage = be16(table, 4)? as usize;
    let mut best: Option<(u8, String)> = None;
    for i in 0..count {
        let r = 6 + i * 12;
        let (platform, encoding, language, name_id) = (
            be16(table, r)?,
            be16(table, r + 2)?,
            be16(table, r + 4)?,
            be16(table, r + 6)?,
        );
        if name_id != id {
            continue;
        }
        let len = be16(table, r + 8)? as usize;
        let off = storage + be16(table, r + 10)? as usize;
        let Some(raw) = table.get(off..off + len) else {
            continue;
        };
        let (rank, text) = match (platform, encoding) {
            (3, 1 | 10) | (0, _) => {
                let units: Vec<u16> = raw
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_be_bytes(*c))
                    .collect();
                let rank = match (platform, language) {
                    (3, 0x409) => 0,
                    (0, _) => 1,
                    _ => 2,
                };
                (rank, String::from_utf16_lossy(&units))
            }
            // Mac Roman, language 0 English: ASCII is all a family name
            // realistically needs.
            (1, 0) => (
                if language == 0 { 1 } else { 3 },
                raw.iter().map(|&b| b as char).collect(),
            ),
            _ => continue,
        };
        if best.as_ref().is_none_or(|(r, _)| rank < *r) {
            best = Some((rank, text));
        }
    }
    best.map(|(_, s)| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Build a minimal single-face sfnt from `(tag, bytes)` tables.
    ///
    /// Each table's checksum is in its directory entry, as in a real font:
    /// a face is known by its header (`Face::stable_id` hashes the first
    /// 256 bytes and the length), and the glyph caches by that, so two test
    /// fonts differing only past the header (a sweep's angles deep in
    /// `COLR`) would otherwise share their glyphs.
    pub(crate) fn build_sfnt(version: u32, tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let checksum = |bytes: &[u8]| {
            bytes.chunks(4).fold(0u32, |sum, word| {
                let mut w = [0u8; 4];
                w[..word.len()].copy_from_slice(word);
                sum.wrapping_add(u32::from_be_bytes(w))
            })
        };
        let mut out = Vec::new();
        out.extend_from_slice(&version.to_be_bytes());
        out.extend_from_slice(&(tables.len() as u16).to_be_bytes());
        out.extend_from_slice(&[0; 6]);
        let mut data_off = 12 + tables.len() * 16;
        let mut data = Vec::new();
        for (tag, bytes) in tables {
            out.extend_from_slice(*tag);
            out.extend_from_slice(&checksum(bytes).to_be_bytes());
            out.extend_from_slice(&(data_off as u32).to_be_bytes());
            out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
            data.extend_from_slice(bytes);
            while data.len() % 4 != 0 {
                data.push(0);
            }
            data_off = 12 + tables.len() * 16 + data.len();
        }
        out.extend_from_slice(&data);
        out
    }

    /// A `name` table holding `(id, text)` Windows US-English records.
    pub(crate) fn name_table(names: &[(u16, &str)]) -> Vec<u8> {
        let mut records = Vec::new();
        let mut strings = Vec::new();
        for (id, text) in names {
            let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
            for v in [
                3u16,
                1,
                0x409,
                *id,
                utf16.len() as u16,
                strings.len() as u16,
            ] {
                records.extend_from_slice(&v.to_be_bytes());
            }
            strings.extend_from_slice(&utf16);
        }
        let mut out = Vec::new();
        for v in [0u16, names.len() as u16, 6 + records.len() as u16] {
            out.extend_from_slice(&v.to_be_bytes());
        }
        out.extend_from_slice(&records);
        out.extend_from_slice(&strings);
        out
    }

    /// A synthetic face description: family, subfamily, weight, italic, mono.
    pub(crate) fn fake_face(
        family: &str,
        sub: &str,
        weight: u16,
        italic: bool,
        mono: bool,
    ) -> Vec<u8> {
        fake_face_with(family, sub, weight, italic, mono, &[], &[])
    }

    /// A regular face of `family` that declares the `OS/2` Unicode range
    /// `bits` and has a glyph for each of `chars`.
    pub(crate) fn fake_script_face(family: &str, bits: &[u8], chars: &[char]) -> Vec<u8> {
        fake_face_with(family, "Regular", 400, false, false, bits, chars)
    }

    fn fake_face_with(
        family: &str,
        sub: &str,
        weight: u16,
        italic: bool,
        mono: bool,
        bits: &[u8],
        chars: &[char],
    ) -> Vec<u8> {
        let mut head = vec![0u8; 54];
        head[18..20].copy_from_slice(&2048u16.to_be_bytes());
        let mut os2 = vec![0u8; 96];
        os2[0..2].copy_from_slice(&4u16.to_be_bytes());
        os2[4..6].copy_from_slice(&weight.to_be_bytes());
        os2[26..28].copy_from_slice(&102i16.to_be_bytes());
        os2[28..30].copy_from_slice(&530i16.to_be_bytes());
        for bit in bits {
            let at = 42 + 4 * (*bit as usize / 32);
            let word = u32::from_be_bytes(os2[at..at + 4].try_into().unwrap()) | 1 << (bit % 32);
            os2[at..at + 4].copy_from_slice(&word.to_be_bytes());
        }
        os2[62..64].copy_from_slice(&(if italic { 1u16 } else { 0x40 }).to_be_bytes());
        os2[86..88].copy_from_slice(&1062i16.to_be_bytes());
        os2[88..90].copy_from_slice(&1466i16.to_be_bytes());
        let mut post = vec![0u8; 32];
        post[8..10].copy_from_slice(&(-217i16).to_be_bytes());
        post[10..12].copy_from_slice(&150i16.to_be_bytes());
        post[12..16].copy_from_slice(&(mono as u32).to_be_bytes());
        let mut hhea = vec![0u8; 36];
        hhea[4..6].copy_from_slice(&1854i16.to_be_bytes());
        hhea[6..8].copy_from_slice(&(-434i16).to_be_bytes());
        hhea[8..10].copy_from_slice(&67i16.to_be_bytes());
        hhea[10..12].copy_from_slice(&2400u16.to_be_bytes());
        let mut tables = vec![(b"OS/2", os2)];
        if !chars.is_empty() {
            tables.push((b"cmap", cmap_table(chars)));
        }
        tables.extend([
            (b"head", head),
            (b"hhea", hhea),
            (b"name", name_table(&[(1, family), (2, sub)])),
            (b"post", post),
        ]);
        build_sfnt(0x0001_0000, &tables)
    }

    /// A `cmap` giving each of `chars` (sorted) a glyph: a format 4 subtable
    /// for those of the Basic Multilingual Plane, one segment each, and,
    /// when there are others, a format 12 subtable for them all.
    pub(crate) fn cmap_table(chars: &[char]) -> Vec<u8> {
        let push16 = |out: &mut Vec<u8>, v: u16| out.extend_from_slice(&v.to_be_bytes());
        let push32 = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_be_bytes());
        let bmp: Vec<u16> = chars
            .iter()
            .filter_map(|c| u16::try_from(*c as u32).ok())
            .collect();
        // Each character its own segment, then the one that ends the table.
        let segments = bmp.len() as u16 + 1;
        let mut four = Vec::new();
        for v in [4, 16 + 8 * segments, 0, 2 * segments, 0, 0, 0] {
            push16(&mut four, v);
        }
        for end in bmp.iter().copied().chain([0xFFFF]) {
            push16(&mut four, end);
        }
        push16(&mut four, 0);
        for start in bmp.iter().copied().chain([0xFFFF]) {
            push16(&mut four, start);
        }
        // Glyph 1, 2, 3 … in order; the last segment maps to glyph 0.
        for (i, c) in bmp.iter().enumerate() {
            push16(&mut four, (i as u16 + 1).wrapping_sub(*c));
        }
        push16(&mut four, 1);
        for _ in 0..segments {
            push16(&mut four, 0);
        }
        let mut twelve = Vec::new();
        if bmp.len() < chars.len() {
            push16(&mut twelve, 12);
            push16(&mut twelve, 0);
            push32(&mut twelve, 16 + 12 * chars.len() as u32);
            push32(&mut twelve, 0);
            push32(&mut twelve, chars.len() as u32);
            for (i, c) in chars.iter().enumerate() {
                push32(&mut twelve, *c as u32);
                push32(&mut twelve, *c as u32);
                push32(&mut twelve, i as u32 + 1);
            }
        }
        let records = if twelve.is_empty() { 1 } else { 2 };
        let mut out = Vec::new();
        push16(&mut out, 0);
        push16(&mut out, records);
        let first = 4 + 8 * records as u32;
        for v in [3u16, 1] {
            push16(&mut out, v);
        }
        push32(&mut out, first);
        if !twelve.is_empty() {
            for v in [3u16, 10] {
                push16(&mut out, v);
            }
            push32(&mut out, first + four.len() as u32);
        }
        out.extend_from_slice(&four);
        out.extend_from_slice(&twelve);
        out
    }

    #[test]
    fn reads_names_styles_and_metrics() {
        let bytes = fake_face("Test Mono", "Bold Italic", 700, true, true);
        let mut src: &[u8] = &bytes;
        assert_eq!(face_count(&mut src), Some(1));
        let info = read_face(&mut src, 0).unwrap();
        assert_eq!(info.family, "Test Mono");
        assert_eq!(info.subfamily, "Bold Italic");
        assert_eq!(info.weight, 700);
        assert!(info.italic && info.monospace && !info.cff);
        let m = info.metrics;
        assert_eq!(m.units_per_em, 2048);
        assert_eq!((m.ascender, m.descender, m.line_gap), (1854, -434, 67));
        assert_eq!((m.underline_position, m.underline_thickness), (-217, 150));
        assert_eq!((m.strikeout_position, m.strikeout_size), (530, 102));
        assert_eq!((m.x_height, m.cap_height), (1062, 1466));
        assert_eq!(m.advance_width_max, 2400);
    }

    #[test]
    fn typographic_family_wins_over_legacy() {
        let name = name_table(&[(1, "Foo Light"), (2, "Regular"), (16, "Foo"), (17, "Light")]);
        let mut head = vec![0u8; 54];
        head[18..20].copy_from_slice(&1000u16.to_be_bytes());
        let bytes = build_sfnt(OTTO, &[(b"head", head), (b"name", name)]);
        let info = read_face(&mut &bytes[..], 0).unwrap();
        assert_eq!(
            (info.family.as_str(), info.subfamily.as_str()),
            ("Foo", "Light")
        );
        assert!(info.cff);
        assert_eq!(info.weight, 400);
    }

    /// A face with its glyphs in Apple's `hvgl` alone can't be drawn, one
    /// with `glyf` or `CFF ` as well can.
    #[test]
    fn a_face_of_hvgl_glyphs_alone_is_undrawable() {
        let mut head = vec![0u8; 54];
        head[18..20].copy_from_slice(&1000u16.to_be_bytes());
        let name = || name_table(&[(1, "PingFang SC")]);
        let face = |tables: &[(&[u8; 4], Vec<u8>)]| {
            let bytes = build_sfnt(0x0001_0000, tables);
            read_face(&mut &bytes[..], 0).unwrap()
        };
        let hvgl = face(&[
            (b"head", head.clone()),
            (b"hvgl", vec![0; 8]),
            (b"name", name()),
        ]);
        assert!(hvgl.undrawable);
        let both = face(&[
            (b"glyf", vec![0; 8]),
            (b"head", head.clone()),
            (b"hvgl", vec![0; 8]),
            (b"name", name()),
        ]);
        assert!(!both.undrawable);
        assert!(!face(&[(b"head", head), (b"name", name())]).undrawable);
    }

    /// A family named in English in a Mac record alone, and in other
    /// languages in Windows ones, is the English name (Geeza Pro on macOS,
    /// whose Windows records are in Urdu, Hindi and Arabic).
    #[test]
    fn the_english_name_wins_over_other_languages() {
        // (platform, encoding, language, text) records of name 1.
        let table = |records: &[(u16, u16, u16, &str)]| {
            let mut head = Vec::new();
            let mut strings: Vec<u8> = Vec::new();
            for &(platform, encoding, language, text) in records {
                let raw: Vec<u8> = if platform == 1 {
                    text.bytes().collect()
                } else {
                    text.encode_utf16().flat_map(u16::to_be_bytes).collect()
                };
                for v in [
                    platform,
                    encoding,
                    language,
                    1,
                    raw.len() as u16,
                    strings.len() as u16,
                ] {
                    head.extend_from_slice(&v.to_be_bytes());
                }
                strings.extend(raw);
            }
            let mut out = Vec::new();
            for v in [0u16, records.len() as u16, 6 + head.len() as u16] {
                out.extend_from_slice(&v.to_be_bytes());
            }
            out.extend(head);
            out.extend(strings);
            out
        };
        let geeza = table(&[
            (1, 0, 0, "Geeza Pro"),
            (3, 1, 0x420, "\u{6AF}\u{6CC}\u{632}\u{627}"),
            (3, 1, 0xC01, "\u{62C}\u{64A}\u{632}\u{629}"),
        ]);
        assert_eq!(name_string(&geeza, 1).as_deref(), Some("Geeza Pro"));
        // US English Windows first, then the Unicode platform's.
        let both = table(&[(1, 0, 0, "Mac"), (3, 1, 0x409, "Windows")]);
        assert_eq!(name_string(&both, 1).as_deref(), Some("Windows"));
        let unicode = table(&[(3, 1, 0x411, "\u{65E5}"), (0, 3, 0, "Unicode")]);
        assert_eq!(name_string(&unicode, 1).as_deref(), Some("Unicode"));
        // Another language's Windows name before a French Mac one.
        let french = table(&[(1, 0, 2, "Nom"), (3, 1, 0x411, "\u{65E5}")]);
        assert_eq!(name_string(&french, 1).as_deref(), Some("\u{65E5}"));
    }

    #[test]
    fn collections_list_every_face() {
        let a = fake_face("A", "Regular", 400, false, false);
        let b = fake_face("B", "Bold", 700, false, false);
        // ttcf header: tag, version, count, two offsets; faces follow. Each
        // face's table offsets are relative to the file, so shift them.
        let header_len = 12 + 8;
        let mut out = Vec::new();
        out.extend_from_slice(b"ttcf");
        out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        out.extend_from_slice(&2u32.to_be_bytes());
        let shift = |face: &[u8], base: usize| {
            let mut f = face.to_vec();
            let n = u16::from_be_bytes([f[4], f[5]]) as usize;
            for i in 0..n {
                let at = 12 + i * 16 + 8;
                let off = u32::from_be_bytes(f[at..at + 4].try_into().unwrap()) + base as u32;
                f[at..at + 4].copy_from_slice(&off.to_be_bytes());
            }
            f
        };
        let a_off = header_len;
        let b_off = a_off + a.len();
        out.extend_from_slice(&(a_off as u32).to_be_bytes());
        out.extend_from_slice(&(b_off as u32).to_be_bytes());
        out.extend_from_slice(&shift(&a, a_off));
        out.extend_from_slice(&shift(&b, b_off));
        let faces = read_faces(&mut &out[..]);
        assert_eq!(faces.len(), 2);
        assert_eq!(faces[0].1.family, "A");
        assert_eq!((faces[1].1.family.as_str(), faces[1].1.weight), ("B", 700));
    }

    #[test]
    fn a_face_says_which_blocks_it_is_for() {
        // Bits 13 (Arabic) and 24 (Thai) of the first word, 70 (Tibetan) of
        // the third.
        let bytes = fake_script_face("Ranges", &[13, 24, 70], &[]);
        let info = read_face(&mut &bytes[..], 0).unwrap();
        assert_eq!(info.ranges, [1 << 13 | 1 << 24, 0, 1 << 6, 0]);
        assert!(info.declares(13) && info.declares(24) && info.declares(70));
        assert!(!info.declares(11) && !info.declares(69) && !info.declares(200));
        let plain = fake_face("Plain", "Regular", 400, false, false);
        assert_eq!(read_face(&mut &plain[..], 0).unwrap().ranges, [0; 4]);
    }

    #[test]
    fn a_faces_cmap_says_which_characters_it_has() {
        let bytes = fake_script_face("Some", &[], &['A', 'é', 'ก', 'ข', '\u{FFFD}']);
        let has = |c| has_char(&mut &bytes[..], 0, c);
        assert!(has('A') && has('é') && has('ก') && has('ข') && has('\u{FFFD}'));
        assert!(!has('B') && !has('@') && !has('ค') && !has('\u{0E00}') && !has('\u{FFFF}'));
        // Past the Basic Multilingual Plane: the format 12 subtable, which
        // then answers for the rest too.
        assert!(!has('\u{1E900}'));
        let bytes = fake_script_face("More", &[], &['A', 'ก', '\u{1E900}', '\u{1E943}']);
        let has = |c| has_char(&mut &bytes[..], 0, c);
        assert!(has('A') && has('ก') && has('\u{1E900}') && has('\u{1E943}'));
        assert!(!has('B') && !has('\u{1E901}') && !has('\u{10FFFF}'));
        // No cmap, or not a font.
        let plain = fake_face("Plain", "Regular", 400, false, false);
        assert!(!has_char(&mut &plain[..], 0, 'A'));
        assert!(!has_char(&mut &b"garbage"[..], 0, 'A'));
    }

    #[test]
    fn cmap_segments_map_through_the_glyph_array_too() {
        // One format 4 subtable, two segments: 'a'..='c' through the glyph
        // array (glyphs 7, 0, 9), then the closing one.
        let mut four: Vec<u16> = vec![4, 0, 0, 4, 0, 0, 0];
        four.extend([0x63, 0xFFFF, 0, 0x61, 0xFFFF]);
        // Deltas, then offsets: the first segment's glyphs are 4 bytes on
        // from its own offset.
        four.extend([0, 1, 4, 0]);
        four.extend([7, 0, 9]);
        let mut cmap: Vec<u8> = Vec::new();
        for v in [0u16, 1, 0, 3, 0, 12] {
            cmap.extend_from_slice(&v.to_be_bytes());
        }
        for v in four {
            cmap.extend_from_slice(&v.to_be_bytes());
        }
        assert_eq!(cmap_glyph(&cmap, 'a' as u32), Some(7));
        assert_eq!(cmap_glyph(&cmap, 'b' as u32), None, "glyph 0 is no glyph");
        assert_eq!(cmap_glyph(&cmap, 'c' as u32), Some(9));
        assert_eq!(cmap_glyph(&cmap, 'd' as u32), None);
        assert_eq!(cmap_glyph(&cmap, 0x1F600), None);
        // A table cut short answers nothing rather than reading past it.
        for len in 0..cmap.len() {
            let _ = cmap_glyph(&cmap[..len], 'c' as u32);
        }
        // A "last resort" subtable (format 13) isn't coverage.
        let mut last: Vec<u8> = Vec::new();
        for v in [0u16, 1, 3, 10, 0, 12, 13, 0] {
            last.extend_from_slice(&v.to_be_bytes());
        }
        for v in [28u32, 0, 1, 0, 0x10FFFF, 1] {
            last.extend_from_slice(&v.to_be_bytes());
        }
        assert_eq!(cmap_glyph(&last, 'a' as u32), None);
    }

    #[test]
    fn garbage_is_not_a_font() {
        assert_eq!(face_count(&mut &b"hello world!"[..]), None);
        assert!(read_faces(&mut &b"\x00\x01"[..]).is_empty());
    }
}
