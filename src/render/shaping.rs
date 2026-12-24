//! Shaping with the OpenType features other toolkits turn on by default, and
//! no others.
//!
//! `oxideav-scribe`'s `FaceChain::shape` forms ligatures from every ligature
//! lookup in the font, whatever feature it belongs to, so Roboto's
//! discretionary `dlig` "st" and the historical `hlig` forms showed up in
//! running text. Here the chain still picks each character's face (and does
//! the reordering of the scripts not shaped here), but each face's
//! run then gets the default-on substitution features alone ([`STAGES`]:
//! `ccmp`, `liga`, `clig`, `rlig`, `calt`, `rclt`, the presentation forms of
//! the Indic scripts, Khmer and Myanmar) and the ligatures of the
//! positional features those scripts need ([`POSITIONAL_FEATURES`]).
//!
//! The substitutions and positioning go through `oxideav-ttf`'s lookup
//! engine (`Font::shape_glyphs`), a run of one script at a time, with that
//! script's features: every lookup of a default-on feature, whatever its
//! type (a font may pick a vowel's form with a contextual lookup under
//! `clig`, as Apple's Khmer, Lao and Sinhala fonts do), and the default-on
//! positioning features ([`POSITION_FEATURES`]) and no others. Scribe's own
//! passes did neither. Its positioning applied every
//! single and pair adjustment in the font, whatever feature listed it: a CJK
//! font's half-width, proportional and vertical alternates (`halt`, `palt`,
//! `vhal`, `vpal`) all landed on its full-width punctuation at once and left
//! it no advance. It placed a mark one base's advance to the right in
//! left-to-right text. And it looked for `ccmp` and `calt` under the Latin,
//! Cyrillic, Greek and default scripts only, so a Thai font's choice of tone
//! mark (lower over a consonant alone, narrower beside a tall one) was never
//! made.
//!
//! Some scripts' characters are mapped to glyphs here rather than by the
//! chain:
//!
//! - The joining scripts (Arabic, Syriac, N'Ko, Mongolian, Adlam …): each
//!   letter's form is worked out from its Unicode `Joining_Type`
//!   ([`joining`]) and the font's `isol`, `init`, `medi` and `fina` applied
//!   each to the letters of that form, in HarfBuzz's stages
//!   ([`shape_joining`]). The chain joins Arabic through the Presentation
//!   Forms-B characters, which Persian and Urdu letters (FARSI YEH, PEH,
//!   GAF …) and Syriac, N'Ko and Mongolian don't have.
//! - The nine Indic scripts, reordered as HarfBuzz's Indic shaper reorders
//!   them ([`indic`]): the chain moved some vowel signs drawn above the
//!   consonant before it (Telugu's, Kannada's), not a reph after the
//!   consonant it is drawn over (Devanagari's), and gave no `init` form.
//! - Khmer, reordered as HarfBuzz's Khmer shaper reorders it ([`khmer`]):
//!   a subscript RO before its consonant.
//! - The scripts of HarfBuzz's Universal Shaping Engine (Tibetan, Sinhala,
//!   Balinese, Javanese, Cham, Brahmi, Kaithi, N'Ko, Mongolian …), cut
//!   into syllables and reordered as it reorders them ([`universal`]): a
//!   repha after its base, a vowel sign drawn before the base before it.
//! - Myanmar, put in the order it is drawn ([`shape_myanmar`]).
//!
//! Before any of that, each run is normalized for the fonts that draw it
//! ([`normalize`]): a letter and its accents written apart composed into the
//! font's letter for both, marks put in HarfBuzz's order, two-part vowel
//! signs split, conjoining jamo composed into their syllable.
//!
//! A font with Apple's `trak` table and a `STAT` table (the SF fonts) spaces
//! its letters by the tracking the table gives for the text's size
//! ([`Tracking`]), as HarfBuzz and Core Text do. A font whose kerning is in
//! Apple's `kerx` table (Helvetica Neue's bold and italic faces, Helvetica
//! Light, the Indic MN fonts) or in Apple's version of the `kern` table
//! (Helvetica, Times, Geeza Pro) is kerned from it ([`super::kerx`]).
//!
//! Emoji sequences (skin tones, flags, keycaps, ZWJ sequences) are shaped
//! each on its own, whole, in the color font that has them, so that font's
//! ligature forms (see [`emoji_seq`]). A face with Apple's `morx` table
//! (Apple Color Emoji, Geeza Pro, Apple's Hebrew, Thai and Indic MN fonts)
//! is shaped through its `morx` and not its `GSUB`, as HarfBuzz and Core
//! Text shape it ([`super::morx`]): its characters mapped to glyphs as they
//! come, whatever the script, the font's tables doing the joining and the
//! reordering ([`shape_aat`]).

use super::emoji_seq;
use intl::unicode::script::Script;
use joining::Form;
use oxideav_scribe::bidi::{BidiClass, bidi_class};
use oxideav_scribe::script::{ot_script_tags, script_runs};
use oxideav_scribe::{Face, FaceChain, PositionedGlyph};
use oxideav_ttf::{Direction, RunGlyph, ShapeFeature, ShapeOptions, SharedFont};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[path = "indic.rs"]
mod indic;
#[path = "joining.rs"]
mod joining;
#[path = "khmer.rs"]
mod khmer;
#[path = "marks.rs"]
mod marks;
#[path = "normalize.rs"]
mod normalize;
#[path = "universal.rs"]
mod universal;

/// The default-on substitution features applied to the whole of a run,
/// stage by stage, each stage's lookups (of whatever type) in the font's
/// order under the run's script: what HarfBuzz, DirectWrite and Core Text
/// apply to every run, in their order. Never `dlig`, `hlig`, `salt`,
/// `swsh`, stylistic sets or the like, which are for an app to ask for.
///
/// The ligatures of the [positional features](POSITIONAL_FEATURES) are
/// formed between the first stage and the second; the last stage,
/// [`LAST`], comes after these.
const STAGES: [&[[u8; 4]]; 2] = [
    &[*b"ccmp", *b"locl"],
    // The presentation forms of the Indic scripts, Khmer and Myanmar.
    &[*b"pres", *b"abvs", *b"blws", *b"psts", *b"haln"],
];

/// The last stage of the default-on substitutions, applied with the
/// positioning (see [`position`]). `mset`: Arabic mark placement.
const LAST: &[([u8; 4], u32)] = &[
    (*b"rlig", 0),
    (*b"rclt", 0),
    (*b"calt", 0),
    (*b"liga", 0),
    (*b"clig", 0),
    (*b"mset", 0),
];

/// Features that act on some positions of a syllable alone (Indic, Khmer,
/// Myanmar, Hangul jamo), which the chain's own Indic pass applies where it
/// can: their ligature lookups alone are applied here, across the run.
const POSITIONAL_FEATURES: &[[u8; 4]] = &[
    *b"nukt", *b"akhn", *b"rphf", *b"rkrf", *b"pref", *b"blwf", *b"abvf", *b"half", *b"pstf",
    *b"vatu", *b"cjct", *b"cfar", // Indic, Khmer, Myanmar
    *b"ljmo", *b"vjmo", *b"tjmo", // Hangul
];

/// The script tags whose default language systems are searched for those
/// features.
const SCRIPTS: &[[u8; 4]] = &[
    *b"DFLT", *b"latn", *b"cyrl", *b"grek", *b"arab", *b"hebr", *b"syrc", *b"thaa", *b"nko ",
    *b"thai", *b"lao ", *b"deva", *b"dev2", *b"beng", *b"bng2", *b"taml", *b"tml2", *b"gujr",
    *b"gjr2", *b"guru", *b"gur2", *b"knda", *b"knd2", *b"mlym", *b"mlm2", *b"orya", *b"ory2",
    *b"telu", *b"tel2", *b"sinh", *b"khmr", *b"mymr", *b"mym2", *b"tibt", *b"hang", *b"hani",
    *b"kana", *b"armn", *b"geor", *b"ethi",
];

/// GSUB LookupType 4, ligature substitution.
const LIGATURE: u16 = 4;

/// What shaping needs to know of a face, read once per face.
#[derive(Default)]
struct FaceShaping {
    /// The ligature lookups of the [positional
    /// features](POSITIONAL_FEATURES), in lookup order.
    ligatures: Vec<u16>,
    /// Its `morx` table, for a font that has one: such a font is shaped
    /// with it and not its `GSUB`, as HarfBuzz and Core Text shape it
    /// (Apple Color Emoji, Geeza Pro, Apple's Indic MN fonts).
    morx: Option<Vec<u8>>,
    /// Whether its glyphs draw in color (`COLR`, `sbix` or `CBDT`).
    color: bool,
    /// Its [layout tables](LAYOUT_TABLES), kept parsed (see
    /// [`layout_font`]); `None` for a face they can't be had from, which is
    /// shaped from its own bytes instead.
    font: Option<SharedFont>,
    /// Its `trak` table's tracking, for a font that has one and a `STAT`
    /// table (see [`Tracking`]).
    tracking: Option<Tracking>,
    /// Its `kerx` table (Apple's kerning), else its `kern` table in Apple's
    /// format, for a font that has one with subtables stipple reads (see
    /// [`super::kerx`]).
    kerx: Option<super::kerx::Kerx>,
    /// Whether a feature's lookups would substitute a short sequence of
    /// glyphs, as asked by the Indic shaping ([`indic`]): by script tag,
    /// feature tag and glyphs.
    would: Mutex<HashMap<WouldKey, bool>>,
    /// What decides whether its marks take room and where they go where
    /// no table of it places them (see [`marks`]).
    marks: MarkPlan,
}

/// Which of a face's tables position its glyphs, as HarfBuzz decides it
/// (`hb_ot_shape_planner_t::compile`), for its marks: whether they lose
/// their advance, and whether they are placed by [fallback](marks::Fallback).
#[derive(Default)]
struct MarkPlan {
    /// A `GSUB` table, but in a font shaped with `morx` (see
    /// [`FaceShaping::morx`]), whose `GSUB` isn't read; a `GPOS` table; a
    /// `morx` table.
    gsub: bool,
    gpos: bool,
    morx: bool,
    /// A `kerx` table.
    kerx: bool,
    /// A `kern` table with subtables, and whether one is cross-stream or
    /// a state machine (Apple's format 1).
    kern: bool,
    kern_cross: bool,
    kern_machine: bool,
    /// Its marks and its glyphs' boxes, for a face whose marks are placed
    /// by fallback that has any.
    fallback: Option<marks::Fallback>,
    /// Whether its glyph classes were made from its characters (see
    /// [`marks::classify`]), its `GDEF` having none.
    synthesized: bool,
}

impl MarkPlan {
    /// The tables of `face`.
    fn of(face: &Face) -> MarkPlan {
        let bytes = face.raw_bytes();
        let header = super::morx::face_header(bytes, face.subfont_index());
        let table = |tag| super::morx::find_table(bytes, header, tag);
        let morx = table(b"morx").is_some_and(super::morx::usable);
        let (kern, kern_cross, kern_machine) =
            table(b"kern").map_or((false, false, false), kern_kind);
        MarkPlan {
            gsub: table(b"GSUB").is_some() && !morx,
            gpos: table(b"GPOS").is_some(),
            morx,
            kerx: table(b"kerx").is_some(),
            kern,
            kern_cross,
            kern_machine,
            fallback: None,
            synthesized: false,
        }
    }

    /// Whether `kerx` kerns a run whose script's `GPOS` features have
    /// `kern` or not (`gpos_kern`): in place of `GPOS` in a font that
    /// hasn't both `GSUB` and `GPOS`, else where `GPOS` doesn't kern.
    fn kerx_kerns(&self, gpos_kern: impl FnOnce() -> bool) -> bool {
        self.kerx && (!(self.gsub && self.gpos) || !gpos_kern())
    }

    /// Whether a run's marks lose their advance, in a script whose marks
    /// would (HarfBuzz's `zero_marks`): not where `kerx` kerns, nor where
    /// a `kern` table with a state machine does.
    fn zeroes_marks(&self, gpos_kern: impl Fn() -> bool) -> bool {
        if !self.kerx && !self.kern_machine {
            return true;
        }
        let kerx = self.kerx_kerns(&gpos_kern);
        let kern = !kerx && self.kern && (!self.gpos || !gpos_kern());
        !kerx && !(kern && self.kern_machine)
    }

