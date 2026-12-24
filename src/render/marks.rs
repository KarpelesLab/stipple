//! Marks in fonts that lack the tables for them, classed and placed as
//! HarfBuzz classes and places them.
//!
//! - A font whose `GDEF` classes no glyph (Apple's SF fonts), or that has no
//!   `GDEF` (Helvetica, Geneva, Lucida Grande, Menlo …), has its glyphs
//!   classed by the characters its `cmap` maps to them ([`classify`]), as
//!   HarfBuzz classes them in such a font (`hb_synthesize_glyph_classes`): a
//!   nonspacing mark's glyph is a mark (but a default-ignorable one's: a
//!   variation selector, the COMBINING GRAPHEME JOINER), any other a base. A
//!   glyph no character maps to, that a substitution puts in, has the class
//!   of the glyph it takes the place of, as HarfBuzz gives it
//!   (`_set_glyph_class`): a ligature of bases is a ligature, of marks a
//!   mark, of a base and the marks after it a base. The classes go into
//!   stipple's copy of the font's layout tables as a `GDEF` glyph class
//!   table ([`with_glyph_classes`]), so that a lookup that skips marks skips
//!   them (a kerning pair with an accent between its letters is kerned) and
//!   a mark takes no room.
//! - In a font with no `GPOS`, no `kerx` and no cross-stream `kern`
//!   (Georgia, Geneva, Helvetica, Times, Lucida Grande, SF Mono …), the marks
//!   after a base in left-to-right text are placed by their combining class
//!   against the base's box ([`Fallback`]), as HarfBuzz places them
//!   (`_hb_ot_shape_fallback_mark_position`): centered over or under the
//!   base's advance, or at its left or right edge, a sixteenth of an em
//!   away, each mark of a class stacked on the one before; on a ligature,
//!   over the part of it the mark follows. The boxes are the `glyf`
//!   table's, or the CFF outlines'.
//! - A mark-to-mark lookup stacks a mark on a mark alone
//!   ([`mark_to_mark_on_marks_only`]).
//!
//! The classes are per glyph, where HarfBuzz's are per character: a glyph
//! the `cmap` maps both a mark and another character to (Hiragino's acute
//! is U+0301 and U+00B4, its low line U+0332 and U+005F) is a base here, so
//! that the spacing character keeps its room.

use super::normalize;
use intl::unicode::GeneralCategory;
use oxideav_ttf::{Font, ShapedGlyph};

/// `GDEF`'s glyph classes.
pub(super) const BASE: u8 = 1;
pub(super) const LIGATURE: u8 = 2;
pub(super) const MARK: u8 = 3;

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

/// The 16-bit word at `at`, as an offset or a count.
fn word(b: &[u8], at: usize) -> Option<usize> {
    be16(b, at).map(usize::from)
}

/// A glyph of a mark character (a nonspacing, spacing or enclosing mark),
/// as fallback positioning reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Mark {
    /// Whether the character is a nonspacing mark (`Mn`).
    pub(super) nonspacing: bool,
    /// Its combining class, as HarfBuzz places it by ([`placement_class`]):
    /// 0 for a mark it leaves where it is.
    pub(super) class: u8,
}

/// What the characters a font's glyphs come from make them.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Glyphs {
    /// Each glyph's class ([`BASE`], [`LIGATURE`] or [`MARK`]).
    pub(super) classes: Vec<u8>,
    /// The glyphs of mark characters, by glyph.
    pub(super) marks: Vec<(u16, Mark)>,
}

impl Glyphs {
    pub(super) fn class(&self, gid: u16) -> u8 {
        self.classes.get(usize::from(gid)).copied().unwrap_or(BASE)
    }
}

/// Whether `gdef`, a font's `GDEF` table, classes any glyph (HarfBuzz's
/// `has_glyph_classes`: its glyph class table lists one).
pub(super) fn has_glyph_classes(gdef: &[u8]) -> bool {
    let Some(at) = word(gdef, 4).filter(|&at| at > 0) else {
        return false;
    };
    match be16(gdef, at) {
        Some(1) => word(gdef, at + 4).is_some_and(|n| n > 0),
        Some(2) => {
            let n = word(gdef, at + 2).unwrap_or(0);
            (0..n).any(|r| {
                let range = at + 4 + 6 * r;
                matches!((be16(gdef, range), be16(gdef, range + 2)), (Some(a), Some(b)) if a <= b)
            })
        }
        _ => false,
    }
}

/// The class `gdef`'s glyph class table gives `gid` (0 for none).
pub(super) fn gdef_class(gdef: &[u8], gid: u16) -> u16 {
    word(gdef, 4)
        .filter(|&at| at > 0)
        .and_then(|at| class_of(gdef.get(at..)?, gid))
        .unwrap_or(0)
}

/// The class a ClassDef table gives `gid`.
fn class_of(class_def: &[u8], gid: u16) -> Option<u16> {
    match be16(class_def, 0)? {
        1 => {
            let start = be16(class_def, 2)?;
            let i = gid.checked_sub(start)?;
            if usize::from(i) >= word(class_def, 4)? {
                return Some(0);
            }
            be16(class_def, 6 + 2 * usize::from(i))
        }
        2 => {
            let n = word(class_def, 2)?;
            let (mut lo, mut hi) = (0, n);
            while lo < hi {
                let mid = (lo + hi) / 2;
                let range = 4 + 6 * mid;
                let (first, last) = (be16(class_def, range)?, be16(class_def, range + 2)?);
                if gid < first {
                    hi = mid;
                } else if gid > last {
                    lo = mid + 1;
                } else {
                    return be16(class_def, range + 4);
                }
            }
            Some(0)
        }
        _ => None,
    }
}

