//! Apple's `kerx` extended kerning table (AAT), read by hand: the kerning
//! of fonts that keep it there rather than in `GPOS`. On macOS 26 these are
//! Helvetica Neue's bold, italic, light, condensed and ultralight italic
//! faces (its regular, ultralight, medium and thin ones keep theirs in a
//! `kern` table, which `oxideav-ttf` reads), Helvetica Light and Light
//! Oblique, Malayalam MN and Malayalam Sangam MN, and the interface face of
//! Hiragino Sans W8.
//!
//! What is read is what those fonts use: horizontal subtables of format 0
//! (a sorted list of glyph pairs) and format 2 (an array of class pairs,
//! each glyph's class looked up in an AAT lookup table), read as HarfBuzz
//! reads them (`hb-aat-layout-kerx-table.hh`): the class values of format 2
//! are byte offsets into its array, which starts where the subtable says,
//! and a glyph a class table leaves out has no kerning.
//!
//! Not read, and left out of a table that has them:
//!
//! - formats 1 and 4, state machines (contextual kerning, and marks
//!   attached by anchor point). Only fonts with `GSUB`, `GPOS` and `morx`
//!   have them here (Apple's Indic MN and Sangam MN fonts, Arial Hebrew),
//!   whose `kerx` isn't read at all (below);
//! - format 6, which no font here has;
//! - vertical subtables (stipple sets text horizontally), cross-stream ones
//!   and those of a variation font (`tupleCount` above 0), which none has;
//! - a format 0 or 2 subtable marked to be processed backwards, which
//!   HarfBuzz skips too (Arial Hebrew's).
//!
//! A table with nothing stipple reads is as good as none: the font is
//! kerned as it was (from `GPOS`, else its `kern` table).
//!
//! Apple's version of the `kern` table (version 1.0, its subtables with
//! 32-bit lengths), which `oxideav-ttf` doesn't decode either, is read here
//! too, its format 0 subtables as `kerx`'s: the kerning of Helvetica (but
//! its light faces), Times, Optima, Baskerville, Didot, Gill Sans, Hoefler
//! Text, American Typewriter, Zapfino and Baghdad. It kerns as a `kern`
//! table does, where `GPOS` has no `kern` feature for the run's script
//! (and no `kerx` does). Its other formats are left out: 1 (Geeza Pro and
//! Apple's other Arabic fonts, a state machine), 2 (Apple Chancery), 3
//! (Skia, a variation font).
//!
//! When `kerx` kerns a run is HarfBuzz's rule
//! (`hb_ot_shape_planner_t::compile`): in place of `GPOS` in a font that
//! doesn't have both `GSUB` and `GPOS` (Helvetica Neue has `morx` alone),
//! and alongside `GPOS` where its `GPOS` has no `kern` feature for the run's
//! script (Hiragino's interface face). The `kern` table is then not read.
//! But a font with `morx` as well as `GSUB` is shaped by HarfBuzz and Core
//! Text with `morx` and `kerx`, by stipple with `GSUB` and `GPOS`; such a
//! font's `kerx` is for its `morx` glyphs, and its `GPOS` may kern them
//! already (Kannada MN's `dist` has its `kerx` pairs), so it isn't read.

use super::morx::lookup;
use oxideav_ttf::{Font, ShapedGlyph};

/// Coverage bits of a subtable, and its format.
const VERTICAL: u32 = 0x8000_0000;
const CROSS_STREAM: u32 = 0x4000_0000;
const BACKWARDS: u32 = 0x1000_0000;
const FORMAT: u32 = 0xFF;

/// The kerning feature, which [`Kerx`] stands in for.
const KERN: [u8; 4] = *b"kern";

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

/// What else a face has that decides when its `kerx` kerns.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Layout {
    /// `GSUB` substitutions, which stipple shapes with where it has them.
    pub(crate) gsub: bool,
    /// A `GPOS` table.
    pub(crate) gpos: bool,
    /// A `morx` table.
    pub(crate) morx: bool,
}

/// A face's `kerx` table, or its `kern` table in Apple's format, the
/// subtables stipple reads, parsed once.
#[derive(Debug)]
pub(crate) struct Kerx {
    subtables: Vec<Subtable>,
    /// The font's glyph count, which bounds a format 0 lookup table.
    num_glyphs: u16,
    /// Whether it kerns in place of `GPOS`: the font hasn't both `GSUB`
    /// and `GPOS`.
    replaces_gpos: bool,
}