    /// Whether nothing in the face places marks: no `GPOS`, no `kerx`, and
    /// no cross-stream `kern` (HarfBuzz's
    /// `adjust_mark_positioning_when_zeroing`, before `morx` cancels it).
    fn places_no_marks(&self) -> bool {
        !self.gpos && !self.kerx && !(self.kern && self.kern_cross)
    }
}

/// Whether a `kern` table has subtables, and whether one is cross-stream
/// and one a state machine, in Microsoft's format (version 0) or Apple's.
fn kern_kind(kern: &[u8]) -> (bool, bool, bool) {
    let be16 = |at: usize| {
        kern.get(at..at + 2)
            .map(|b| u16::from_be_bytes([b[0], b[1]]))
    };
    let be32 = |at: usize| {
        kern.get(at..at + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    let (mut any, mut cross, mut machine) = (false, false, false);
    if be16(0) == Some(0) {
        let mut at = 4;
        for _ in 0..be16(2).unwrap_or(0) {
            let (Some(length), Some(coverage)) = (be16(at + 2), be16(at + 4)) else {
                break;
            };
            any = true;
            cross |= coverage & 0x04 != 0;
            at += usize::from(length.max(6));
        }
    } else if be32(0) == Some(0x0001_0000) {
        let mut at = 8;
        for _ in 0..be32(4).unwrap_or(0) {
            let (Some(length), Some(&coverage), Some(&format)) =
                (be32(at), kern.get(at + 4), kern.get(at + 5))
            else {
                break;
            };
            any = true;
            cross |= coverage & 0x40 != 0;
            machine |= format == 1;
            at += (length as usize).max(8);
        }
    }
    (any, cross, machine)
}

impl FaceShaping {
    /// `f` with `face`'s font: the kept one, which has what shaping reads
    /// and remembers what it worked out for the run before.
    fn with_font<R>(&self, face: &Face, f: impl FnOnce(&oxideav_ttf::Font<'_>) -> R) -> Option<R> {
        match &self.font {
            Some(kept) => Some(f(kept.font())),
            None => face.with_font(f).ok(),
        }
    }

    /// The tracking a run at `size_px` takes, in font units: none without a
    /// `trak` table.
    fn tracking_at(&self, size_px: f32) -> f32 {
        self.tracking.as_ref().map_or(0.0, |t| t.at(size_px))
    }
}

/// What [`FaceShaping::would`] is asked by: a script tag, a feature tag
/// and up to three glyphs (the rest `u16::MAX`).
type WouldKey = ([u8; 4], [u8; 4], [u16; 3]);

/// A font's tracking (Apple's `trak` table) for horizontal text, at its
/// normal track: how much wider (or narrower) each letter's advance is, in
/// font units, by text size. Core Text and HarfBuzz space a font's letters
/// so; HarfBuzz only in a font that also has a `STAT` table (one Apple
/// counts as modern: the SF fonts, New York), and so does this.
///
/// The size is the text's size in pixels taken as points, which it is on
/// macOS and iOS (a point is a pixel of the window's layout), the systems
/// these fonts are on.
#[derive(Debug, PartialEq)]
struct Tracking {
    /// The sizes the table gives values for, in points, as listed.
    sizes: Vec<f32>,
    /// The tracking at each of those sizes, in font units.
    values: Vec<f32>,
}

impl Tracking {
    /// The horizontal tracking of `trak`, at track 0 (the normal one),
    /// found as HarfBuzz finds it: that track's values, else the
    /// interpolation between the tracks either side of it, else those of
    /// the one track there is. `None` for a table that has none.
    fn parse(trak: &[u8]) -> Option<Tracking> {
        let word = |at: usize| Some(u16::from_be_bytes(trak.get(at..at + 2)?.try_into().ok()?));
        let long = |at: usize| Some(u32::from_be_bytes(trak.get(at..at + 4)?.try_into().ok()?));
        let fixed = |at: usize| Some(long(at)? as i32 as f32 / 65536.0);
        if long(0)? == 0 {
            return None; // version 0: no data, HarfBuzz says
        }
        let data = usize::from(word(6)?);
        let (tracks, count) = (usize::from(word(data)?), usize::from(word(data + 2)?));
        let size_table = long(data + 4)? as usize;
        if data == 0 || tracks == 0 || count == 0 {
            return None;
        }
        let sizes = (0..count)
            .map(|k| fixed(size_table + 4 * k))
            .collect::<Option<Vec<f32>>>()?;
        // Each track: its value and its tracking at each size.
        let table = (0..tracks)
            .map(|t| {
                let entry = data + 8 + 8 * t;
                let at = usize::from(word(entry + 6)?);
                let values = (0..count)
                    .map(|k| Some(f32::from(word(at + 2 * k)? as i16)))
                    .collect::<Option<Vec<f32>>>()?;
                Some((fixed(entry)?, values))
            })
            .collect::<Option<Vec<(f32, Vec<f32>)>>>()?;
        let values = if let [(_, only)] = &table[..] {
            only.clone()
        } else {
            // The tracks either side of 0, as HarfBuzz picks them.
            let mut i = 0;
            while i + 1 < table.len() && table[i + 1].0 <= 0.0 {
                i += 1;
            }
            let mut j = table.len() - 1;
            while j > 0 && table[j - 1].0 >= 0.0 {
                j -= 1;
            }
            let ((t0, a), (t1, b)) = (&table[i], &table[j]);
            (0..count)
                .map(|k| {
                    if i == j {
                        a[k]
                    } else if t0 == t1 {
                        (a[k] + b[k]) * 0.5
                    } else {
                        a[k] + (0.0 - t0) / (t1 - t0) * (b[k] - a[k])
                    }
                })
                .collect()
        };
        Some(Tracking { sizes, values })
    }

    /// The tracking at `ptem` points, in font units: the value at the size
    /// listed, else interpolated linearly between the sizes either side of
    /// it, else that of the smallest or largest size.
    fn at(&self, ptem: f32) -> f32 {
        let (sizes, values) = (&self.sizes, &self.values);
        let Some(i) = sizes.iter().position(|&s| s >= ptem) else {
            return values.last().copied().unwrap_or(0.0);
        };
        if i == 0 || sizes[i] == ptem {
            return values[i];
        }
        let (mut s0, mut s1, mut v0, mut v1) = (sizes[i - 1], sizes[i], values[i - 1], values[i]);
        if s1 < s0 {
            (s0, s1, v0, v1) = (s1, s0, v1, v0);
        }
        if ptem < s0 {
            v0
        } else if ptem > s1 {
            v1
        } else if s0 == s1 {
            (v0 + v1) * 0.5
        } else {
            v0 + (ptem - s0) / (s1 - s0) * (v1 - v0)
        }
    }
}

/// The tables shaping reads, and the ones `oxideav-ttf` opens no font
/// without, in the order a font lists them. Not the outlines, bitmaps and
/// color tables, which are most of a font's bytes.
const LAYOUT_TABLES: [&[u8; 4]; 10] = [
    b"GDEF", b"GPOS", b"GSUB", b"cmap", b"head", b"hhea", b"hmtx", b"kern", b"maxp", b"name",
];

/// A font of `face`'s [layout tables](LAYOUT_TABLES) alone, parsed once
/// and kept.
///
/// A scribe face parses its font anew for each call, so `oxideav-ttf`'s
/// lookup engine would work out again for every word which lookups a
/// script's features come to and what glyphs each covers: 103 ms for a
/// paragraph of 1200 Japanese characters in Noto Sans CJK JP, against 5 ms
/// with the font kept. Keeping one takes a copy of its bytes, which is why
/// it is these tables and not the whole font: 0.75 MB of Noto Sans CJK JP's
/// 16, 0.07 MB of Noto Color Emoji's 10.7.
///
/// A font whose `GDEF` classes no glyph gets `classes` (see
/// [`marks::classify`]) as its `GDEF`'s glyph class table. Its `GPOS` has
/// [mark-to-mark lookups that stop at a base](mark_to_mark_stops_at_bases)
/// and [stack marks on marks alone](marks::mark_to_mark_on_marks_only).
/// With `outlines`, it keeps its CFF outlines too, which [fallback mark
/// positioning](marks::Fallback) reads its bases' boxes from.
///
/// `None` for a face with variation coordinates set, whose advances the
/// tables left out would change (no face has any today).
fn layout_font(face: &Face, classes: Option<&marks::Glyphs>, outlines: bool) -> Option<SharedFont> {
    if !face.variation_coords().is_empty() {
        return None;
    }
    let bytes = face.raw_bytes();
    let header = super::morx::face_header(bytes, face.subfont_index());
    let gdef = super::morx::find_table(bytes, header, b"GDEF");
    let synthesized = classes.and_then(|c| marks::with_glyph_classes(gdef, &c.classes));
    let mut tables: Vec<(&[u8; 4], &[u8])> = LAYOUT_TABLES
        .iter()
        .chain(outlines.then_some([b"CFF ", b"CFF2"]).iter().flatten())
        .filter_map(|&tag| match (&synthesized, tag) {
            (Some(gdef), b"GDEF") => Some((tag, gdef.as_slice())),
            _ => Some((tag, super::morx::find_table(bytes, header, tag)?)),
        })
        .collect();
    tables.sort_by_key(|(tag, _)| **tag);
    // Which glyphs are marks, by the classes the copy has.
    let classed = synthesized.is_some() || gdef.is_some_and(marks::has_glyph_classes);
    let is_mark = |gid: u16| match (classes, &synthesized) {
        (Some(classes), Some(_)) => classes.class(gid) == marks::MARK,
        _ => gdef.is_some_and(|gdef| marks::gdef_class(gdef, gid) == u16::from(marks::MARK)),
    };
    let mut out = Vec::new();
    out.extend_from_slice(bytes.get(header..header + 4)?); // the kind of font
    out.extend_from_slice(&(tables.len() as u16).to_be_bytes());
    out.extend_from_slice(&[0; 6]); // binary search hints, which nothing reads
    let mut at = 12 + 16 * tables.len();
    for (tag, table) in &tables {
        out.extend_from_slice(*tag);
        out.extend_from_slice(&[0; 4]); // checksum, which nothing checks
        out.extend_from_slice(&u32::try_from(at).ok()?.to_be_bytes());
        out.extend_from_slice(&u32::try_from(table.len()).ok()?.to_be_bytes());
        at += table.len().next_multiple_of(4);
    }
    for (tag, table) in &tables {
        let start = out.len();
        out.extend_from_slice(table);
        if *tag == b"GPOS" {
            mark_to_mark_stops_at_bases(&mut out[start..]);
            if classed {
                marks::mark_to_mark_on_marks_only(&mut out[start..], is_mark);
            }
        }
        out.resize(out.len().next_multiple_of(4), 0);
    }
    SharedFont::from_bytes(out).ok()
}

/// Clear `IgnoreBaseGlyphs` and `IgnoreLigatures` from the flags of each
/// mark-to-mark lookup in `gpos` (LookupType 6, or an extension of one),
/// so that the mark a mark stacks on is looked for among the marks after
/// its own base only.
///
/// `oxideav-ttf` (0.1.11) looks back from the mark for the one to stack it
/// on with the lookup's own flags, and stacks it on the first mark that
/// covers. Where those flags skip bases, as Noto Sans Thai's do (`0x0206`),
/// that steps over the mark's base to the marks of the one before: in
/// ที่นี่ the vowel and tone mark of นี่ were drawn over the ท, above the ท's
/// own. HarfBuzz looks back with the lookup's ignore flags off and stacks
/// a mark only on a mark it finds that way (`MarkMarkPosFormat1::apply`):
/// the base ends the search. Here it ends it too, a base being in no
/// lookup's coverage of the marks to stack on. The two flags do nothing
/// else in such a lookup, whose glyphs are marks. (`IgnoreMarks`, which
/// HarfBuzz also clears for the search, is left: a lookup with it never
/// acts on a mark.)
fn mark_to_mark_stops_at_bases(gpos: &mut [u8]) {
    /// LookupFlag's `IgnoreBaseGlyphs | IgnoreLigatures`, in its low byte.
    const IGNORE_BASES_AND_LIGATURES: u8 = 0x06;
    let word = |gpos: &[u8], at: usize| {
        let b = gpos.get(at..at.checked_add(2)?)?;
        Some(usize::from(u16::from_be_bytes([b[0], b[1]])))
    };
    let Some(list) = word(gpos, 8).filter(|&at| at > 0) else {
        return;
    };
    for k in 0..word(gpos, list).unwrap_or(0) {
        let Some(lookup) = word(gpos, list + 2 + 2 * k).map(|at| list + at) else {
            return;
        };
        let kind = match word(gpos, lookup) {
            // An extension lookup: the type of the subtable it points to.
            Some(9) => word(gpos, lookup + 4)
                .filter(|&subtables| subtables > 0)
                .and_then(|_| word(gpos, lookup + 6))
                .and_then(|sub| word(gpos, lookup + sub + 2)),
            kind => kind,
        };
        if kind == Some(6)
            && let Some(flag) = gpos.get_mut(lookup + 3)
        {
            *flag &= !IGNORE_BASES_AND_LIGATURES;
        }
    }
}

/// The positioning features applied: the ones the OpenType feature registry
/// has on by default for horizontal text, which is what HarfBuzz, DirectWrite
/// and CoreText apply. Not `palt`, `halt`, `vhal`, `vpal`, `vkrn`, `cpsp` or
/// the like, which are for an app (or a vertical layout) to ask for.
const POSITION_FEATURES: &[[u8; 4]] = &[
    *b"kern", *b"mark", *b"mkmk", *b"curs", *b"dist", *b"abvm", *b"blwm",
];

/// What a run of one script is positioned as.
#[derive(Clone, Copy)]
struct RunKind {
    /// The OpenType tags its script goes by, newest first.
    tags: &'static [[u8; 4]],
    /// Whether it is drawn right to left: the caller reverses the glyphs
    /// of such a run (see [`shape`]), so its marks are placed for that
    /// order.
    rtl: bool,
    /// Whether the script's marks can take room (the spacing vowel signs
    /// of the Indic scripts, Khmer and Hangul jamo, which some fonts class
    /// as marks): elsewhere a mark has no advance, whatever the font's
    /// metrics say.
    spacing_marks: bool,
    /// Whether HarfBuzz's shaper for the script places marks by fallback
    /// in a font where nothing else does (see [`marks::Fallback`]).
    fallback_marks: FallbackMarks,
}

/// Whether HarfBuzz's shaper for a script places marks by fallback
/// (its `fallback_position`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FallbackMarks {
    /// The default shaper's scripts, Arabic's, Hebrew's and Hangul's.
    Yes,
    /// The Indic scripts, Myanmar and the Universal Shaping Engine's: only
    /// in a font without substitutions of the script's own, which HarfBuzz
    /// shapes with the default shaper.
    WithoutScript,
    /// Thai, Lao, Khmer.
    No,
}

impl RunKind {
    /// Latin, or text of no script (digits, punctuation, symbols).
    const LATIN: RunKind = RunKind {
        tags: &[*b"latn"],
        rtl: false,
        spacing_marks: false,
        fallback_marks: FallbackMarks::Yes,
    };

    /// An emoji sequence: no script.
    const EMOJI: RunKind = RunKind {
        tags: &[*b"DFLT"],
        rtl: false,
        spacing_marks: false,
        fallback_marks: FallbackMarks::Yes,
    };

    /// `piece`, a run of `script`.
    fn of(script: Script, piece: &str) -> RunKind {
        RunKind {
            tags: ot_script_tags(script),
            rtl: piece
                .chars()
                .any(|c| matches!(bidi_class(c), BidiClass::R | BidiClass::AL)),
            spacing_marks: matches!(
                script,
                Script::Devanagari
                    | Script::Bengali
                    | Script::Gurmukhi
                    | Script::Gujarati
                    | Script::Oriya
                    | Script::Tamil
                    | Script::Telugu
                    | Script::Kannada
                    | Script::Malayalam
                    | Script::Sinhala
                    | Script::Khmer
                    | Script::Hangul
            ),
            fallback_marks: match normalize::Shaper::of(script) {
                _ if matches!(script, Script::Thai | Script::Lao) => FallbackMarks::No,
                normalize::Shaper::Khmer => FallbackMarks::No,
                // Hangul's since HarfBuzz 12.2 (8.3 placed none).
                normalize::Shaper::Hangul => FallbackMarks::Yes,
                normalize::Shaper::Indic | normalize::Shaper::Myanmar | normalize::Shaper::Use => {
                    FallbackMarks::WithoutScript
                }
                _ => FallbackMarks::Yes,
            },
        }
    }

    /// Whether marks are placed by fallback in a run of this kind
    /// positioned with `tables`, in a face where nothing else places them.
    fn falls_back(&self, tables: &Tables) -> bool {
        match self.fallback_marks {
            FallbackMarks::Yes => true,
            FallbackMarks::No => false,
            // The default shaper, which HarfBuzz takes where the script
            // the font's substitutions are found under is the default or
            // Latin.
            FallbackMarks::WithoutScript => tables
                .gsub
                .as_ref()
                .is_some_and(|(tag, _)| matches!(tag, b"DFLT" | b"latn" | b"mymr")),
        }
    }
}

/// What a face's layout tables have for a run's script.
struct Tables {
    /// The script tag its substitutions go by, and the features listed
    /// there.
    gsub: Option<([u8; 4], Vec<[u8; 4]>)>,
    /// The script tag its positioning goes by.
    gpos: [u8; 4],
}

impl Tables {
    /// A font lists its features per script: the run's own (by one of its
    /// tags), else the default script's, else Latin's (what fonts made
    /// before `DFLT` list everything under). Each table is asked on its
    /// own: a font can have a script in one and not the other.
    fn of(font: &oxideav_ttf::Font<'_>, kind: RunKind) -> Tables {
        const LAST: &[[u8; 4]] = &[*b"DFLT", *b"dflt", *b"latn"];
        let candidates = || kind.tags.iter().chain(LAST).copied();
        let gsub = candidates()
            .map(|tag| (tag, font.gsub_features_for_script(tag, None)))
            .find(|(_, features)| !features.is_empty())
            .map(|(tag, features)| (tag, features.iter().map(|f| f.tag).collect()));
        Tables {
            gsub,
            gpos: candidates()
                .find(|&tag| !font.gpos_features_for_script(tag, None).is_empty())
                .unwrap_or(*b"DFLT"),
        }
    }
}

/// `glyphs` after the lookups of the substitution `features` under
/// `script`, through `oxideav-ttf`'s lookup engine: each lookup over the
/// whole run in the font's order, whatever its type, skipping what its
/// flags say to skip (the marks between a consonant and the tone mark a
/// Thai font swaps for a smaller one, say).
fn substitute(
    font: &oxideav_ttf::Font<'_>,
    glyphs: &[u16],
    script: [u8; 4],
    features: &[[u8; 4]],
) -> Vec<u16> {
    substitute_traced(font, glyphs, script, features)
        .into_iter()
        .map(|(gid, _)| gid)
        .collect()
}

/// [`substitute`], each glyph with the index in `glyphs` of the one it
/// comes from (a ligature's first).
fn substitute_traced(
    font: &oxideav_ttf::Font<'_>,
    glyphs: &[u16],
    script: [u8; 4],
    features: &[[u8; 4]],
) -> Vec<(u16, usize)> {
    let run: Vec<RunGlyph> = glyphs
        .iter()
        .enumerate()
        .map(|(i, &gid)| RunGlyph::new(gid, i as u32))
        .collect();
    let options = features
        .iter()
        .fold(ShapeOptions::new(script), |options, &feature| {
            options.with_feature(feature)
        });
    font.shape_glyphs(&run, &options)
        .iter()
        .map(|g| (g.glyph_id, g.cluster as usize))
        .collect()
}

/// `glyphs` (each its id and feature mask, in logical order) after the
/// last stage of their substitutions (`last`, each feature with its mask,
/// see [`substitute_glyphs`]), with their advances and offsets in pixels:
/// the font's metrics, then its [default positioning
/// features](POSITION_FEATURES) for the run's script, lookup by lookup in
/// the font's order (kerning from the `kern` table where `GPOS` has none),
/// and the kerning of its `kerx` table where HarfBuzz would kern from that
/// (see [`super::kerx`]). Marks are attached to their base, and to each
/// other, against final positions; in a face where nothing places them,
/// they are placed by [fallback](marks::Fallback). A mark has no advance
/// but where HarfBuzz leaves it one (see [`MarkPlan::zeroes_marks`]).
///
/// The last substitutions and the positioning are one call to
/// `oxideav-ttf`'s lookup engine, which then knows which part of a
/// ligature formed there a mark comes after, and puts the mark on that
/// part (the shadda of اللّه in Noto Naskh Arabic, whose ligature is
/// `liga`'s): what it is told of the glyphs (ids, masks) says nothing of
/// the ligatures of the calls before. Unless the font lists the run's
/// substitutions and positioning under different scripts, which one call
/// can't do.
///
/// The glyphs come back in logical order too, each with the index in
/// `glyphs` of the glyph it comes from. In a right-to-left run they are
/// positioned for being drawn in reverse, which is what the caller does
/// with them.
#[allow(clippy::too_many_arguments)]
fn position(
    font: &oxideav_ttf::Font<'_>,
    glyphs: &[(u16, u32)],
    last: &[([u8; 4], u32)],
    tables: &Tables,
    kind: RunKind,
    scale: f32,
    face_idx: u16,
    info: &FaceShaping,
) -> Vec<(PositionedGlyph, usize)> {
    // A glyph `morx` deleted (a ligature's other parts) is none to the
    // lookup engine; `kerx` and Apple's `kern` see where it was.
    let deleted: Vec<u32> = (0..glyphs.len() as u32)
        .filter(|&i| glyphs[i as usize].0 == super::morx::DELETED)
        .collect();
    let mut run: Vec<RunGlyph> = glyphs
        .iter()
        .enumerate()
        .filter(|(_, g)| g.0 != super::morx::DELETED)
        .map(|(i, &(gid, mask))| RunGlyph::new(gid, i as u32).with_mask(mask))
        .collect();
    let plan = &info.marks;
    let gpos_kern = || {
        font.gpos_features_for_script(tables.gpos, None)
            .iter()
            .any(|f| f.tag == *b"kern")
    };
    let zero_marks = !kind.spacing_marks && plan.zeroes_marks(gpos_kern);
    let mut options = ShapeOptions::new(tables.gpos).with_zero_mark_advances(zero_marks);
    // Where each glyph of `run` comes from in `glyphs`.
    let mut from: Option<Vec<usize>> = None;
    match &tables.gsub {
        Some((script, listed)) if last.iter().any(|(f, _)| listed.contains(f)) => {
            if *script == tables.gpos {
                for &(tag, mask) in last {
                    options = options.with_shape_feature(ShapeFeature::new(tag).with_mask(mask));
                }
            } else {
                let mut options = ShapeOptions::new(*script);
                for &(tag, mask) in last {
                    options = options.with_shape_feature(ShapeFeature::new(tag).with_mask(mask));
                }
                let shaped = font.shape_glyphs(&run, &options);
                from = Some(shaped.iter().map(|g| g.cluster as usize).collect());
                run = shaped
                    .iter()
                    .enumerate()
                    .map(|(i, g)| RunGlyph::new(g.glyph_id, i as u32))
                    .collect();
            }
        }
        _ => {}
    }
    if kind.rtl {
        options = options.with_direction(Direction::RightToLeft);
    }
    let kerx = info
        .kerx
        .as_ref()
        .filter(|kerx| kerx.applies(font, tables.gpos));
    for &feature in POSITION_FEATURES {
        if kerx.is_none_or(|kerx| kerx.keeps(feature)) {
            options = options.with_feature(feature);
        }
    }
    let px = |units: i32| units as f32 * scale;
    let mut shaped = font.shape_glyphs(&run, &options);
    if plan.places_no_marks() {
        // As HarfBuzz in a font with no `GPOS`: a mark that lost its
        // advance moves back by it, in left-to-right text (not with
        // `morx`, which Apple Color Emoji's sequences rely on); then the
        // marks are placed by fallback, before `kerx` and Apple's `kern`
        // put their kerning on the advance before the next letter.
        let adjust = !kind.rtl && !plan.morx;
        if zero_marks && adjust {
            for g in shaped.iter_mut().filter(|g| font.is_mark_glyph(g.glyph_id)) {
                g.x_offset -= i32::from(font.glyph_advance(g.glyph_id));
            }
        }
        // Not in right-to-left text: Core Text leaves the points and vowels
        // of Apple's Hebrew and Arabic fonts without `GPOS` (Raanana, New
        // Peninim, Al Bayan, Damascus …) where they are drawn, where
        // HarfBuzz places them.
        if let Some(fallback) = plan.fallback.as_ref()
            && !kind.rtl
            && kind.falls_back(tables)
        {
            let origin = |cluster: u32| {
                let at = cluster as usize;
                from.as_ref().map_or(at, |from| from[at])
            };
            // Its ligatures' parts, but in a font with `morx`, which
            // HarfBuzz shapes with it, giving its ligatures none.
            let input = if plan.morx { &[][..] } else { glyphs };
            fallback.position(font, &mut shaped, input, origin, adjust);
        }
    }
    if let Some(kerx) = kerx {
        kerx.kern(font, &mut shaped, kind.rtl, !plan.synthesized, &deleted);
    }
    let mut out: Vec<(PositionedGlyph, usize)> = shaped
        .iter()
        .map(|g| {
            let at = g.cluster as usize;
            let glyph = PositionedGlyph {
                glyph_id: g.glyph_id,
                x_offset: px(g.x_offset),
                // Font units go up, pixels down.
                y_offset: 0.0 - px(g.y_offset),
                x_advance: px(g.x_advance),
                face_idx,
            };
            (glyph, from.as_ref().map_or(at, |from| from[at]))
        })
        .collect();
    if kind.rtl {
        // The engine hands a right-to-left run back in drawing order.
        out.reverse();
    }
    out
}

/// Widen the first glyph of each grapheme of `run` (as [`position`] gives
/// it) by `tracking` pixels, the font's [`Tracking`] at the text's size, as
/// HarfBuzz does: `continues` says, of the index a glyph comes from,
/// whether it continues the grapheme of the glyph before (it comes from a
/// mark). The run's first glyph begins one whatever it is.
///
/// HarfBuzz places a mark against the advances of the glyphs between it
/// and its base, tracking included: in left-to-right text a mark on a
/// widened base moves left with it (in right-to-left text the base's own
/// advance doesn't count). So does a glyph attached as a mark that begins
/// a grapheme of its own, as a reph does (from a RA), and it is widened too.
fn track(
    run: &mut [(PositionedGlyph, usize)],
    continues: impl Fn(usize) -> bool,
    tracking: f32,
    rtl: bool,
) {
    if tracking == 0.0 {
        return;
    }
    for (i, (glyph, from)) in run.iter_mut().enumerate() {
        let attached = glyph.x_advance == 0.0 && (glyph.x_offset != 0.0 || glyph.y_offset != 0.0);
        if i > 0 && !rtl && attached {
            glyph.x_offset -= tracking;
        }
        if i == 0 || !continues(*from) {
            glyph.x_advance += tracking;
        }
    }
}

/// Per face, by its stable id.
static FACES: Mutex<Option<HashMap<u64, Arc<FaceShaping>>>> = Mutex::new(None);

/// The ligature lookups of `font` that belong to a [positional
/// feature](POSITIONAL_FEATURES), under any script.
fn positional_ligatures(font: &oxideav_ttf::Font<'_>) -> Vec<u16> {
    let ligatures: Vec<u16> = font
        .gsub_lookup_list()
        .into_iter()
        .filter(|&(_, kind, _)| kind == LIGATURE)
        .map(|(i, _, _)| i)
        .collect();
    if ligatures.is_empty() {
        return ligatures;
    }
    let mut on = std::collections::HashSet::new();
    for &script in SCRIPTS {
        for feature in font.gsub_features_for_script(script, None) {
            if POSITIONAL_FEATURES.contains(&feature.tag) {
                on.extend(feature.lookup_indices);
            }
        }
    }
    ligatures.into_iter().filter(|i| on.contains(i)).collect()
}

fn face_shaping(face: &Face) -> Arc<FaceShaping> {
    let id = crate::render::font::stable_id(face);
    let mut cache = FACES.lock().unwrap_or_else(|e| e.into_inner());
    let map = cache.get_or_insert_with(HashMap::new);
    if let Some(l) = map.get(&id) {
        return l.clone();
    }
    let info = face
        .with_font(|font| {
            let header = super::morx::face_header(face.raw_bytes(), face.subfont_index());
            let table = |tag| super::morx::find_table(face.raw_bytes(), header, tag);
            let color = font.has_color_layers() || font.has_sbix() || font.has_color_bitmaps();
            // Its glyphs classed by their characters, for a font whose
            // `GDEF` classes none, and for one whose marks are placed by
            // fallback (see `marks`).
            let mut plan = MarkPlan::of(face);
            let synthesize = !table(b"GDEF").is_some_and(marks::has_glyph_classes);
            let fallback = plan.places_no_marks() && !color;
            let glyphs = if synthesize || fallback {
                table(b"cmap").map(|cmap| marks::classify(cmap, table(b"GSUB"), font.glyph_count()))
            } else {
                None
            };
            plan.synthesized = synthesize && glyphs.is_some();
            if fallback && let Some(glyphs) = &glyphs {
                let outlines = match (table(b"glyf"), table(b"CFF ").or(table(b"CFF2"))) {
                    (Some(_), _) => Some(marks::Outlines::Glyf),
                    (None, Some(_)) => Some(marks::Outlines::Cff),
                    (None, None) => None,
                };
                let bbox = |gid| {
                    let b = match outlines? {
                        marks::Outlines::Glyf => font.glyph_bounding_box(gid)?,
                        marks::Outlines::Cff => font.glyph_outline(gid).ok()?.bounds?,
                    };
                    Some([b.x_min, b.y_min, b.x_max, b.y_max])
                };
                plan.fallback =
                    marks::Fallback::new(&glyphs.marks, font.glyph_count(), outlines, bbox);
            }
            // A font whose marks are placed against its CFF outlines keeps
            // them, to read a base's box the first time it is asked for.
            let outlines = plan.fallback.is_some() && table(b"glyf").is_none();
            FaceShaping {
                ligatures: positional_ligatures(font),
                morx: table(b"morx")
                    .filter(|t| super::morx::usable(t))
                    .map(<[u8]>::to_vec),
                color,
                font: layout_font(face, glyphs.as_ref().filter(|_| synthesize), outlines),
                tracking: table(b"STAT").and(table(b"trak")).and_then(Tracking::parse),
                kerx: table(b"kerx")
                    .and_then(|kerx| {
                        let layout = super::kerx::Layout {
                            gsub: plan.gsub,
                            gpos: plan.gpos,
                        };
                        super::kerx::Kerx::parse(kerx, font.glyph_count(), layout, table(b"ankr"))
                    })
                    .or_else(|| {
                        let kern = table(b"kern")?;
                        super::kerx::Kerx::parse_apple_kern(kern, font.glyph_count(), plan.gpos)
                    }),
                would: Mutex::default(),
                marks: plan,
            }
        })
        .unwrap_or_default();
    let info = Arc::new(info);
    map.insert(id, info.clone());
    info
}

/// `text` shaped through `chain` at `size_px`, with the default features
/// only. Also reports whether any emoji sequence still needs a fallback.
///
/// The glyphs are in the text's order. Those of right-to-left text (Arabic
/// or Hebrew letters) are placed for being drawn last to first, which is
/// what layout does with a right-to-left run: the caller reverses them.
pub(crate) fn shape(chain: &FaceChain, text: &str, size_px: f32) -> (Vec<PositionedGlyph>, bool) {
    if text.is_empty() || size_px <= 0.0 {
        return (Vec::new(), false);
    }
    let sequences = emoji_seq::sequences(text);
    if sequences.is_empty() {
        return (shape_text(chain, text, size_px), false);
    }
    // Each emoji sequence on its own, in the color face that has it; the
    // text between them as usual.
    let mut out = Vec::new();
    let mut at = 0;
    let mut missing_emoji = false;
    for seq in sequences {
        let piece = &text[seq.clone()];
        let Some(mut run) = shape_sequence(chain, piece, size_px) else {
            missing_emoji = true;
            continue; // no color face has it: shaped with the text around it
        };
        missing_emoji |= !run.joined;
        if at < seq.start {
            out.append(&mut shape_text(chain, &text[at..seq.start], size_px));
        }
        out.append(&mut run.glyphs);
        at = seq.end;
    }
    if at < text.len() {
        out.append(&mut shape_text(chain, &text[at..], size_px));
    }
    (out, missing_emoji)
}

/// The characters that only say where a line may break (U+200B ZERO WIDTH
/// SPACE, U+00AD SOFT HYPHEN) or may not (U+2060 WORD JOINER, U+FEFF ZERO
/// WIDTH NO-BREAK SPACE): they take no room and draw nothing, whatever a
/// font has for them, which is often nothing (the missing-glyph box, an em
/// wide) and for the soft hyphen often a hyphen. The hyphen of a line that
/// breaks at a soft hyphen is the layout's to draw (see
/// [`linebreak`](super::linebreak)).
fn is_break_control(c: char) -> bool {
    matches!(c, '\u{00AD}' | '\u{200B}' | '\u{2060}' | '\u{FEFF}')
}

/// `text` (no emoji sequence in it, or none a color face has) shaped
/// through `chain`: the text between its [break
/// controls](is_break_control), each of those a space's glyph with no
/// advance, so that the run still has a glyph per character.
fn shape_text(chain: &FaceChain, text: &str, size_px: f32) -> Vec<PositionedGlyph> {
    if !text.contains(is_break_control) {
        return shape_plain(chain, text, size_px);
    }
    let blank = chain
        .face(0)
        .with_font(|font| font.glyph_index(' '))
        .ok()
        .flatten()
        .filter(|gid| *gid != 0)
        .map(|glyph_id| PositionedGlyph {
            glyph_id,
            x_offset: 0.0,
            y_offset: 0.0,
            x_advance: 0.0,
            face_idx: 0,
        });
    let mut out = Vec::new();
    let mut at = 0;
    for (i, c) in text.char_indices().filter(|(_, c)| is_break_control(*c)) {
        if at < i {
            out.append(&mut shape_plain(chain, &text[at..i], size_px));
        }
        out.extend(blank);
        at = i + c.len_utf8();
    }
    if at < text.len() {
        out.append(&mut shape_plain(chain, &text[at..], size_px));
    }
    out
}

/// [`shape_text`] for text with no break control in it: cut into runs of
/// one script, since a font lists its features per script (punctuation,
/// digits and spaces go with the letters before them), each run mapped to
/// glyphs through the chain. Kerning stops at a run's end, as it does at
/// a change of font.
fn shape_plain(chain: &FaceChain, text: &str, size_px: f32) -> Vec<PositionedGlyph> {
    // Latin and what has no script: one run, mapped without the chain.
    if let Some(mapped) = simple_mapping(chain, text) {
        return shape_mapped(chain, &mapped, RunKind::LATIN, size_px)
            .unwrap_or_else(|| chain.shape(text, size_px).unwrap_or_default());
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::with_capacity(chars.len());
    let mut faces = Faces::new(chain);
    let mut at = 0;
    for run in script_runs(&chars) {
        let len: usize = chars[run.start..run.end].iter().map(|c| c.len_utf8()).sum();
        let piece = &text[at..at + len];
        at += len;
        // Thai SARA AM split (not in a font shaped with `morx`, whose
        // own tables split it), then the run normalized for its fonts, as
        // HarfBuzz does before it looks at the font's lookups.
        let split = match run.script {
            Script::Thai | Script::Lao => split_sara_am(piece, |am, parts| {
                has_parts(chain, am, &parts) && !drawn_by_morx(chain, am)
            }),
            _ => None,
        };
        let normalized = match &split {
            Some(split) => {
                normalize::normalize(&split.chars().collect::<Vec<_>>(), run.script, &mut faces)
            }
            None => normalize::normalize(&chars[run.start..run.end], run.script, &mut faces),
        }
        .map(String::from_iter);
        let piece = normalized.as_deref().or(split.as_deref()).unwrap_or(piece);
        if let Some(mut run) = shape_aat(chain, &mut faces, piece, run.script, size_px) {
            out.append(&mut run);
            continue;
        }
        if run.script == Script::Myanmar
            && let Some(mut run) = shape_myanmar(chain, piece, size_px)
        {
            out.append(&mut run);
            continue;
        }
        if universal::shapes(run.script)
            && let Some(mut run) = universal::shape(chain, piece, run.script, size_px)
        {
            out.append(&mut run);
            continue;
        }
        if joining::joins(run.script)
            && let Some(mut run) = shape_joining(chain, piece, run.script, size_px)
        {
            out.append(&mut run);
            continue;
        }
        let before = run.start.checked_sub(1).map(|at| chars[at]);
        if (indic::shapes(run.script) || run.script == Script::Khmer)
            && let Some(mut run) = shape_indic(chain, piece, run.script, size_px, before)
        {
            out.append(&mut run);
            continue;
        }
        // The chain's own mapping, after its Arabic joining, Indic
        // reordering and keeping marks with their base. It positions the
        // glyphs too, which is thrown away: so only for text that needs it.
        let Ok(glyphs) = chain.shape_with_features(piece, size_px, &[]) else {
            continue;
        };
        let mapped: Vec<(u16, u16)> = glyphs.iter().map(|g| (g.face_idx, g.glyph_id)).collect();
        let tags = continuation_tags(chain, piece, &mapped);
        match shape_mapped_tagged(
            chain,
            &mapped,
            &tags,
            RunKind::of(run.script, piece),
            size_px,
        ) {
            Some(mut run) => out.append(&mut run),
            None => out.append(&mut chain.shape(piece, size_px).unwrap_or_default()),
        }
    }
    out
}

/// Whether a character continues the grapheme of the one before, for
/// HarfBuzz's spacing of graphemes by a font's [tracking](Tracking): a
/// mark, a ZERO WIDTH JOINER, an emoji skin tone, a tag character, or a
/// half-width katakana sound mark (`hb_set_unicode_props`).
fn continues(c: char) -> bool {
    intl::unicode::is_mark(c)
        || matches!(c, '\u{200D}' | '\u{1F3FB}'..='\u{1F3FF}' | '\u{FF9E}' | '\u{FF9F}' | '\u{E0020}'..='\u{E007F}')
}

/// The [tags](shape_syllables) of the glyphs the chain mapped `piece` to,
/// for the faces with a [tracking](Tracking): [`CONTINUES`] for a glyph
/// that is a mark's own glyph in that face. Empty where no face has one
/// (each glyph its own grapheme, which tracking then doesn't ask).
fn continuation_tags(chain: &FaceChain, piece: &str, mapped: &[(u16, u16)]) -> Vec<u32> {
    let mut tracked: Vec<u16> = mapped.iter().map(|g| g.0).collect();
    tracked.sort_unstable();
    tracked.dedup();
    tracked.retain(|&idx| face_shaping(chain.face(idx)).tracking.is_some());
    if tracked.is_empty() || !piece.chars().any(continues) {
        return Vec::new();
    }
    let mut marks: Vec<(u16, u16)> = Vec::new();
    for &idx in &tracked {
        let face = chain.face(idx);
        let info = face_shaping(face);
        info.with_font(face, |font| {
            marks.extend(
                piece
                    .chars()
                    .filter(|&c| continues(c))
                    .filter_map(|c| font.glyph_index(c))
                    .map(|gid| (idx, gid)),
            )
        });
    }
    mapped
        .iter()
        .map(|g| if marks.contains(g) { CONTINUES } else { 0 })
        .collect()
}

/// Thai SARA AM (U+0E33) and Lao AM (U+0EB3) as the two signs each stands
/// for, the ring (NIKHAHIT) then SARA AA, with the ring moved before the
/// marks written above the consonant ahead of it: a font can then put the
/// ring on the consonant and the tone mark over the ring, which it can't
/// with the ring drawn as part of the vowel. What HarfBuzz and Uniscribe do
/// before they look at the font.
///
/// `None` when `piece` has no such vowel. One is left whole unless
/// `has_parts` says, of the vowel and its two parts, that they can be
/// drawn.
fn split_sara_am(piece: &str, has_parts: impl Fn(char, [char; 2]) -> bool) -> Option<String> {
    const SARA_AM: [char; 2] = ['\u{0E33}', '\u{0EB3}'];
    if !piece.contains(SARA_AM) {
        return None;
    }
    // The marks drawn above a consonant (Lao's are Thai's, 0x80 further).
    let above = |c: char| {
        matches!(
            c as u32 & !0x80,
            0x0E31 | 0x0E34..=0x0E37 | 0x0E3B | 0x0E47..=0x0E4E
        )
    };
    let mut out: Vec<char> = Vec::with_capacity(piece.len());
    for c in piece.chars() {
        let parts = SARA_AM
            .contains(&c)
            .then(|| char::from_u32(c as u32 + 0x1A).zip(char::from_u32(c as u32 - 1)))
            .flatten()
            .filter(|&(ring, aa)| has_parts(c, [ring, aa]));
        let Some((ring, aa)) = parts else {
            out.push(c);
            continue;
        };
        let mut at = out.len();
        while at > 0 && above(out[at - 1]) {
            at -= 1;
        }
        out.insert(at, ring);
        out.push(aa);
    }
    Some(out.into_iter().collect())
}

/// A run of Myanmar, each syllable in the order it is drawn
/// ([`myanmar_syllables`]), its characters mapped to glyphs here rather
/// than by the chain (whose own reordering would move the vowel sign E
/// again). `None` if a face can't be read.
///
/// The ligatures of the positional features are formed within a syllable,
/// as HarfBuzz forms them: a kinzi's VIRAMA is not the stacking of the next
/// syllable's consonant under it.
fn shape_myanmar(chain: &FaceChain, piece: &str, size_px: f32) -> Option<Vec<PositionedGlyph>> {
    let kind = RunKind::of(Script::Myanmar, piece);
    let mut mapped = Vec::with_capacity(piece.len());
    let mut syllables = Vec::with_capacity(piece.len());
    for (n, syllable) in myanmar_syllables(piece).into_iter().enumerate() {
        // The first face that has the syllable's first character, for each
        // character it has: a mark stays with its consonant.
        let face_of = |c: char| (0..chain.len() as u16).find(|&idx| has_glyph(chain.face(idx), c));
        let main = face_of(syllable[0]);
        for &c in &syllable {
            let idx = main
                .filter(|&idx| has_glyph(chain.face(idx), c))
                .or_else(|| face_of(c));
            let gid = match idx {
                Some(idx) => chain.face(idx).with_font(|font| font.glyph_index(c)).ok()?,
                None => Some(0),
            };
            mapped.push((idx.unwrap_or(0), gid.unwrap_or(0)));
            syllables.push(n as u32 | if continues(c) { CONTINUES } else { 0 });
        }
    }
    shape_mapped_tagged(chain, &mapped, &syllables, kind, size_px)
}

/// `piece` of Myanmar cut into its syllables, each in the order HarfBuzz
/// and Uniscribe put it in before they look at the font: the vowel sign E
/// (U+1031) and the medial RA (U+103C), written after their consonant,
/// before it, in that order; a kinzi (NGA, or RA or MON NGA, with ASAT and
/// VIRAMA), written before its consonant, after it, where the font forms it
/// (`rphf`, or `abvs`). What is no syllable (a space, a digit) is one of
/// its own.
fn myanmar_syllables(piece: &str) -> Vec<Vec<char>> {
    const E: char = '\u{1031}';
    const MEDIAL_RA: char = '\u{103C}';
    const ASAT: char = '\u{103A}';
    const VIRAMA: char = '\u{1039}';
    // Consonants, and the independent vowels that take signs too.
    let base = |c: char| {
        matches!(c,
            '\u{1000}'..='\u{102A}'
            | '\u{103F}'
            | '\u{104E}'
            | '\u{1050}'..='\u{1055}'
            | '\u{105A}'..='\u{105D}'
            | '\u{1061}'
            | '\u{1065}'..='\u{1066}'
            | '\u{106E}'..='\u{1070}'
            | '\u{1075}'..='\u{1081}'
            | '\u{108E}'
            | '\u{25CC}')
    };
    // The signs, medials and marks that go with a consonant.
    let dependent = |c: char| {
        matches!(c,
            '\u{102B}'..='\u{103E}'
            | '\u{1056}'..='\u{1059}'
            | '\u{105E}'..='\u{1060}'
            | '\u{1062}'..='\u{1064}'
            | '\u{1067}'..='\u{106D}'
            | '\u{1071}'..='\u{1074}'
            | '\u{1082}'..='\u{108D}'
            | '\u{108F}'
            | '\u{109A}'..='\u{109D}'
            | '\u{FE00}'
            | '\u{200C}'..='\u{200D}')
    };
    let chars: Vec<char> = piece.chars().collect();
    let kinzi = |at: usize| {
        chars.len() > at + 3
            && matches!(chars[at], '\u{1004}' | '\u{101B}' | '\u{105A}')
            && chars[at + 1] == ASAT
            && chars[at + 2] == VIRAMA
            && base(chars[at + 3])
    };
    let mut out: Vec<Vec<char>> = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let lead = if kinzi(at) { 3 } else { 0 };
        let first = at + lead;
        if !base(chars[first]) {
            out.push(vec![chars[at]]);
            at += 1;
            continue;
        }
        // What goes with the consonant: its signs, and a consonant stacked
        // under it after a virama.
        let mut end = first + 1;
        while end < chars.len()
            && (dependent(chars[end]) || (chars[end - 1] == VIRAMA && base(chars[end])))
        {
            end += 1;
        }
        let rest = &chars[first + 1..end];
        let mut syllable: Vec<char> = Vec::with_capacity(end - at);
        syllable.extend(rest.iter().filter(|&&c| c == E));
        syllable.extend(rest.iter().filter(|&&c| c == MEDIAL_RA));
        syllable.push(chars[first]);
        syllable.extend(&chars[at..first]);
        syllable.extend(rest.iter().filter(|&&c| c != E && c != MEDIAL_RA));
        out.push(syllable);
        at = end;
    }
    out
}

/// Whether the first face of `chain` that has `c` is shaped with its `morx`
/// (see [`FaceShaping::morx`]).
fn drawn_by_morx(chain: &FaceChain, c: char) -> bool {
    (0..chain.len() as u16)
        .map(|idx| chain.face(idx))
        .find(|face| has_glyph(face, c))
        .is_some_and(|face| face_shaping(face).morx.is_some())
}

/// A run drawn by faces shaped with Apple's `morx` (see
/// [`FaceShaping::morx`]) alone: its characters mapped to glyphs as they
/// come and put through the font's `morx`, which joins, reorders and forms
/// what the script asks itself, as HarfBuzz shapes such a font (with its
/// "dumber" shaper, whatever the script) and Core Text does; a joiner's
/// glyph drawn as the font's space with no advance, as [`finish`] draws
/// it. `None` where another face draws some of it.
fn shape_aat(
    chain: &FaceChain,
    faces: &mut Faces<'_>,
    piece: &str,
    script: Script,
    size_px: f32,
) -> Option<Vec<PositionedGlyph>> {
    // Most text isn't: the face of its first character says so.
    let first = piece.chars().next()?;
    let idx = faces.first_with(first).map_or(0, |(idx, _)| idx);
    faces.info(idx).morx.as_ref()?;
    let chars: Vec<char> = piece.chars().collect();
    let mapped = map_chars(faces, &chars);
    let mut stretches: Vec<(u16, usize, usize)> = Vec::new();
    for (i, &(idx, _)) in mapped.iter().enumerate() {
        match stretches.last_mut() {
            Some((last, _, end)) if *last == idx => *end = i + 1,
            _ => stretches.push((idx, i, i + 1)),
        }
    }
    if !stretches
        .iter()
        .all(|&(idx, ..)| faces.info(idx).morx.is_some())
    {
        return None;
    }
    let kind = RunKind::of(script, piece);
    let mut out = Vec::with_capacity(chars.len());
    for (face_idx, start, end) in stretches {
        let info = faces.info(face_idx);
        let run = info.with_font(chain.face(face_idx), |font| {
            let gids: Vec<u16> = mapped[start..end].iter().map(|g| g.1).collect();
            let mut run = shape_run(font, &gids, size_px, face_idx, &info, kind);
            hide_joiners(font, &mut run, &chars[start..end], &mapped[start..end]);
            run
        })?;
        out.extend(run);
    }
    Some(out)
}

/// The glyphs in `run` of the characters of `chars` (mapped to glyphs as
/// `mapped`) that show nothing, joiners and selectors, drawn as `font`'s
/// space with no advance, as HarfBuzz draws them
/// (`hb_ot_hide_default_ignorables`): in a run shaped with `morx`, which
/// keeps no track of what character a glyph comes from, every glyph the
/// font maps one of them to (its missing glyph where it has none for them,
/// and every character it has none for is one).
fn hide_joiners(
    font: &oxideav_ttf::Font<'_>,
    run: &mut [PositionedGlyph],
    chars: &[char],
    mapped: &[(u16, u16)],
) {
    let missing = || {
        chars
            .iter()
            .zip(mapped)
            .all(|(&c, &(_, gid))| gid != 0 || is_ignorable(c))
    };
    let hidden: Vec<u16> = chars
        .iter()
        .zip(mapped)
        .filter(|&(&c, &(_, gid))| is_ignorable(c) && (gid != 0 || missing()))
        .map(|(_, &(_, gid))| gid)
        .collect();
    if hidden.is_empty() {
        return;
    }
    let Some(space) = font.glyph_index(' ').filter(|&g| g != 0) else {
        return;
    };
    for g in run.iter_mut().filter(|g| hidden.contains(&g.glyph_id)) {
        *g = PositionedGlyph {
            glyph_id: space,
            x_offset: 0.0,
            y_offset: 0.0,
            x_advance: 0.0,
            ..*g
        };
    }
}

/// Whether the face of `chain` that draws `whole` has both `parts` too: a
/// vowel is split only if the same font draws what it is split into.
fn has_parts(chain: &FaceChain, whole: char, parts: &[char]) -> bool {
    let faces = || (0..chain.len() as u16).map(|idx| chain.face(idx));
    faces()
        .find(|face| has_glyph(face, whole))
        .or_else(|| faces().find(|face| parts.first().is_some_and(|&c| has_glyph(face, c))))
        .is_some_and(|face| parts.iter().all(|&c| has_glyph(face, c)))
}

/// Whether `face` has a glyph for `c`.
fn has_glyph(face: &Face, c: char) -> bool {
    matches!(face.with_font(|font| font.glyph_index(c)), Ok(Some(gid)) if gid != 0)
}

/// A run of one script, given as each glyph's face and id: every stretch
/// one face draws is shaped in that face. `None` if a face can't be read.
fn shape_mapped(
    chain: &FaceChain,
    mapped: &[(u16, u16)],
    kind: RunKind,
    size_px: f32,
) -> Option<Vec<PositionedGlyph>> {
    shape_mapped_tagged(chain, mapped, &[], kind, size_px)
}

/// [`shape_mapped`] with each glyph's tag: its syllable, and whether it
/// continues a grapheme (see [`shape_syllables`]).
fn shape_mapped_tagged(
    chain: &FaceChain,
    mapped: &[(u16, u16)],
    tags: &[u32],
    kind: RunKind,
    size_px: f32,
) -> Option<Vec<PositionedGlyph>> {
    let mut out = Vec::with_capacity(mapped.len());
    let mut start = 0;
    while start < mapped.len() {
        let face_idx = mapped[start].0;
        let mut end = start + 1;
        while end < mapped.len() && mapped[end].0 == face_idx {
            end += 1;
        }
        let gids: Vec<u16> = mapped[start..end].iter().map(|g| g.1).collect();
        let face = chain.face(face_idx);
        let info = face_shaping(face);
        let tags = tags.get(start..end).unwrap_or_default();
        let mut run = info.with_font(face, |font| {
            shape_syllables(font, &gids, tags, size_px, face_idx, &info, kind)
        })?;
        out.append(&mut run);
        start = end;
    }
    Some(out)
}

/// Whether the chain maps `c` on its own, from the first face that has it:
/// Latin before the combining marks, and the punctuation, currency,
/// letterlike and arrow blocks without the joiners and direction marks.
/// No combining mark, Arabic or Indic letter is among them, which are what
/// the chain's joining, reordering and mark handling change.
fn maps_alone(c: char) -> bool {
    matches!(c,
        '\0'..='\u{02FF}'
        | '\u{2000}'..='\u{200B}'
        | '\u{2010}'..='\u{2027}'
        | '\u{202F}'..='\u{205F}'
        | '\u{20A0}'..='\u{20CF}'
        | '\u{2100}'..='\u{21FF}')
}

/// The chain's mapping of `text` when every character [maps
/// alone](maps_alone): each from the first face that has it (the
/// primary's `.notdef` if none does). That is what the chain's own mapping
/// gives such text, without the positioning pass that comes with it.
/// `None` too for a letter no face has that [is drawn by its
/// parts](normalize::decomposes) (`ř` in Noto Sans CJK, as `r` and a caron).
fn simple_mapping(chain: &FaceChain, text: &str) -> Option<Vec<(u16, u16)>> {
    if !text.chars().all(maps_alone) {
        return None;
    }
    let mut out = Vec::with_capacity(text.len());
    for ch in text.chars() {
        let mut found = (0, 0);
        for idx in 0..chain.len() as u16 {
            match chain.face(idx).with_font(|font| font.glyph_index(ch)) {
                Ok(Some(gid)) if gid != 0 => {
                    found = (idx, gid);
                    break;
                }
                Ok(_) => {}
                Err(_) => return None,
            }
        }
        if found == (0, 0) && normalize::decomposes(ch) {
            return None;
        }
        out.push(found);
    }
    Some(out)
}

/// One face's run: the default-on substitutions ([`STAGES`], and the
/// ligatures of the positional features after the first), then
/// [positioning](position). A face with a `morx` table and no `GSUB` goes
/// through its `morx` instead.
///
/// The substitutions are the run's script's: a Thai font lists under
/// `thai` alone the `ccmp` that picks a tone mark's form over an upper
/// vowel or beside a tall consonant.
fn shape_run(
    font: &oxideav_ttf::Font<'_>,
    gids: &[u16],
    size_px: f32,
    face_idx: u16,
    info: &FaceShaping,
    kind: RunKind,
) -> Vec<PositionedGlyph> {
    shape_syllables(font, gids, &[], size_px, face_idx, info, kind)
}

/// A glyph's tag (see [`shape_syllables`]) when it continues the grapheme
/// of the glyph before: it comes from a mark.
const CONTINUES: u32 = 1 << 31;

/// [`shape_run`] with each glyph's tag (`tags`, one per glyph, or empty for
/// none): its syllable, in the low bits, and [`CONTINUES`] for a glyph
/// that continues the grapheme of the one before. The ligatures of the
/// positional features are formed within a syllable, as HarfBuzz forms
/// them; the font's [tracking](Tracking) widens a grapheme's first glyph.
/// A glyph keeps the tag of the one it comes from through the
/// substitutions (a ligature, its first part's).
fn shape_syllables(
    font: &oxideav_ttf::Font<'_>,
    gids: &[u16],
    tags: &[u32],
    size_px: f32,
    face_idx: u16,
    info: &FaceShaping,
    kind: RunKind,
) -> Vec<PositionedGlyph> {
    let scale = size_px / font.units_per_em().max(1) as f32;
    let tables = Tables::of(font, kind);
    let tracking = info.tracking_at(size_px);
    if let Some(morx) = &info.morx {
        let shaped = super::morx::apply(morx, font.glyph_count(), gids, kind.rtl);
        let shaped: Vec<(u16, u32)> = shaped.into_iter().map(|gid| (gid, 0)).collect();
        let mut run = position(font, &shaped, &[], &tables, kind, scale, face_idx, info);
        track(&mut run, |_| false, tracking * scale, kind.rtl);
        return run.into_iter().map(|(glyph, _)| glyph).collect();
    }
    // A stage of features, if the font lists any of them for the script,
    // each glyph with the tag of the one it comes from.
    let stage = |features: &[[u8; 4]], glyphs: Vec<u16>, tags: Vec<u32>| match &tables.gsub {
        Some((script, listed)) if features.iter().any(|f| listed.contains(f)) => {
            if tags.is_empty() {
                (substitute(font, &glyphs, *script, features), tags)
            } else {
                substitute_traced(font, &glyphs, *script, features)
                    .into_iter()
                    .map(|(gid, from)| (gid, tags.get(from).copied().unwrap_or(0)))
                    .unzip()
            }
        }
        _ => (glyphs, tags),
    };
    let (mut shaped, mut tags) = stage(STAGES[0], gids.to_vec(), tags.to_vec());
    // Each lookup over the whole run in turn, as OpenType applies them: a
    // later lookup sees an earlier one's ligatures. A ligature doesn't take
    // glyphs of two syllables.
    let one_syllable = |tags: &[u32], at: usize, count: usize| {
        tags.get(at..at + count)
            .is_none_or(|of| of.iter().all(|&s| (s ^ of[0]) & !CONTINUES == 0))
    };
    for &lookup in info.ligatures.iter() {
        let mut out = Vec::with_capacity(shaped.len());
        let mut kept = Vec::with_capacity(tags.len());
        let mut i = 0;
        while i < shaped.len() {
            if let Some((glyph, count)) = font.gsub_apply_lookup_type_4(lookup, &shaped[i..])
                && count >= 2
                && i + count <= shaped.len()
                && one_syllable(&tags, i, count)
            {
                out.push(glyph);
                kept.extend(tags.get(i));
                i += count;
            } else {
                out.push(shaped[i]);
                kept.extend(tags.get(i));
                i += 1;
            }
        }
        shaped = out;
        tags = kept;
    }
    // The engine applies a stage's lookups the same way: Segoe UI Emoji
    // forms the emoji heart of U+2764 U+FE0F before the couple it is part
    // of.
    (shaped, tags) = stage(STAGES[1], shaped, tags);
    let shaped: Vec<(u16, u32)> = shaped.into_iter().map(|gid| (gid, 0)).collect();
    let mut run = position(font, &shaped, LAST, &tables, kind, scale, face_idx, info);
    let continues = |from: usize| tags.get(from).is_some_and(|&t| t & CONTINUES != 0);
    track(&mut run, continues, tracking * scale, kind.rtl);
    run.into_iter().map(|(glyph, _)| glyph).collect()
}

/// A glyph of a run whose characters are mapped to glyphs here (the
/// joining scripts, Telugu and Kannada), with what shaping it needs to know
/// through the substitutions: a glyph a lookup puts in has the fields of
/// the glyph it comes from (a ligature, its first part's) but its id.
#[derive(Clone, Copy, Debug, Default)]
struct Glyph {
    gid: u16,
    /// The features that act on it (see `RunGlyph::mask`).
    mask: u32,
    /// The index of the character it comes from.
    from: u32,
    /// Its syllable (Telugu, Kannada): a number, shifted 4 bits, and the
    /// syllable's kind.
    syllable: u32,
    /// Its category and position in its syllable (see [`indic`]; for
    /// [`universal`], `pos` is whether it is a later part of a glyph a
    /// lookup split).
    cat: u8,
    pos: u8,
    /// Whether it is a ligature: it took the place of the glyphs after it.
    ligated: bool,
    /// Whether its syllable starts a word (see [`indic`]).
    word_start: bool,
}

/// `glyphs` after the lookups of `features`, each with its mask (0 for the
/// whole run, else the glyphs whose mask shares a bit with it), under
/// `script`, through `oxideav-ttf`'s lookup engine.
fn substitute_glyphs(
    font: &oxideav_ttf::Font<'_>,
    glyphs: &[Glyph],
    script: [u8; 4],
    features: &[([u8; 4], u32)],
) -> Vec<Glyph> {
    let run: Vec<RunGlyph> = glyphs
        .iter()
        .enumerate()
        .map(|(i, g)| RunGlyph::new(g.gid, i as u32).with_mask(g.mask))
        .collect();
    let options = features
        .iter()
        .fold(ShapeOptions::new(script), |options, &(tag, mask)| {
            if mask == 0 {
                options.with_feature(tag)
            } else {
                options.with_masked_feature(tag, mask)
            }
        });
    let shaped = font.shape_glyphs(&run, &options);
    let mut out: Vec<Glyph> = shaped
        .iter()
        .map(|s| Glyph {
            gid: s.glyph_id,
            ..glyphs[s.cluster as usize]
        })
        .collect();
    // A glyph gone from the run was taken into the glyph before it.
    let same = shaped.len() == glyphs.len()
        && shaped
            .iter()
            .enumerate()
            .all(|(i, s)| s.cluster as usize == i);
    if !same {
        let mut kept = vec![false; glyphs.len()];
        for s in &shaped {
            kept[s.cluster as usize] = true;
        }
        for gone in (0..glyphs.len()).filter(|&i| !kept[i]) {
            if let Some(j) = shaped.iter().rposition(|s| (s.cluster as usize) < gone) {
                out[j].ligated = true;
            }
        }
    }
    out
}

/// `glyphs` after each of `stages` in turn whose features the font lists
/// for the run's script.
fn apply_stages(
    font: &oxideav_ttf::Font<'_>,
    tables: &Tables,
    mut glyphs: Vec<Glyph>,
    stages: &[&[([u8; 4], u32)]],
) -> Vec<Glyph> {
    let Some((script, listed)) = &tables.gsub else {
        return glyphs;
    };
    for stage in stages {
        if stage.iter().any(|(f, _)| listed.contains(f)) {
            glyphs = substitute_glyphs(font, &glyphs, *script, stage);
        }
    }
    glyphs
}

/// The faces of a chain, each's shaping data asked for once.
struct Faces<'a> {
    chain: &'a FaceChain,
    info: Vec<Option<Arc<FaceShaping>>>,
}

impl<'a> Faces<'a> {
    fn new(chain: &'a FaceChain) -> Self {
        Faces {
            chain,
            info: vec![None; chain.len()],
        }
    }

    fn info(&mut self, idx: u16) -> Arc<FaceShaping> {
        let chain = self.chain;
        self.info[usize::from(idx)]
            .get_or_insert_with(|| face_shaping(chain.face(idx)))
            .clone()
    }

    /// Face `idx`'s glyph for `c`, if it has one.
    fn glyph(&mut self, idx: u16, c: char) -> Option<u16> {
        let info = self.info(idx);
        info.with_font(self.chain.face(idx), |font| font.glyph_index(c))
            .flatten()
            .filter(|&gid| gid != 0)
    }

    /// The first face that has `c`, and its glyph.
    fn first_with(&mut self, c: char) -> Option<(u16, u16)> {
        (0..self.chain.len() as u16).find_map(|idx| Some((idx, self.glyph(idx, c)?)))
    }
}

impl normalize::Fonts for Faces<'_> {
    fn font_for(&mut self, c: char) -> Option<u16> {
        self.first_with(c).map(|(idx, _)| idx)
    }

    fn has(&mut self, font: u16, c: char) -> bool {
        self.glyph(font, c).is_some()
    }

    /// Whether the face's `GPOS` has `mark` under the script it positions
    /// Hebrew by (HarfBuzz's `has_gpos_mark`).
    fn places_hebrew_marks(&mut self, font: u16) -> bool {
        const HEBREW: RunKind = RunKind {
            tags: &[*b"hebr"],
            rtl: true,
            spacing_marks: false,
            fallback_marks: FallbackMarks::Yes,
        };
        let info = self.info(font);
        info.with_font(self.chain.face(font), |f| {
            let script = Tables::of(f, HEBREW).gpos;
            f.gpos_features_for_script(script, None)
                .iter()
                .any(|feature| feature.tag == *b"mark")
        })
        .unwrap_or(false)
    }

    fn shaped_by_morx(&mut self, font: u16) -> bool {
        self.info(font).morx.is_some()
    }

    fn zero_width(&mut self, font: u16, c: char) -> bool {
        let Some(gid) = self.glyph(font, c) else {
            return false;
        };
        let info = self.info(font);
        info.with_font(self.chain.face(font), |f| f.glyph_advance(gid) == 0)
            .unwrap_or(false)
    }
}