/// Each character `cmap` maps, and its glyph, from the subtable
/// `oxideav-ttf` looks characters up in (the same ranking: a 32-bit
/// Unicode subtable, else a 16-bit one, …). Nothing for a subtable of a
/// format no font here uses for text (2, 8, 13).
fn mappings(cmap: &[u8], mut each: impl FnMut(u32, u16)) {
    let mut best: Option<(u32, usize)> = None;
    for i in 0..word(cmap, 2).unwrap_or(0) {
        let rec = 4 + 8 * i;
        let (Some(platform), Some(encoding), Some(at)) =
            (be16(cmap, rec), be16(cmap, rec + 2), be32(cmap, rec + 4))
        else {
            return;
        };
        let at = at as usize;
        let format_score = match be16(cmap, at) {
            Some(12) => 400,
            Some(8) => 350,
            Some(4) => 300,
            Some(10) => 250,
            Some(6) => 200,
            Some(0) => 100,
            Some(2) => 60,
            Some(13) => 50,
            _ => continue,
        };
        let platform_score = match (platform, encoding) {
            (0, _) => 30,
            (3, 10) => 25,
            (3, 1) => 20,
            _ => 5,
        };
        let rank = format_score + platform_score;
        if best.is_none_or(|(r, _)| rank > r) {
            best = Some((rank, at));
        }
    }
    let Some((_, at)) = best else {
        return;
    };
    let Some(sub) = cmap.get(at..) else {
        return;
    };
    let mut emit = |c: u32, g: u32| {
        if let Ok(g) = u16::try_from(g)
            && g != 0
        {
            each(c, g);
        }
    };
    match be16(sub, 0) {
        Some(0) => {
            for c in 0..256 {
                emit(c, u32::from(*sub.get(6 + c as usize).unwrap_or(&0)));
            }
        }
        Some(4) => {
            let segs = word(sub, 6).unwrap_or(0) / 2;
            let (ends, starts, deltas, ranges) = (14, 16 + 2 * segs, 16 + 4 * segs, 16 + 6 * segs);
            for s in 0..segs {
                let (Some(end), Some(start), Some(delta), Some(range)) = (
                    be16(sub, ends + 2 * s),
                    be16(sub, starts + 2 * s),
                    be16(sub, deltas + 2 * s),
                    be16(sub, ranges + 2 * s),
                ) else {
                    return;
                };
                for c in start..=end.min(0xFFFE) {
                    let g = if range == 0 {
                        c.wrapping_add(delta)
                    } else {
                        let at = ranges + 2 * s + usize::from(range) + 2 * usize::from(c - start);
                        match be16(sub, at) {
                            Some(0) | None => 0,
                            Some(g) => g.wrapping_add(delta),
                        }
                    };
                    emit(u32::from(c), u32::from(g));
                }
            }
        }
        Some(6) => {
            let (first, n) = (be16(sub, 6).unwrap_or(0), word(sub, 8).unwrap_or(0));
            for k in 0..n {
                emit(
                    u32::from(first) + k as u32,
                    be16(sub, 10 + 2 * k).map_or(0, u32::from),
                );
            }
        }
        Some(10) => {
            let (first, n) = (
                be32(sub, 12).unwrap_or(0),
                be32(sub, 16).unwrap_or(0) as usize,
            );
            for k in 0..n.min(0x11_0000) {
                emit(first + k as u32, be16(sub, 20 + 2 * k).map_or(0, u32::from));
            }
        }
        Some(12) => {
            for k in 0..be32(sub, 12).unwrap_or(0) as usize {
                let group = 16 + 12 * k;
                let (Some(start), Some(end), Some(glyph)) =
                    (be32(sub, group), be32(sub, group + 4), be32(sub, group + 8))
                else {
                    return;
                };
                for c in start..=end.min(0x10_FFFF) {
                    emit(c, glyph + (c - start));
                }
            }
        }
        _ => {}
    }
}

/// What substitutions put in for the glyphs they take, but where the glyph
/// they put in is one a character maps to (whose class is that of the
/// character).
#[derive(Default)]
struct Edges {
    /// A glyph for one: a single substitution, and each glyph of a
    /// multiple substitution (`true`).
    ones: Vec<(u16, u16, bool)>,
    /// A ligature: where its parts start in `parts`, how many, and the
    /// glyph it puts in.
    ligatures: Vec<(u32, u16, u16)>,
    parts: Vec<u16>,
}

/// The glyphs of a coverage table, in coverage order.
fn coverage(table: &[u8]) -> Vec<u16> {
    match be16(table, 0) {
        Some(1) => (0..word(table, 2).unwrap_or(0))
            .map_while(|i| be16(table, 4 + 2 * i))
            .collect(),
        Some(2) => {
            let mut out = Vec::new();
            for r in 0..word(table, 2).unwrap_or(0) {
                let (Some(first), Some(last)) = (be16(table, 4 + 6 * r), be16(table, 6 + 6 * r))
                else {
                    break;
                };
                out.extend(first..=last.max(first));
            }
            out
        }
        _ => Vec::new(),
    }
}