#[derive(Debug)]
enum Subtable {
    /// Format 0: each pair as `left << 16 | right`, sorted, and its value
    /// in font units.
    Pairs { keys: Vec<u32>, values: Vec<i16> },
    /// Format 2: the subtable's bytes, and where in them its left and
    /// right class tables and its array of values start.
    Classes {
        bytes: Vec<u8>,
        left: usize,
        right: usize,
        array: usize,
    },
}

impl Kerx {
    /// The subtables of `kerx` stipple reads, for a font of `num_glyphs`
    /// glyphs with the other tables of `layout`. `None` for a table that
    /// has none of them or is cut short, and for a font stipple shapes
    /// with `GSUB` that has `morx` too.
    pub(crate) fn parse(kerx: &[u8], num_glyphs: u16, layout: Layout) -> Option<Kerx> {
        if layout.gsub && layout.morx {
            return None;
        }
        if be16(kerx, 0)? < 2 {
            return None; // versions 2, 3 and 4 are the extended table
        }
        let count = be32(kerx, 4)?;
        let mut subtables = Vec::new();
        let mut at = 8usize;
        for i in 0..count {
            let length = be32(kerx, at)? as usize;
            let coverage = be32(kerx, at + 4)?;
            let tuples = be32(kerx, at + 8)?;
            if length < 12 {
                return None;
            }
            // The last subtable runs to the table's end, whatever its
            // length says (HarfBuzz reads it so, for fonts that got it
            // wrong).
            let end = if i + 1 == count {
                kerx.len()
            } else {
                at.checked_add(length)?
            };
            let body = kerx.get(at..end)?;
            if coverage & (VERTICAL | CROSS_STREAM | BACKWARDS) == 0 && tuples == 0 {
                match coverage & FORMAT {
                    0 => {
                        subtables.push(Subtable::pairs(be32(body, 12)? as usize, body.get(28..)?)?)
                    }
                    2 => subtables.push(Subtable::classes(body)?),
                    _ => {}
                }
            }
            at = end;
        }
        (!subtables.is_empty()).then_some(Kerx {
            subtables,
            num_glyphs,
            replaces_gpos: !(layout.gsub && layout.gpos),
        })
    }

    /// The format 0 subtables of `kern`, a `kern` table in Apple's format,
    /// for a font of `num_glyphs` glyphs: horizontal, not cross-stream, not
    /// a variation's (HarfBuzz skips those too). `None` for a table in
    /// Microsoft's format (`oxideav-ttf` reads those), one with none of
    /// them, or one cut short.
    pub(crate) fn parse_apple_kern(kern: &[u8], num_glyphs: u16) -> Option<Kerx> {
        /// Coverage bits of an Apple `kern` subtable.
        const VERTICAL: u8 = 0x80;
        const CROSS_STREAM: u8 = 0x40;
        const VARIATION: u8 = 0x20;
        if be32(kern, 0)? != 0x0001_0000 {
            return None;
        }
        let count = be32(kern, 4)?;
        let mut subtables = Vec::new();
        let mut at = 8usize;
        for i in 0..count {
            // Its length (32 bits), coverage, format and tuple index.
            let length = be32(kern, at)? as usize;
            let (coverage, format) = (*kern.get(at + 4)?, *kern.get(at + 5)?);
            if length < 8 {
                return None;
            }
            let end = if i + 1 == count {
                kern.len()
            } else {
                at.checked_add(length)?
            };
            let body = kern.get(at..end)?;
            if coverage & (VERTICAL | CROSS_STREAM | VARIATION) == 0 && format == 0 {
                // `nPairs` and three search fields, 16 bits each.
                let n = be16(body, 8)?;
                subtables.push(Subtable::pairs(usize::from(n), body.get(16..)?)?);
            }
            at = end;
        }
        (!subtables.is_empty()).then_some(Kerx {
            subtables,
            num_glyphs,
            replaces_gpos: false,
        })
    }

    /// Whether a run positioned with `font`'s `GPOS` under `script` is
    /// kerned here: in place of `GPOS`, or where it has no kerning for the
    /// script.
    pub(crate) fn applies(&self, font: &Font<'_>, script: [u8; 4]) -> bool {
        self.replaces_gpos
            || !font
                .gpos_features_for_script(script, None)
                .iter()
                .any(|f| f.tag == KERN)
    }