/// Whether `c` has no glyph of its own to show (a joiner, a selector, a
/// direction mark): hidden after shaping, as HarfBuzz hides it.
fn is_ignorable(c: char) -> bool {
    intl::unicode::is_default_ignorable(c)
}

/// Each of `chars` mapped to a face of the chain and its glyph there: the
/// first face that has it, but a mark, joiner or other character that
/// goes with the one before from the face of that one where it has it. A
/// joiner no face has stays in the face of the character before, with no
/// glyph (see [`finish`]).
fn map_chars(faces: &mut Faces<'_>, chars: &[char]) -> Vec<(u16, u16)> {
    let mut out: Vec<(u16, u16)> = Vec::with_capacity(chars.len());
    for &c in chars {
        let prev = out.last().map(|&(idx, _)| idx);
        let attached = intl::unicode::is_mark(c)
            || is_ignorable(c)
            || intl::unicode::joining_type(c) == intl::unicode::JoiningType::Transparent;
        let found = prev
            .filter(|_| attached)
            .and_then(|idx| Some((idx, faces.glyph(idx, c)?)))
            .or_else(|| faces.first_with(c));
        out.push(found.unwrap_or_else(|| {
            let idx = prev.filter(|_| is_ignorable(c)).unwrap_or(0);
            (idx, 0)
        }));
    }
    out
}