/// Every substitution of `gsub`'s lookups (but the contextual ones, whose
/// substitutions are lookups of their own, and the alternates), whatever
/// feature lists them, that puts in a glyph `wanted` says is wanted.
fn edges(gsub: &[u8], wanted: &dyn Fn(u16) -> bool) -> Edges {
    let mut out = Edges::default();
    let Some(list) = word(gsub, 8).filter(|&at| at > 0) else {
        return out;
    };
    for k in 0..word(gsub, list).unwrap_or(0) {
        let Some(lookup) = word(gsub, list + 2 + 2 * k).map(|at| list + at) else {
            break;
        };
        let kind = word(gsub, lookup).unwrap_or(0);
        for s in 0..word(gsub, lookup + 4).unwrap_or(0) {
            let Some(mut sub) = word(gsub, lookup + 6 + 2 * s).map(|at| lookup + at) else {
                break;
            };
            let mut kind = kind;
            if kind == 7 {
                // An extension: the type and the 32-bit offset of the
                // subtable it stands for.
                let (Some(real), Some(at)) = (word(gsub, sub + 2), be32(gsub, sub + 4)) else {
                    continue;
                };
                kind = real;
                sub += at as usize;
            }
            if let Some(table) = gsub.get(sub..) {
                subtable_edges(table, kind, wanted, &mut out);
            }
        }
    }
    out
}

fn subtable_edges(t: &[u8], kind: usize, wanted: &dyn Fn(u16) -> bool, out: &mut Edges) {
    let covered = || {
        word(t, 2)
            .and_then(|at| t.get(at..))
            .map(coverage)
            .unwrap_or_default()
    };
    // The table at the offset in the array at `at`, for coverage index `i`.
    let item = |at: usize, i: usize| word(t, at + 2 * i).and_then(|o| t.get(o..));
    match (kind, be16(t, 0)) {
        (1, Some(1)) => {
            let delta = be16(t, 4).unwrap_or(0);
            for from in covered() {
                let to = from.wrapping_add(delta);
                if wanted(to) {
                    out.ones.push((from, to, false));
                }
            }
        }
        (1, Some(2)) => {
            for (i, from) in covered().into_iter().enumerate() {
                if let Some(to) = be16(t, 6 + 2 * i).filter(|&to| wanted(to)) {
                    out.ones.push((from, to, false));
                }
            }
        }
        // Not alternate substitutions (3), which no default feature uses
        // (Hiragino's `aalt` and `jp78` have 50,000 of them).
        (2, Some(1)) => {
            for (i, from) in covered().into_iter().enumerate() {
                let Some(seq) = item(6, i) else { break };
                for k in 0..word(seq, 0).unwrap_or(0) {
                    if let Some(to) = be16(seq, 2 + 2 * k).filter(|&to| wanted(to)) {
                        out.ones.push((from, to, true));
                    }
                }
            }
        }
        (4, Some(1)) => {
            for (i, first) in covered().into_iter().enumerate() {
                let Some(set) = item(6, i) else { break };
                for l in 0..word(set, 0).unwrap_or(0) {
                    let Some(lig) = word(set, 2 + 2 * l).and_then(|o| set.get(o..)) else {
                        break;
                    };
                    let (Some(to), Some(n)) = (be16(lig, 0), word(lig, 2)) else {
                        break;
                    };
                    let parts: Option<Vec<u16>> = (1..n).map(|c| be16(lig, 2 + 2 * c)).collect();
                    if let (true, Some(parts), Ok(len)) =
                        (wanted(to), parts, u16::try_from(n.max(1)))
                    {
                        let start = u32::try_from(out.parts.len()).unwrap_or(u32::MAX);
                        out.parts.push(first);
                        out.parts.extend(parts);
                        out.ligatures.push((start, len, to));
                    }
                }
            }
        }
        (8, Some(1)) => {
            // Reverse chaining single substitution: its substitutes come
            // after the backtrack and lookahead coverage tables.
            let back = word(t, 4).unwrap_or(0);
            let ahead_at = 6 + 2 * back;
            let ahead = word(t, ahead_at).unwrap_or(0);
            let subst = ahead_at + 2 + 2 * ahead;
            for (i, from) in covered().into_iter().enumerate() {
                if let Some(to) = be16(t, subst + 2 + 2 * i).filter(|&to| wanted(to)) {
                    out.ones.push((from, to, false));
                }
            }
        }
        _ => {}
    }
}

/// Whether `u` is among the ideographs, syllables and private use
/// characters, none of them a mark: their category isn't looked up.
fn no_marks(u: u32) -> bool {
    matches!(u,
        0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xAC00..=0xD7A3
        | 0xE000..=0xF8FF
        | 0x2_0000..=0x3_FFFF
        | 0xF_0000..)
}