    /// Whether the positioning `feature` is still asked of the lookup
    /// engine in a run this [kerns](Self::applies): none in place of
    /// `GPOS`, else all but `kern` (which would read the `kern` table).
    pub(crate) fn keeps(&self, feature: [u8; 4]) -> bool {
        !self.replaces_gpos && feature != KERN
    }

    /// The kerning between glyphs `left` and `right`, in font units: each
    /// subtable's, summed.
    pub(crate) fn kerning(&self, left: u16, right: u16) -> i32 {
        self.subtables
            .iter()
            .map(|s| s.kerning(left, right, self.num_glyphs))
            .sum()
    }

    /// Kern `glyphs`, as the lookup engine positioned them in font units,
    /// in the order they are drawn (a right-to-left run's last glyph first):
    /// each glyph but a mark with the next one that isn't one, their
    /// kerning added to the advance before the second's grapheme, as Core
    /// Text adds it. In left-to-right text that is the advance of the glyph
    /// just before the second (the first, or its last mark); drawn right to
    /// left, the second's marks come before it and move with it, so it is
    /// the first's. HarfBuzz splits the kerning between the pair, the
    /// second moved back by its half: each glyph lands where it does here.
    ///
    /// A mark is a glyph `font`'s `GDEF` classes as one, but where the
    /// classes were made from the characters (`own_classes` false): Core
    /// Text, Apple's tables' own shaper, kerns a pair with a mark in it,
    /// and a pair a mark comes between not (Malayalam MN kerns its vowel
    /// signs, Helvetica's V́A isn't kerned), where HarfBuzz skips the marks.
    pub(crate) fn kern(
        &self,
        font: &Font<'_>,
        glyphs: &mut [ShapedGlyph],
        rtl: bool,
        own_classes: bool,
    ) {
        let mut first: Option<usize> = None;
        for i in 0..glyphs.len() {
            let gid = glyphs[i].glyph_id;
            if own_classes && font.is_mark_glyph(gid) {
                continue;
            }
            if let Some(f) = first {
                let kerning = self.kerning(glyphs[f].glyph_id, gid);
                if kerning != 0 {
                    let to = if rtl { f } else { i - 1 };
                    glyphs[to].x_advance = glyphs[to].x_advance.saturating_add(kerning);
                }
            }
            first = Some(i);
        }
    }
}

impl Subtable {
    /// Format 0: its `n` pairs from `records`, each its left and right
    /// glyph and its value. In `kerx` they follow `nPairs` and three search
    /// fields of 32 bits each, in Apple's `kern` of 16.
    fn pairs(n: usize, records: &[u8]) -> Option<Subtable> {
        let (records, _) = records.get(..n.checked_mul(6)?)?.as_chunks::<6>();
        let mut pairs: Vec<(u32, i16)> = records
            .iter()
            .map(|r| {
                let key = u32::from_be_bytes([r[0], r[1], r[2], r[3]]);
                (key, i16::from_be_bytes([r[4], r[5]]))
            })
            .collect();
        pairs.sort_by_key(|p| p.0);
        let (keys, values) = pairs.into_iter().unzip();
        Some(Subtable::Pairs { keys, values })
    }

    /// Format 2 from `body`: `rowWidth`, then the offsets of the left and
    /// right class tables and of the array (32 bits each).
    fn classes(body: &[u8]) -> Option<Subtable> {
        let offset = |at: usize| {
            let at = be32(body, at)? as usize;
            (at < body.len()).then_some(at)
        };
        Some(Subtable::Classes {
            left: offset(16)?,
            right: offset(20)?,
            array: offset(24)?,
            bytes: body.to_vec(),
        })
    }

    fn kerning(&self, left: u16, right: u16, num_glyphs: u16) -> i32 {
        match self {
            Subtable::Pairs { keys, values } => {
                let key = u32::from(left) << 16 | u32::from(right);
                keys.binary_search(&key).map_or(0, |i| i32::from(values[i]))
            }
            Subtable::Classes {
                bytes,
                left: l,
                right: r,
                array,
            } => {
                let class = |table: usize, glyph: u16| lookup(&bytes[table..], glyph, num_glyphs);
                let (Some(row), Some(column)) = (class(*l, left), class(*r, right)) else {
                    return 0;
                };
                // A row's offset in bytes plus a column's, into the array of
                // 16-bit values.
                let at = (usize::from(row) + usize::from(column)) / 2 * 2;
                be16(bytes, array + at).map_or(0, |v| i32::from(v as i16))
            }
        }
    }
}

#[cfg(test)]
#[path = "kerx_tests.rs"]
mod tests;