/// A run whose characters were mapped here, after all but its last stage
/// of substitutions (`glyphs`, from `chars`, which `mapped` mapped to
/// glyphs): its last stage, `last`, and its positioning
/// ([`position`]), the font's tracking, and the characters that show
/// nothing (joiners, selectors) drawn as the font's space with no advance
/// where no lookup changed their glyph: what HarfBuzz draws for them
/// (`hb_ot_hide_default_ignorables`).
#[allow(clippy::too_many_arguments)]
fn finish(
    font: &oxideav_ttf::Font<'_>,
    glyphs: &[Glyph],
    last: &[([u8; 4], u32)],
    tables: &Tables,
    chars: &[char],
    mapped: &[(u16, u16)],
    kind: RunKind,
    size_px: f32,
    face_idx: u16,
    info: &FaceShaping,
) -> Vec<PositionedGlyph> {
    let scale = size_px / font.units_per_em().max(1) as f32;
    let input: Vec<(u16, u32)> = glyphs.iter().map(|g| (g.gid, g.mask)).collect();
    let mut run = position(font, &input, last, tables, kind, scale, face_idx, info);
    let continues = |at: usize| continues(chars[glyphs[at].from as usize]);
    track(
        &mut run,
        continues,
        info.tracking_at(size_px) * scale,
        kind.rtl,
    );
    let space = font.glyph_index(' ').filter(|&g| g != 0);
    run.into_iter()
        .map(|(mut out, at)| {
            let i = glyphs[at].from as usize;
            if is_ignorable(chars[i]) && out.glyph_id == mapped[i].1 {
                out.glyph_id = space.unwrap_or(out.glyph_id);
                out.x_advance = 0.0;
                out.x_offset = 0.0;
                out.y_offset = 0.0;
            }
            out
        })
        .collect()
}