/// Each glyph of a font of `num_glyphs` glyphs classed from the characters
/// its `cmap` maps to it, and the substitutions of its `gsub` that put in
/// the glyphs no character maps to (see the module's docs).
pub(super) fn classify(cmap: &[u8], gsub: Option<&[u8]>, num_glyphs: u16) -> Glyphs {
    let n = usize::from(num_glyphs);
    // 0: no character maps to it (yet).
    let mut class = vec![0u8; n];
    let mut mark: Vec<Option<Mark>> = vec![None; n];
    let mut spacing = vec![false; n];
    mappings(cmap, |c, g| {
        let g = usize::from(g);
        let Some(c) = char::from_u32(c).filter(|_| g < n) else {
            return;
        };
        let category = if no_marks(c as u32) {
            GeneralCategory::OtherLetter
        } else {
            intl::unicode::general_category(c)
        };
        let nonspacing = category == GeneralCategory::NonspacingMark;
        let synthesized = if nonspacing && !intl::unicode::is_default_ignorable(c) {
            MARK
        } else {
            BASE
        };
        class[g] = match class[g] {
            0 => synthesized,
            was => was.min(synthesized),
        };
        if category.is_mark() {
            if mark[g].is_none() {
                mark[g] = Some(Mark {
                    nonspacing,
                    class: placement_class(c),
                });
            }
        } else {
            spacing[g] = true;
        }
    });
    for (m, &spacing) in mark.iter_mut().zip(&spacing) {
        if spacing {
            *m = None;
        }
    }
    // The glyphs substitutions put in: each the class of what it takes
    // the place of. A glyph reached more than one way is a base if any
    // makes it one, then a ligature: the classes only fall, and a mark
    // stays one only while every way makes it one.
    let edges = match gsub {
        Some(gsub) => {
            let mapped: Vec<bool> = class.iter().map(|&c| c != 0).collect();
            edges(gsub, &|to| mapped.get(usize::from(to)) == Some(&false))
        }
        None => Edges::default(),
    };
    // What a glyph reached so far is: its class (0 if not reached).
    let reached = |class: &[u8], g: u16| class.get(usize::from(g)).copied().filter(|&c| c != 0);
    // `to` reached as `c`, with `m`: whether that changed what it is.
    let merge = |class: &mut [u8], mark: &mut [Option<Mark>], to: u16, c: u8, m: Option<Mark>| {
        let to = usize::from(to);
        let (new_class, new_mark) = match class[to] {
            0 => (c, m),
            was => (was.min(c), m.and(mark[to])),
        };
        let changed = new_class != class[to] || new_mark != mark[to];
        (class[to], mark[to]) = (new_class, new_mark);
        changed
    };
    for _ in 0..16 {
        let mut changed = false;
        for &(from, to, multiple) in &edges.ones {
            let Some(c) = reached(&class, from) else {
                continue;
            };
            let c = if multiple && c == LIGATURE { BASE } else { c };
            let m = mark[usize::from(from)];
            changed |= merge(&mut class, &mut mark, to, c, m);
        }
        for &(start, len, to) in &edges.ligatures {
            let parts = &edges.parts[start as usize..start as usize + usize::from(len)];
            let Some(first) = reached(&class, parts[0]) else {
                continue;
            };
            let mut rest_marks = true;
            if !parts[1..].iter().all(|&g| {
                let c = reached(&class, g);
                rest_marks &= c == Some(MARK);
                c.is_some()
            }) {
                continue;
            }
            let c = match first {
                BASE if rest_marks => BASE,
                MARK if rest_marks => MARK,
                _ => LIGATURE,
            };
            // A ligature that takes a nonspacing mark first is no mark
            // (HarfBuzz makes it a letter).
            let m = mark[usize::from(parts[0])].filter(|m| !(c == LIGATURE && m.nonspacing));
            changed |= merge(&mut class, &mut mark, to, c, m);
        }
        if !changed {
            break;
        }
    }
    let marks = mark
        .iter()
        .enumerate()
        .filter_map(|(g, m)| Some((g as u16, (*m)?)))
        .collect();
    for c in &mut class {
        if *c == 0 {
            *c = BASE;
        }
    }
    Glyphs {
        classes: class,
        marks,
    }
}

/// `gdef` (a font's `GDEF` table, or none) with `classes` as its glyph
/// class table: the table's header, the class table, then the rest of the
/// table, each offset in the header moved past the class table. `None`
/// where an offset would then not fit.
pub(super) fn with_glyph_classes(gdef: Option<&[u8]>, classes: &[u8]) -> Option<Vec<u8>> {
    // ClassDef format 2: a range for each run of glyphs of one class.
    let mut ranges: Vec<[u16; 3]> = Vec::new();
    for (g, &c) in classes.iter().enumerate() {
        let g = u16::try_from(g).ok()?;
        match ranges.last_mut() {
            Some(r) if r[2] == u16::from(c) && r[1] + 1 == g => r[1] = g,
            _ if c != 0 => ranges.push([g, g, u16::from(c)]),
            _ => {}
        }
    }
    let mut class_def = Vec::with_capacity(4 + 6 * ranges.len());
    class_def.extend(2u16.to_be_bytes());
    class_def.extend(u16::try_from(ranges.len()).ok()?.to_be_bytes());
    for r in &ranges {
        r.iter().for_each(|v| class_def.extend(v.to_be_bytes()));
    }
    let Some(gdef) = gdef else {
        // Version 1.0, its class table right after the header.
        let mut out = vec![0, 1, 0, 0, 0, 12, 0, 0, 0, 0, 0, 0];
        out.extend(class_def);
        return Some(out);
    };
    let minor = be16(gdef, 2)?;
    let (header, short, long): (usize, &[usize], Option<usize>) = match minor {
        0 | 1 => (12, &[6, 8, 10], None),
        2 => (14, &[6, 8, 10, 12], None),
        _ => (18, &[6, 8, 10, 12], Some(14)),
    };
    let shift = class_def.len();
    let mut out = gdef.get(..header)?.to_vec();
    out[4..6].copy_from_slice(&u16::try_from(header).ok()?.to_be_bytes());
    for &at in short {
        let offset = word(gdef, at)?;
        if offset > 0 {
            let moved = u16::try_from(offset + shift).ok()?;
            out[at..at + 2].copy_from_slice(&moved.to_be_bytes());
        }
    }
    if let Some(at) = long {
        let offset = be32(gdef, at)?;
        if offset > 0 {
            let moved = offset.checked_add(u32::try_from(shift).ok()?)?;
            out[at..at + 4].copy_from_slice(&moved.to_be_bytes());
        }
    }
    out.extend(class_def);
    out.extend_from_slice(gdef.get(header..)?);
    Some(out)
}

/// In each mark-to-mark lookup of `gpos` (LookupType 6, or an extension of
/// one), no anchor for a glyph `is_mark` says isn't a mark to stack another
/// mark on: HarfBuzz stacks a mark only on one `GDEF` (or, for a font
/// without classes, the character) calls a mark (`MarkMarkPosFormat1::apply`),
/// `oxideav-ttf` (0.1.11) on any glyph the lookup has an anchor for.
/// Liberation Sans classes its combining accents as bases, and has anchors
/// to stack them: HarfBuzz leaves the acute of x̄́ where it is.
pub(super) fn mark_to_mark_on_marks_only(gpos: &mut [u8], is_mark: impl Fn(u16) -> bool) {
    let Some(list) = word(gpos, 8).filter(|&at| at > 0) else {
        return;
    };
    for k in 0..word(gpos, list).unwrap_or(0) {
        let Some(lookup) = word(gpos, list + 2 + 2 * k).map(|at| list + at) else {
            return;
        };
        let kind = word(gpos, lookup).unwrap_or(0);
        for s in 0..word(gpos, lookup + 4).unwrap_or(0) {
            let Some(mut sub) = word(gpos, lookup + 6 + 2 * s).map(|at| lookup + at) else {
                break;
            };
            let mut kind = kind;
            if kind == 9 {
                let (Some(real), Some(at)) = (word(gpos, sub + 2), be32(gpos, sub + 4)) else {
                    continue;
                };
                kind = real;
                sub += at as usize;
            }
            if kind != 6 || be16(gpos, sub) != Some(1) {
                continue;
            }
            let (Some(cov), Some(classes), Some(array)) = (
                word(gpos, sub + 4),
                word(gpos, sub + 6),
                word(gpos, sub + 10),
            ) else {
                continue;
            };
            let Some(glyphs) = gpos.get(sub + cov..).map(coverage) else {
                continue;
            };
            let array = sub + array;
            let count = word(gpos, array).unwrap_or(0);
            for (i, gid) in glyphs.into_iter().enumerate().take(count) {
                if is_mark(gid) {
                    continue;
                }
                let at = array + 2 + 2 * classes * i;
                if let Some(record) = gpos.get_mut(at..at + 2 * classes) {
                    record.fill(0);
                }
            }
        }
    }
}

/// The canonical combining classes HarfBuzz's fallback positioning places
/// marks by.
mod class {
    pub(super) const ATTACHED_BELOW_LEFT: u8 = 200;
    pub(super) const ATTACHED_BELOW: u8 = 202;
    pub(super) const ATTACHED_ABOVE: u8 = 214;
    pub(super) const ATTACHED_ABOVE_RIGHT: u8 = 216;
    pub(super) const BELOW_LEFT: u8 = 218;
    pub(super) const BELOW: u8 = 220;
    pub(super) const BELOW_RIGHT: u8 = 222;
    pub(super) const ABOVE_LEFT: u8 = 228;
    pub(super) const ABOVE: u8 = 230;
    pub(super) const ABOVE_RIGHT: u8 = 232;
    pub(super) const DOUBLE_BELOW: u8 = 233;
    pub(super) const DOUBLE_ABOVE: u8 = 234;
}