/// The stages of HarfBuzz's Arabic shaper (Arabic, Syriac): each joining
/// form's feature on its own, `rlig` before `calt` in Arabic.
const ARABIC_STAGES: &[&[([u8; 4], u32)]] = &[
    &[(*b"ccmp", 0), (*b"locl", 0)],
    &[(*b"isol", Form::Isol.mask())],
    &[(*b"fina", Form::Fina.mask())],
    &[(*b"fin2", Form::Fin2.mask())],
    &[(*b"fin3", Form::Fin3.mask())],
    &[(*b"medi", Form::Medi.mask())],
    &[(*b"med2", Form::Med2.mask())],
    &[(*b"init", Form::Init.mask())],
    &[(*b"rlig", 0)],
    &[(*b"calt", 0)],
    &[(*b"rclt", 0), (*b"liga", 0), (*b"clig", 0), (*b"mset", 0)],
];

/// [`ARABIC_STAGES`] for Syriac: `rlig` and `calt` together.
const SYRIAC_STAGES: &[&[([u8; 4], u32)]] = &[
    ARABIC_STAGES[0],
    ARABIC_STAGES[1],
    ARABIC_STAGES[2],
    ARABIC_STAGES[3],
    ARABIC_STAGES[4],
    ARABIC_STAGES[5],
    ARABIC_STAGES[6],
    ARABIC_STAGES[7],
    &[(*b"rlig", 0), (*b"calt", 0)],
    ARABIC_STAGES[10],
];