/// The combining class a mark `c` is placed by: HarfBuzz's own
/// (`_hb_modified_combining_class`), with the classes of Hebrew's points,
/// Arabic's and Syriac's vowels and some Thai, Lao and Tibetan signs, which
/// say nothing of where the mark goes, taken for the place they go
/// (`recategorize_combining_class`). 0 for a mark of class 0.
pub(super) fn placement_class(c: char) -> u8 {
    use class::*;
    let modified = normalize::combining_class(c);
    if modified >= 200 {
        return modified;
    }
    let u = c as u32;
    if u & !0xFF == 0x0E00 {
        // Thai and Lao, character by character.
        match (modified, u) {
            (0, 0x0E31 | 0x0E34..=0x0E37 | 0x0E47 | 0x0E4C..=0x0E4E) => return ABOVE_RIGHT,
            (0, 0x0EB1 | 0x0EB4..=0x0EB7 | 0x0EBB | 0x0ECC | 0x0ECD) => return ABOVE,
            (0, 0x0EBC) => return BELOW,
            (_, 0x0E3A) if modified != 0 => return BELOW_RIGHT,
            _ => {}
        }
    }
    // By Unicode's class, which HarfBuzz's modified ones stand for one to
    // one.
    match normalize::unicode_combining_class(c) {
        10..=18 | 20 | 22 => BELOW, // Hebrew: SHEVA … QAMATS, QUBUTS, METEG
        23 => ATTACHED_ABOVE,       // RAFE
        24 => ABOVE_RIGHT,          // SHIN DOT
        19 | 25 => ABOVE_LEFT,      // HOLAM, SIN DOT
        26 => ABOVE,                // VARIKA
        27 | 28 | 30 | 31 | 33..=36 => ABOVE, // Arabic, Syriac
        29 | 32 => BELOW,           // KASRATAN, KASRA
        103 => BELOW_RIGHT,         // Thai SARA U, UU
        107 => ABOVE_RIGHT,         // Thai MAI
        118 => BELOW,               // Lao SIGN U, UU
        122 => ABOVE,               // Lao MAI
        129 | 132 => BELOW,         // Tibetan SIGN AA, U
        130 => ABOVE,               // Tibetan SIGN I
        _ => modified,
    }
}

/// A glyph's extents as HarfBuzz reads them (`hb_glyph_extents_t`), in font
/// units: where its box starts across, its top, its width and its height
/// (down, so not above 0).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Extents {
    x_bearing: i32,
    y_bearing: i32,
    width: i32,
    height: i32,
}

/// Where a face's glyph boxes come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outlines {
    /// Its `glyf` table, whose headers give them.
    Glyf,
    /// Its `CFF ` or `CFF2` table, whose charstrings draw them.
    Cff,
}

/// What fallback mark positioning reads of a face: its marks, each with its
/// box (x min, y min, x max, y max), and every glyph's bottom and top, the
/// box a base's marks are placed against (across, a base's advance stands
/// for its box). A glyph with no outline has a box of zeros, as HarfBuzz
/// reads it.
///
/// The boxes of a font with `glyf` are read from it once. Those of a font
/// with CFF outlines are the outlines' bounds, `oxideav-ttf` drawing them
/// (a base's the first time a mark is placed on it): HarfBuzz takes a
/// curve's control points in, where those bounds are the curve's own, so
/// that a mark whose control points stand out of its curve (Makinas's
/// tilde, 488 to 734 units high with them and 556 to 669 without) sits
/// that much apart.
#[derive(Debug)]
pub(super) struct Fallback {
    /// The glyphs of mark characters, by glyph.
    marks: Vec<(u16, Mark, [i16; 4])>,
    /// Each glyph's y min and y max.
    heights: Heights,
}

#[derive(Debug)]
enum Heights {
    /// Each glyph's, from `glyf`.
    Glyf(Box<[[i16; 2]]>),
    /// Those of the bases marks were placed on so far, from their outlines.
    Cff(std::sync::Mutex<std::collections::HashMap<u16, [i16; 2]>>),
}

impl Fallback {
    /// `marks` (see [`Glyphs::marks`]) placed in a font of `num_glyphs`
    /// glyphs whose `outlines` `bbox` reads: `None` for a font without
    /// marks, or without outlines.
    pub(super) fn new(
        marks: &[(u16, Mark)],
        num_glyphs: u16,
        outlines: Option<Outlines>,
        bbox: impl Fn(u16) -> Option<[i16; 4]>,
    ) -> Option<Fallback> {
        if marks.is_empty() {
            return None;
        }
        let heights = match outlines? {
            Outlines::Glyf => Heights::Glyf(
                (0..num_glyphs)
                    .map(|g| bbox(g).map_or([0; 2], |b| [b[1], b[3]]))
                    .collect(),
            ),
            Outlines::Cff => Heights::Cff(Default::default()),
        };
        let marks = marks
            .iter()
            .map(|&(g, m)| (g, m, bbox(g).unwrap_or_default()))
            .collect();
        Some(Fallback { marks, heights })
    }

    fn mark(&self, gid: u16) -> Option<Mark> {
        self.mark_and_box(gid).map(|m| m.0)
    }

    fn mark_and_box(&self, gid: u16) -> Option<(Mark, [i16; 4])> {
        let i = self.marks.binary_search_by_key(&gid, |m| m.0).ok()?;
        Some((self.marks[i].1, self.marks[i].2))
    }

    /// The extents of base `gid` in `font` (whose outlines a CFF font's
    /// heights come from), drawn at `x_offset`: its top and height from its
    /// box, across its advance.
    fn base_extents(&self, font: &Font<'_>, gid: u16, x_offset: i32) -> Option<Extents> {
        let [y_min, y_max] = match &self.heights {
            Heights::Glyf(heights) => *heights.get(usize::from(gid))?,
            Heights::Cff(heights) => {
                if gid >= font.glyph_count() {
                    return None;
                }
                let mut heights = heights.lock().unwrap_or_else(|e| e.into_inner());
                *heights.entry(gid).or_insert_with(|| {
                    let bounds = font.glyph_outline(gid).ok().and_then(|o| o.bounds);
                    bounds.map_or([0; 2], |b| [b.y_min, b.y_max])
                })
            }
        }
        .map(i32::from);
        Some(Extents {
            // HarfBuzz 15.2's: 8.3 took 0, which a base in a font that
            // places no marks is drawn at anyway.
            x_bearing: x_offset,
            y_bearing: y_min.max(y_max),
            width: i32::from(font.glyph_advance(gid) as u16),
            height: y_min.min(y_max) - y_min.max(y_max),
        })
    }

    /// The extents of mark `gid` in `font`, from its box: across from its
    /// left bearing in `hmtx` in a font with `glyf`, from its box in one
    /// with CFF outlines, as HarfBuzz reads them.
    fn mark_extents(&self, font: &Font<'_>, gid: u16) -> Option<Extents> {
        let [x_min, y_min, x_max, y_max] = self.mark_and_box(gid)?.1.map(i32::from);
        Some(Extents {
            x_bearing: match self.heights {
                Heights::Glyf(_) => i32::from(font.glyph_lsb(gid)),
                Heights::Cff(_) => x_min.min(x_max),
            },
            y_bearing: y_min.max(y_max),
            width: x_max.max(x_min) - x_min.min(x_max),
            height: y_min.min(y_max) - y_min.max(y_max),
        })
    }

    /// Place the marks of `glyphs`, left-to-right text as the lookup engine
    /// positioned it in font units, as HarfBuzz places them where nothing in
    /// the font does: each base's marks against its box, or against the part
    /// of it they go with, for a ligature the lookup engine formed of
    /// `input` (the glyphs it was given, each with its feature mask; a
    /// glyph's cluster is the index in `input` of the glyph it comes from).
    /// `adjust`: a mark zeroed and left in place moves back by its advance,
    /// as HarfBuzz moves one in a font without `GPOS` (and without `morx`).
    ///
    /// A glyph `hidden` says is a default-ignorable character's (one flag
    /// per glyph, or none) is stepped over, as HarfBuzz 15.2 steps over it
    /// (`position_cluster`): it ends no letter's marks, which go on past it.
    /// HarfBuzz 8.3 ended them at one that is no mark (a ZWJ, a ZWNJ),
    /// which took the marks after it on its own box.
    pub(super) fn position(
        &self,
        font: &Font<'_>,
        glyphs: &mut [ShapedGlyph],
        input: &[(u16, u32)],
        hidden: &[bool],
        adjust: bool,
    ) {
        if !glyphs.iter().any(|g| self.mark(g.glyph_id).is_some()) {
            return;
        }
        let parts = Parts::new(font, glyphs, input);
        let hidden = |i: usize| hidden.get(i).copied().unwrap_or(false);
        let mark = |glyphs: &[ShapedGlyph], i: usize| self.mark(glyphs[i].glyph_id).is_some();
        // The run cut where a glyph is neither a mark nor hidden, and in
        // each piece the marks after its first glyph that is no mark.
        let mut start = 0;
        while start < glyphs.len() {
            let mut end = start + 1;
            while end < glyphs.len() && (mark(glyphs, end) || hidden(end)) {
                end += 1;
            }
            if end - start >= 2
                && let Some(base) = (start..end).find(|&i| !mark(glyphs, i))
                && base + 1 < end
            {
                self.around_base(font, glyphs, base, end, &parts, adjust);
            }
            start = end;
        }
    }

    /// `_hb_ot_shape_fallback_mark_position`'s `position_around_base`, for
    /// the marks after `glyphs[base]` up to `end`.
    fn around_base(
        &self,
        font: &Font<'_>,
        glyphs: &mut [ShapedGlyph],
        base: usize,
        end: usize,
        parts: &Parts,
        adjust: bool,
    ) {
        let base_glyph = glyphs[base];
        let extents = self.base_extents(font, base_glyph.glyph_id, base_glyph.x_offset);
        let Some(mut base_extents) = extents else {
            // No box: the marks lose their room, and go home.
            for g in &mut glyphs[base + 1..end] {
                if self.mark(g.glyph_id).is_some_and(|m| m.nonspacing) {
                    if adjust {
                        g.x_offset -= g.x_advance;
                    }
                    g.x_advance = 0;
                }
            }
            return;
        };
        base_extents.y_bearing += base_glyph.y_offset;
        // The parts of a ligature, where it is one.
        let ligature = parts.of(base);
        // Back from the pen after the base to it.
        let (mut x_offset, mut y_offset) = (-base_glyph.x_advance, -base_glyph.y_advance);
        let mut last_part = None;
        let mut last_class = 255;
        let mut part = base_extents;
        let mut cluster = base_extents;
        for (i, g) in glyphs.iter_mut().enumerate().take(end).skip(base + 1) {
            let class = self.mark(g.glyph_id).map_or(0, |m| m.class);
            if class == 0 {
                x_offset -= g.x_advance;
                y_offset -= g.y_advance;
                continue;
            }
            if let Some(ligature) = ligature {
                // The part the mark goes with: the one it follows, the
                // last for a mark after the ligature.
                let n = ligature.len() as i32;
                let at = parts.origin[i];
                let this = ligature
                    .partition_point(|&k| k < at)
                    .clamp(1, ligature.len())
                    - 1;
                if last_part != Some(this) {
                    last_part = Some(this);
                    last_class = 255;
                    part = base_extents;
                    part.x_bearing += this as i32 * part.width / n;
                    part.width /= n;
                }
            }
            if last_class != class {
                last_class = class;
                cluster = part;
            }
            if let Some(mark) = self.mark_extents(font, g.glyph_id) {
                place(g, &mut cluster, mark, class, font.units_per_em());
            }
            g.x_advance = 0;
            g.y_advance = 0;
            g.x_offset += x_offset;
            g.y_offset += y_offset;
        }
    }
}