/// The stages of HarfBuzz's Universal Shaping Engine ([`universal`],
/// which applies the first two to each syllable on its own, `rphf` and
/// `pref` between them), and for the other joining scripts (N'Ko,
/// Mongolian, Adlam …) in a font it leaves to the caller: the joining
/// forms together, after the syllables' own features.
const USE_STAGES: &[&[([u8; 4], u32)]] = &[
    &[(*b"locl", 0), (*b"ccmp", 0), (*b"nukt", 0), (*b"akhn", 0)],
    &[
        (*b"rkrf", 0),
        (*b"abvf", 0),
        (*b"blwf", 0),
        (*b"half", 0),
        (*b"pstf", 0),
        (*b"vatu", 0),
        (*b"cjct", 0),
    ],
    &[
        (*b"isol", Form::Isol.mask()),
        (*b"init", Form::Init.mask()),
        (*b"medi", Form::Medi.mask()),
        (*b"fina", Form::Fina.mask()),
    ],
    &[
        (*b"abvs", 0),
        (*b"blws", 0),
        (*b"haln", 0),
        (*b"pres", 0),
        (*b"psts", 0),
        (*b"rlig", 0),
        (*b"calt", 0),
        (*b"liga", 0),
        (*b"clig", 0),
        (*b"rclt", 0),
    ],
];

/// A run of a joining script (Arabic, Syriac, N'Ko, Mongolian …), its
/// characters mapped to glyphs here, each letter's joining form worked out
/// from its `Joining_Type` ([`joining::forms`]), and the font's `isol`,
/// `init`, `medi` and `fina` (and Syriac's `fin2`, `fin3`, `med2`) applied
/// each to the letters of that form, in HarfBuzz's stages.
///
/// A font shaped with Apple's `morx` (Geeza Pro) joins the letters through
/// it instead. `None` (the chain joins it, through Unicode's Arabic
/// presentation forms, as HarfBuzz does) for Arabic in a font with none of
/// those features.
fn shape_joining(
    chain: &FaceChain,
    piece: &str,
    script: Script,
    size_px: f32,
) -> Option<Vec<PositionedGlyph>> {
    let chars: Vec<char> = piece.chars().collect();
    let forms = joining::forms(&chars, script);
    let mut faces = Faces::new(chain);
    let mapped = map_chars(&mut faces, &chars);
    let kind = RunKind::of(script, piece);
    let stages = match script {
        Script::Arabic => ARABIC_STAGES,
        Script::Syriac => SYRIAC_STAGES,
        _ => USE_STAGES,
    };
    let mut out = Vec::with_capacity(chars.len());
    let mut start = 0;
    while start < mapped.len() {
        let face_idx = mapped[start].0;
        let end = mapped[start..]
            .iter()
            .position(|g| g.0 != face_idx)
            .map_or(mapped.len(), |n| start + n);
        let glyphs: Vec<Glyph> = (start..end)
            .map(|i| Glyph {
                gid: mapped[i].1,
                mask: forms[i].map_or(0, Form::mask),
                from: i as u32,
                ..Glyph::default()
            })
            .collect();
        let info = faces.info(face_idx);
        let run = info.with_font(chain.face(face_idx), |font| {
            let tables = Tables::of(font, kind);
            if info.morx.is_some() {
                // Through the font's `morx`, as `shape_aat` shapes it.
                let gids: Vec<u16> = glyphs.iter().map(|g| g.gid).collect();
                let mut run = shape_run(font, &gids, size_px, face_idx, &info, kind);
                hide_joiners(font, &mut run, &chars[start..end], &mapped[start..end]);
                return Some(run);
            }
            let listed = tables.gsub.as_ref().map_or(&[][..], |(_, l)| &l[..]);
            if script == Script::Arabic && !Form::ALL.iter().any(|f| listed.contains(&f.feature()))
            {
                return None;
            }
            let (last, stages) = stages.split_last()?;
            let shaped = apply_stages(font, &tables, glyphs, stages);
            Some(finish(
                font, &shaped, last, &tables, &chars, &mapped, kind, size_px, face_idx, &info,
            ))
        })??;
        out.extend(run);
        start = end;
    }
    Some(out)
}