/// The ligatures among a run's positioned glyphs, the lookup engine having
/// formed them of the glyphs it was given, as HarfBuzz numbers their parts
/// (`ligate_input`): a ligature takes the place of the glyph it starts
/// with, the glyphs it was formed of after that one are gone, and a mark it
/// stepped over stays, after it. A ligature of a letter and the marks
/// after it, or of marks, is none (HarfBuzz gives those no parts).
struct Parts {
    /// The index of the input glyph each positioned glyph comes from.
    origin: Vec<usize>,
    /// The ligatures: the index of each among the positioned glyphs, and
    /// where its parts start and end in `starts`.
    ligatures: Vec<(usize, usize, usize)>,
    /// Each ligature's parts: the index of the input glyph each starts
    /// with, in order.
    starts: Vec<usize>,
}

impl Parts {
    fn new(font: &Font<'_>, glyphs: &[ShapedGlyph], input: &[(u16, u32)]) -> Parts {
        let origin: Vec<usize> = glyphs.iter().map(|g| g.cluster as usize).collect();
        let mut parts = Parts {
            ligatures: Vec::new(),
            starts: Vec::new(),
            origin,
        };
        let mut kept = vec![false; input.len()];
        for &at in &parts.origin {
            if let Some(k) = kept.get_mut(at) {
                *k = true;
            }
        }
        if !kept.contains(&false) {
            // Nothing was taken into a ligature.
            return parts;
        }
        let is_mark = |k: usize| font.is_mark_glyph(input[k].0);
        for (i, &at) in parts.origin.iter().enumerate() {
            if at >= input.len() || is_mark(at) {
                continue;
            }
            // The glyphs gone after it, up to the next letter kept, are
            // what it was formed of.
            let start = parts.starts.len();
            parts.starts.push(at);
            let mut letters = false;
            for (k, &kept) in kept.iter().enumerate().skip(at + 1) {
                match kept {
                    true if is_mark(k) => continue,
                    true => break,
                    false => {
                        parts.starts.push(k);
                        letters |= !is_mark(k);
                    }
                }
            }
            if letters {
                parts.ligatures.push((i, start, parts.starts.len()));
            } else {
                parts.starts.truncate(start);
            }
        }
        parts
    }

    /// The parts of the positioned glyph `i`, where it is a ligature.
    fn of(&self, i: usize) -> Option<&[usize]> {
        let at = self.ligatures.binary_search_by_key(&i, |l| l.0).ok()?;
        let (_, start, end) = self.ligatures[at];
        Some(&self.starts[start..end])
    }
}

/// `position_mark`: `glyph`, a mark of `class` with `mark` extents, placed
/// against `base` (the base's extents with the marks of its class placed
/// before it), which then takes the mark in.
fn place(glyph: &mut ShapedGlyph, base: &mut Extents, mark: Extents, class: u8, upem: u16) {
    use class::*;
    let y_gap = i32::from(upem) / 16;
    let (mut x, mut y) = (0, 0);
    x += match class {
        // Over the base's end and the start of the next letter.
        DOUBLE_BELOW | DOUBLE_ABOVE => {
            base.x_bearing + base.width - mark.width / 2 - mark.x_bearing
        }
        ATTACHED_BELOW_LEFT | BELOW_LEFT | ABOVE_LEFT => base.x_bearing - mark.x_bearing,
        ATTACHED_ABOVE_RIGHT | BELOW_RIGHT | ABOVE_RIGHT => {
            base.x_bearing + base.width - mark.width - mark.x_bearing
        }
        _ => base.x_bearing + (base.width - mark.width) / 2 - mark.x_bearing,
    };
    match class {
        DOUBLE_BELOW | BELOW_LEFT | BELOW | BELOW_RIGHT | ATTACHED_BELOW_LEFT | ATTACHED_BELOW => {
            if !matches!(class, ATTACHED_BELOW_LEFT | ATTACHED_BELOW) {
                base.height -= y_gap;
            }
            y = base.y_bearing + base.height - mark.y_bearing;
            // Never shift up a mark below.
            if (y_gap > 0) == (y > 0) {
                base.height -= y;
                y = 0;
            }
            base.height += mark.height;
        }
        DOUBLE_ABOVE | ABOVE_LEFT | ABOVE | ABOVE_RIGHT | ATTACHED_ABOVE | ATTACHED_ABOVE_RIGHT => {
            if !matches!(class, ATTACHED_ABOVE | ATTACHED_ABOVE_RIGHT) {
                base.y_bearing += y_gap;
                base.height -= y_gap;
            }
            y = base.y_bearing - (mark.y_bearing + mark.height);
            // Don't shift a mark above down too much.
            if (y_gap > 0) != (y > 0) {
                let correction = -y / 2;
                base.y_bearing += correction;
                base.height -= correction;
                y += correction;
            }
            base.y_bearing -= mark.height;
            base.height += mark.height;
        }
        _ => {}
    }
    glyph.x_offset = x;
    glyph.y_offset = y;
}

#[cfg(test)]
#[path = "marks_tests.rs"]
mod tests;