/// A run of an Indic script or Khmer (normalized: a vowel sign written in
/// two parts split into them where the font has them), its characters
/// mapped to glyphs here (a dotted circle put before a vowel sign with no
/// consonant), cut into syllables and shaped as HarfBuzz shapes them
/// ([`indic`], [`khmer`]). Each
/// syllable is drawn by the first face that has its first character;
/// `before` is the character before the run, if any. A face with `morx` and
/// no `GSUB` is shaped through its `morx` alone.
fn shape_indic(
    chain: &FaceChain,
    piece: &str,
    script: Script,
    size_px: f32,
    before: Option<char>,
) -> Option<Vec<PositionedGlyph>> {
    let mut faces = Faces::new(chain);
    let mut chars: Vec<char> = piece.chars().collect();
    let khmer = script == Script::Khmer;
    let props_of = |c: char| match khmer {
        true => (khmer::category(c), 0),
        false => indic::props(c),
    };
    let cut = |props: &[(u8, u8)]| {
        let cats: Vec<u8> = props.iter().map(|p| p.0).collect();
        match khmer {
            true => khmer::syllables(&cats),
            false => indic::syllables(&cats),
        }
    };
    let broken = if khmer {
        khmer::BROKEN_CLUSTER
    } else {
        indic::BROKEN_CLUSTER
    };
    let mut props: Vec<(u8, u8)> = chars.iter().map(|&c| props_of(c)).collect();
    let mut cuts = cut(&props);
    // A dotted circle before a syllable that has no base, as HarfBuzz puts
    // one, where the face that draws the syllable has one.
    const DOTTED_CIRCLE: char = '\u{25CC}';
    if cuts.iter().any(|&(_, kind)| kind == broken) {
        let mut with: Vec<char> = Vec::with_capacity(chars.len() + 2);
        let mut start = 0;
        for &(end, kind) in &cuts {
            if kind == broken
                && let Some((idx, _)) = faces.first_with(chars[start])
                && faces.info(idx).morx.is_none()
                && faces.glyph(idx, DOTTED_CIRCLE).is_some()
            {
                with.push(DOTTED_CIRCLE);
            }
            with.extend(&chars[start..end]);
            start = end;
        }
        chars = with;
        props = chars.iter().map(|&c| props_of(c)).collect();
        cuts = cut(&props);
    }
    // Each syllable's characters from the face of its first (past a dotted
    // circle put in), where it has them.
    let mut glyphs: Vec<(u16, Glyph)> = Vec::with_capacity(chars.len());
    let mut start = 0;
    for (n, &(end, kind)) in cuts.iter().enumerate() {
        let first = chars[start..end]
            .iter()
            .find(|&&c| c != DOTTED_CIRCLE)
            .unwrap_or(&chars[start]);
        let main = faces.first_with(*first).map(|(idx, _)| idx);
        // A word starts after what is no letter, mark or format character
        // (HarfBuzz's test for `init`).
        let word_start = start
            .checked_sub(1)
            .map(|at| chars[at])
            .or(before)
            .is_none_or(|c| {
                use intl::unicode::GeneralCategory as Gc;
                !matches!(
                    intl::unicode::general_category(c),
                    Gc::Format
                        | Gc::Unassigned
                        | Gc::PrivateUse
                        | Gc::Surrogate
                        | Gc::LowercaseLetter
                        | Gc::ModifierLetter
                        | Gc::OtherLetter
                        | Gc::TitlecaseLetter
                        | Gc::UppercaseLetter
                        | Gc::SpacingMark
                        | Gc::EnclosingMark
                        | Gc::NonspacingMark
                )
            });
        for i in start..end {
            let c = chars[i];
            let (idx, gid) = main
                .and_then(|idx| Some((idx, faces.glyph(idx, c)?)))
                .or_else(|| faces.first_with(c))
                .unwrap_or((main.unwrap_or(0), 0));
            let (cat, pos) = props[i];
            glyphs.push((
                idx,
                Glyph {
                    gid,
                    from: i as u32,
                    syllable: (n as u32) << 4 | kind,
                    cat,
                    pos,
                    word_start,
                    ..Glyph::default()
                },
            ));
        }
        start = end;
    }
    let mapped: Vec<(u16, u16)> = glyphs.iter().map(|&(idx, g)| (idx, g.gid)).collect();
    let kind = RunKind::of(script, piece);
    let mut out = Vec::with_capacity(glyphs.len());
    let mut start = 0;
    while start < glyphs.len() {
        let face_idx = glyphs[start].0;
        let end = glyphs[start..]
            .iter()
            .position(|g| g.0 != face_idx)
            .map_or(glyphs.len(), |n| start + n);
        let run: Vec<Glyph> = glyphs[start..end].iter().map(|g| g.1).collect();
        let info = faces.info(face_idx);
        let run = info.with_font(chain.face(face_idx), |font| {
            if info.morx.is_some() {
                // Through the font's `morx`, which puts the syllables in
                // order itself, as HarfBuzz shapes such a font.
                let gids: Vec<u16> = run.iter().map(|g| g.gid).collect();
                return shape_run(font, &gids, size_px, face_idx, &info, kind);
            }
            let tables = Tables::of(font, kind);
            let (shaped, last) = match khmer {
                true => (khmer::shape(font, &tables, run), khmer::LAST),
                false => (indic::shape(font, &tables, &info, run, script), indic::LAST),
            };
            finish(
                font, &shaped, last, &tables, &chars, &mapped, kind, size_px, face_idx, &info,
            )
        })?;
        out.extend(run);
        start = end;
    }
    Some(out)
}

struct Sequence {
    glyphs: Vec<PositionedGlyph>,
    joined: bool,
}

/// The first color face that joins the whole sequence wins. Segoe UI Emoji
/// has regional indicators but no country flags: keep its letters only if
/// no later face joins them. Prefer parts to missing-glyph boxes.
fn shape_sequence(chain: &FaceChain, seq: &str, size_px: f32) -> Option<Sequence> {
    let mut parts = None;
    let mut incomplete = None;
    for face_idx in 0..chain.len() as u16 {
        let Some(run) = sequence_in_face(chain, face_idx, seq, size_px) else {
            continue;
        };
        if run.glyphs.iter().any(|g| g.glyph_id == 0) {
            incomplete.get_or_insert(Sequence {
                joined: false,
                ..run
            });
        } else if run.joined {
            return Some(run);
        } else {
            parts.get_or_insert(run);
        }
    }
    parts.or(incomplete)
}

/// Selectors and joiners the face doesn't map are left out. The sequence
/// is tried with the face's own selector glyphs and without them (fonts
/// list their sequences either way; HarfBuzz skips them when matching),
/// and the form with fewer glyphs wins. What joiners and selectors are
/// left (a ZWJ sequence the font lacks draws as its parts) are dropped.
fn sequence_in_face(chain: &FaceChain, face_idx: u16, seq: &str, size_px: f32) -> Option<Sequence> {
    let face = chain.face(face_idx);
    let info = face_shaping(face);
    if !info.color {
        return None;
    }
    info.with_font(face, |font| {
        let base = font
            .glyph_index(seq.chars().next()?)
            .filter(|&gid| gid != 0)?;
        let chars: Vec<char> = seq.chars().collect();
        // Each character with its glyph, and its glyph for the selector
        // after it (`cmap` format 14) where the font has one.
        let mut mapped: Vec<(char, u16, u16)> = Vec::with_capacity(chars.len());
        for (k, &c) in chars.iter().enumerate() {
            let gid = font.glyph_index(c).unwrap_or(0);
            let selected = match chars.get(k + 1).copied() {
                Some(vs @ (emoji_seq::VS15 | emoji_seq::VS16)) => font
                    .lookup_variation(c, vs)
                    .filter(|&g| g != 0)
                    .unwrap_or(gid),
                _ => gid,
            };
            if gid == 0 && emoji_seq::is_invisible(c) {
                continue;
            }
            mapped.push((c, gid, selected));
        }
        let invisible: Vec<u16> = mapped
            .iter()
            .filter(|(c, ..)| emoji_seq::is_invisible(*c))
            .map(|&(_, g, _)| g)
            .collect();
        let selector = |c: char| c == emoji_seq::VS15 || c == emoji_seq::VS16;
        // How many glyphs are left other than joiners and selectors (a
        // sequence drawn as one has one, or one and an empty glyph Apple
        // Color Emoji leaves after some ligatures; a keycap's combining
        // mark has no advance, yet is a glyph), then how wide the run is
        // (Segoe UI Emoji draws a couple as three layers over each other,
        // as many glyphs as its parts but one emoji wide).
        let rank = |run: &[PositionedGlyph]| {
            let left = run
                .iter()
                .filter(|g| !invisible.contains(&g.glyph_id))
                .count();
            let width: f32 = run.iter().map(|g| g.x_advance).sum();
            (left, (width * 64.0).round() as i64)
        };
        // The forms tried: the selectors' own glyphs for their characters
        // or not, and the selectors kept or left out.
        let has_selector = mapped.iter().any(|&(c, ..)| selector(c));
        let has_variant = mapped.iter().any(|&(_, g, v)| g != v);
        let mut best: Option<Vec<PositionedGlyph>> = None;
        for use_variant in [true, false] {
            if !use_variant && !has_variant {
                continue;
            }
            for keep_selectors in [true, false] {
                if !keep_selectors && !has_selector {
                    continue;
                }
                let gids: Vec<u16> = mapped
                    .iter()
                    .filter(|&&(c, ..)| keep_selectors || !selector(c))
                    .map(|&(_, g, v)| if use_variant { v } else { g })
                    .collect();
                let run = shape_run(font, &gids, size_px, face_idx, &info, RunKind::EMOJI);
                if best.as_ref().is_none_or(|b| rank(&run) < rank(b)) {
                    best = Some(run);
                }
            }
        }
        let mut best = best.unwrap_or_default();
        best.retain(|g| !invisible.contains(&g.glyph_id));
        // Segoe can draw one emoji in several overlaid layers. Only one
        // advances. Ignoring a subdivision flag's tags also leaves one
        // advance, but the unchanged black flag gives it away.
        let joined = best.iter().filter(|g| g.x_advance > 0.0).count() == 1
            && !(seq.chars().any(emoji_seq::is_tag) && best.iter().any(|g| g.glyph_id == base));
        Some(Sequence {
            glyphs: best,
            joined,
        })
    })
    .flatten()
}

#[cfg(test)]
#[path = "shaping_tests.rs"]
mod tests;
