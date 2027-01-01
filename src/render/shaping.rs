//! Shaping with the OpenType features other toolkits turn on by default, and
//! no others.
//!
//! Early versions of `oxideav-scribe` formed ligatures from every ligature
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
//! - Myanmar, cut into syllables and reordered as HarfBuzz's Myanmar
//!   shaper reorders them ([`myanmar`]): the vowel sign E and the medial
//!   RA before the consonant, a kinzi after it, a dotted circle under a
//!   sign with no consonant.
//!
//! In the Indic scripts, Khmer, Myanmar and the Universal Shaping Engine's,
//! a syllable of more than 64 characters is shaped in pieces of 64, each
//! one a syllable, as HarfBuzz 15.2 shapes it ([`pieces`]).
//!
//! Which of those a run of these scripts goes through is the font's to
//! decide, as HarfBuzz decides it, from the script tags its `GSUB` lists
//! ([`Shaper::of`]): a font that lists an Indic script, Myanmar or a
//! script of the Universal Shaping Engine under the default script or
//! Latin (Myanmar under `mymr` too) gets HarfBuzz's default shaper, no
//! syllable reordered ([`shape_default`]); one that lists an Indic script
//! under Microsoft's `dev3`, `bng3` … the Universal Shaping Engine. The
//! Indic shaper and that engine first put a dotted circle before a vowel
//! sign that would look like another vowel with the vowel before it
//! ([`vowels`]).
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
use oxideav_scribe::{Face, FaceChain};
use oxideav_ttf::{Direction, RunGlyph, ShapeFeature, ShapeOptions, ShapedGlyph, SharedFont};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The horizontal glyph metrics the layout and renderer share. Stipple
/// positions its own glyphs. Scribe's non-exhaustive glyphs only enter
/// here when we fall back to shaping through the face chain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PositionedGlyph {
    pub(crate) glyph_id: u16,
    pub(crate) face_idx: u16,
    pub(crate) x_offset: f32,
    pub(crate) y_offset: f32,
    pub(crate) x_advance: f32,
}

fn shape_fallback(chain: &FaceChain, text: &str, size_px: f32) -> Vec<PositionedGlyph> {
    chain
        .shape(text, size_px)
        .unwrap_or_default()
        .into_iter()
        .map(|g| PositionedGlyph {
            glyph_id: g.glyph_id,
            face_idx: g.face_idx,
            x_offset: g.x_offset,
            y_offset: g.y_offset,
            x_advance: g.x_advance,
        })
        .collect()
}

#[path = "indic.rs"]
mod indic;
#[path = "joining.rs"]
mod joining;
#[path = "khmer.rs"]
mod khmer;
#[path = "marks.rs"]
mod marks;
#[path = "myanmar.rs"]
mod myanmar;
#[path = "normalize.rs"]
mod normalize;
#[path = "universal.rs"]
mod universal;
#[path = "vowels.rs"]
mod vowels;

use normalize::Shaper;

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
    /// Its layout tables without its marks' advances (see
    /// [`without_mark_advances`]), made the first time a run whose marks
    /// lose them before positioning is shaped in it: `None` where its marks
    /// have none.
    early: std::sync::OnceLock<Option<SharedFont>>,
    /// The script tags its `GSUB` lists, which decide what HarfBuzz shapes
    /// each script with in it (see [`FaceShaping::shaper`]).
    gsub_scripts: Vec<[u8; 4]>,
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
    /// The script tag HarfBuzz reads the substitutions of a run whose
    /// script goes by `tags` under (`hb_ot_layout_table_select_script`):
    /// the first of them the face's `GSUB` lists, else the default script,
    /// else Latin. `None` where it lists none of them, or has no `GSUB`.
    fn gsub_script(&self, tags: &[[u8; 4]]) -> Option<[u8; 4]> {
        const LAST: &[[u8; 4]] = &[*b"DFLT", *b"dflt", *b"latn"];
        tags.iter()
            .chain(LAST)
            .find(|tag| self.gsub_scripts.contains(tag))
            .copied()
    }

    /// The shaper HarfBuzz shapes a run of `script` with in this face, as
    /// the script tags of its `GSUB` decide ([`Shaper::of`]), `morx` aside.
    fn shaper(&self, script: Script) -> Shaper {
        Shaper::of(script, self.gsub_script(script_tags(script)))
    }

    /// `f` with `face`'s font: the kept one, which has what shaping reads
    /// and remembers what it worked out for the run before.
    fn with_font<R>(&self, face: &Face, f: impl FnOnce(&oxideav_ttf::Font<'_>) -> R) -> Option<R> {
        match &self.font {
            Some(kept) => Some(f(kept.font())),
            None => face.with_font(f).ok(),
        }
    }

    /// The font a run whose marks lose their advance before positioning is
    /// positioned with (see [`zeroes_marks_early`]): the kept one without
    /// its marks' advances, or as it is where they have none. `None` without
    /// a kept one.
    fn early_font(&self) -> Option<&oxideav_ttf::Font<'_>> {
        let kept = self.font.as_ref()?;
        let early = self.early.get_or_init(|| without_mark_advances(kept));
        Some(early.as_ref().unwrap_or(kept).font())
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
    let mut gpos = None;
    if let Some(&(_, table)) = tables.iter().find(|(tag, _)| *tag == b"GPOS") {
        let mut table = table.to_vec();
        mark_to_mark_stops_at_bases(&mut table);
        if classed {
            marks::mark_to_mark_on_marks_only(&mut table, is_mark);
        }
        gpos = Some(table);
    }
    if let (Some(table), Some(at)) = (&gpos, tables.iter().position(|(tag, _)| *tag == b"GPOS")) {
        tables[at].1 = table;
    }
    SharedFont::from_bytes(font_file(bytes.get(header..header + 4)?, &tables)?).ok()
}

/// A font file of `tables` (in tag order), its header's first four bytes
/// `kind` (the kind of font).
fn font_file(kind: &[u8], tables: &[(&[u8; 4], &[u8])]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    out.extend_from_slice(kind);
    out.extend_from_slice(&u16::try_from(tables.len()).ok()?.to_be_bytes());
    out.extend_from_slice(&[0; 6]); // binary search hints, which nothing reads
    let mut at = 12 + 16 * tables.len();
    for (tag, table) in tables {
        out.extend_from_slice(*tag);
        out.extend_from_slice(&[0; 4]); // checksum, which nothing checks
        out.extend_from_slice(&u32::try_from(at).ok()?.to_be_bytes());
        out.extend_from_slice(&u32::try_from(table.len()).ok()?.to_be_bytes());
        at += table.len().next_multiple_of(4);
    }
    for (_, table) in tables {
        out.extend_from_slice(table);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    Some(out)
}

/// `kept`, a face's [layout tables](layout_font), with no advance for its
/// marks in `hmtx` (each glyph given a metric of its own): for the shapers
/// whose marks lose their advance before positioning, which can give one
/// back (see [`zeroes_marks_early`]). `None` where no mark has an advance,
/// or the tables can't be read.
fn without_mark_advances(kept: &SharedFont) -> Option<SharedFont> {
    let font = kept.font();
    let n = font.glyph_count();
    let mark = |g: u16| font.is_mark_glyph(g) && font.glyph_advance(g) != 0;
    if !(0..n).any(mark) {
        return None;
    }
    let data = kept.data();
    let be16 = |b: &[u8], at: usize| b.get(at..at + 2).map(|w| u16::from_be_bytes([w[0], w[1]]));
    let be32 = |at: usize| {
        data.get(at..at + 4)
            .map(|w| u32::from_be_bytes([w[0], w[1], w[2], w[3]]) as usize)
    };
    let mut tables: Vec<(&[u8; 4], &[u8])> = Vec::new();
    for i in 0..usize::from(be16(data, 4)?) {
        let rec = 12 + 16 * i;
        let tag: &[u8; 4] = data.get(rec..rec + 4)?.try_into().ok()?;
        let (at, len) = (be32(rec + 8)?, be32(rec + 12)?);
        tables.push((tag, data.get(at..at.checked_add(len)?)?));
    }
    let table = |tag: &[u8; 4]| tables.iter().find(|t| t.0 == tag).map(|t| t.1);
    let (hhea, hmtx) = (table(b"hhea")?, table(b"hmtx")?);
    let metrics = usize::from(be16(hhea, 34)?).max(1);
    let mut widths = Vec::with_capacity(4 * usize::from(n));
    for g in 0..n {
        let at = usize::from(g);
        let (advance, lsb) = match at < metrics {
            true => (be16(hmtx, 4 * at), be16(hmtx, 4 * at + 2)),
            false => (
                be16(hmtx, 4 * (metrics - 1)),
                be16(hmtx, 4 * metrics + 2 * (at - metrics)),
            ),
        };
        let advance = if mark(g) { 0 } else { advance.unwrap_or(0) };
        widths.extend(advance.to_be_bytes());
        widths.extend(lsb.unwrap_or(0).to_be_bytes());
    }
    let mut header = hhea.to_vec();
    header.get_mut(34..36)?.copy_from_slice(&n.to_be_bytes());
    for (tag, table) in &mut tables {
        match *tag {
            b"hhea" => *table = &header,
            b"hmtx" => *table = &widths,
            _ => {}
        }
    }
    SharedFont::from_bytes(font_file(data.get(..4)?, &tables)?).ok()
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

/// The script tags of a `GSUB` or `GPOS` table's script list (none for a
/// table that can't be read).
fn script_list_tags(table: &[u8]) -> Vec<[u8; 4]> {
    let be16 = |at: usize| {
        table
            .get(at..at + 2)
            .map_or(0, |b| usize::from(u16::from_be_bytes([b[0], b[1]])))
    };
    let list = be16(4);
    if list == 0 {
        return Vec::new();
    }
    (0..be16(list))
        .map_while(|i| {
            let at = list + 2 + 6 * i;
            table.get(at..at + 4)?.try_into().ok()
        })
        .collect()
}

/// The OpenType tags HarfBuzz looks a script's features up by, in order
/// (`hb_ot_all_tags_from_script`): an Indic script's tag for Microsoft's
/// Universal Shaping Engine (`dev3`, `bng3` …) before its own two.
fn script_tags(script: Script) -> &'static [[u8; 4]] {
    match script {
        Script::Devanagari => const { &[*b"dev3", *b"dev2", *b"deva"] },
        Script::Bengali => const { &[*b"bng3", *b"bng2", *b"beng"] },
        Script::Gurmukhi => const { &[*b"gur3", *b"gur2", *b"guru"] },
        Script::Gujarati => const { &[*b"gjr3", *b"gjr2", *b"gujr"] },
        Script::Oriya => const { &[*b"ory3", *b"ory2", *b"orya"] },
        Script::Tamil => const { &[*b"tml3", *b"tml2", *b"taml"] },
        Script::Telugu => const { &[*b"tel3", *b"tel2", *b"telu"] },
        Script::Kannada => const { &[*b"knd3", *b"knd2", *b"knda"] },
        Script::Malayalam => const { &[*b"mlm3", *b"mlm2", *b"mlym"] },
        _ => ot_script_tags(script),
    }
}

/// What a run of one script is positioned as.
#[derive(Clone, Copy)]
struct RunKind {
    /// Its script.
    script: Script,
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
        script: Script::Latin,
        tags: &[*b"latn"],
        rtl: false,
        spacing_marks: false,
        fallback_marks: FallbackMarks::Yes,
    };

    /// An emoji sequence: no script.
    const EMOJI: RunKind = RunKind {
        script: Script::Common,
        tags: &[*b"DFLT"],
        rtl: false,
        spacing_marks: false,
        fallback_marks: FallbackMarks::Yes,
    };

    /// `piece`, a run of `script`.
    fn of(script: Script, piece: &str) -> RunKind {
        RunKind {
            script,
            tags: script_tags(script),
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
            fallback_marks: match Shaper::of(script, None) {
                Shaper::Thai | Shaper::Khmer => FallbackMarks::No,
                // Hangul's since HarfBuzz 12.2 (8.3 placed none).
                Shaper::Hangul => FallbackMarks::Yes,
                Shaper::Indic | Shaper::Myanmar | Shaper::Use => FallbackMarks::WithoutScript,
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
            // Where the font's script tags send the run through the
            // default shaper.
            FallbackMarks::WithoutScript => tables.shaper == Shaper::Default,
        }
    }
}

/// What a face's layout tables have for a run's script.
struct Tables {
    /// The script tag its substitutions go by, and the features listed
    /// there; `None` where none are.
    gsub: Option<([u8; 4], Vec<[u8; 4]>)>,
    /// The script tag its positioning goes by.
    gpos: [u8; 4],
    /// The shaper HarfBuzz shapes the run with in this face, as the script
    /// tag of its substitutions decides ([`FaceShaping::shaper`]).
    shaper: Shaper,
}

impl Tables {
    /// A font lists its features per script: the run's own (by one of its
    /// tags), else the default script's, else Latin's (what fonts made
    /// before `DFLT` list everything under). Its substitutions are those
    /// listed under the first of these its `GSUB` has, as HarfBuzz picks
    /// it ([`FaceShaping::gsub_script`]); its positioning those of the
    /// first its `GPOS` lists features under. Each table is asked on its
    /// own: a font can have a script in one and not the other.
    fn of(font: &oxideav_ttf::Font<'_>, info: &FaceShaping, kind: RunKind) -> Tables {
        const LAST: &[[u8; 4]] = &[*b"DFLT", *b"dflt", *b"latn"];
        let candidates = || kind.tags.iter().chain(LAST).copied();
        let script = info.gsub_script(kind.tags);
        let gsub = script
            .map(|tag| (tag, font.gsub_features_for_script(tag, None)))
            .filter(|(_, features)| !features.is_empty())
            .map(|(tag, features)| (tag, features.iter().map(|f| f.tag).collect()));
        Tables {
            gsub,
            shaper: Shaper::of(kind.script, script),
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

/// How positioning steps over the glyph of a default-ignorable character
/// (a joiner, a variation selector, a direction mark …) that no
/// substitution changed, as HarfBuzz steps over it
/// (`_hb_glyph_info_is_default_ignorable`, `matcher_t::may_skip`): it is
/// left out of the run the positioning lookups see, so that a mark after
/// it goes on the letter before it and the letters either side of it are
/// kerned, then put back with no advance and drawn as the font's space
/// (`hb_ot_zero_width_default_ignorables`, `hb_ot_hide_default_ignorables`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Ignorable {
    /// Not one.
    #[default]
    No,
    /// U+200D ZERO WIDTH JOINER, which the lookups of `mark` and `mkmk`
    /// see (HarfBuzz's `F_MANUAL_ZWJ` for them): a mark after it isn't put
    /// on the letter before it by those (see [`joiner_masks`]).
    Zwj,
    /// Any other, which every positioning lookup steps over.
    Other,
}

impl Ignorable {
    fn of(c: char) -> Ignorable {
        match c {
            '\u{200D}' => Ignorable::Zwj,
            c if is_ignorable(c) => Ignorable::Other,
            _ => Ignorable::No,
        }
    }
}

/// Whether the ligatures the lookup engine formed of `run` in `shaped`
/// (each glyph's cluster its place in what `run` comes from) are each of a
/// letter and the marks after it, or of marks, and it formed one. HarfBuzz
/// takes the one for a letter and the other for a mark, neither with parts
/// (`ligate_input`), so that the marks after it stack on those it stepped
/// over; `oxideav-ttf` (0.1.11) gives one that isn't a mark a part for
/// each glyph it took, and stacks no mark after it on a mark that went with
/// the letter (a Grantha vowel sign on the AU length mark of the letter
/// its vowel sign I joined). Then the last substitutions are applied in a
/// call of their own, which tells positioning nothing of the parts, as
/// HarfBuzz has none.
fn letters_and_marks_only(
    font: &oxideav_ttf::Font<'_>,
    run: &[RunGlyph],
    shaped: &[ShapedGlyph],
) -> bool {
    if shaped.len() >= run.len() {
        return false;
    }
    let end = run
        .iter()
        .map(|g| g.cluster as usize + 1)
        .max()
        .unwrap_or(0);
    let mut kept = vec![false; end];
    for g in shaped {
        if let Some(k) = kept.get_mut(g.cluster as usize) {
            *k = true;
        }
    }
    let mut taken = run.iter().filter(|g| !kept[g.cluster as usize]).peekable();
    taken.peek().is_some() && taken.all(|g| font.is_mark_glyph(g.glyph_id))
}

/// Whether HarfBuzz's shaper for a run of `kind` positioned with `tables`
/// takes its marks' advances away before positioning
/// (`HB_OT_SHAPE_ZERO_WIDTH_MARKS_BY_GDEF_EARLY`, `hb_ot_position_plan`):
/// the Universal Shaping Engine's and Myanmar's, which a lookup can then
/// give a mark an advance after. The default shaper and those of Arabic,
/// Hebrew and Thai take them after (`…_LATE`), and the Indic, Khmer and
/// Hangul shapers leave them (see [`RunKind::spacing_marks`]).
fn zeroes_marks_early(kind: RunKind, tables: &Tables) -> bool {
    kind.fallback_marks == FallbackMarks::WithoutScript && !kind.falls_back(tables)
}

/// A glyph of a [positioned](position) run: the index in what [`position`]
/// was given of the glyph it comes from, and whether it is a
/// default-ignorable character's, drawn as the font's space with no
/// advance (see [`Ignorable`]).
#[derive(Clone, Copy, Debug)]
struct Placed {
    glyph: PositionedGlyph,
    from: usize,
    hidden: bool,
}

/// The mask bits `mark` and `mkmk` act on in a run with a ZWJ (see
/// [`joiner_masks`]).
const MARK_FEATURE: u32 = 1 << 30;
const MKMK_FEATURE: u32 = 1 << 29;

/// The masks `mark` and `mkmk` act on for each glyph of `run` (logical
/// order, each glyph's id and [`Ignorable`]), the ZWJs among them left out
/// of the run positioned: HarfBuzz's lookups of those features see a ZWJ,
/// which the others step over (`F_MANUAL_ZWJ`). A glyph after a ZWJ, with
/// only marks and other ignorable glyphs between, is then put on no base
/// by `mark`, whose lookups look past marks for one and find the ZWJ
/// (unless the font calls it a mark, which they step over too:
/// `MarkBasePosFormat1::apply`); one with only what `mkmk`'s lookups step
/// over between (`mkmk_skips` says, of a mark and a glyph before it,
/// whether all of them that act on the mark do: those that look for marks
/// of a class or set alone) is stacked by `mkmk` on no mark
/// (`MarkMarkPosFormat1::apply`).
fn joiner_masks(
    font: &oxideav_ttf::Font<'_>,
    run: &[(u16, Ignorable)],
    mkmk_skips: impl Fn(u16, u16) -> bool,
) -> Vec<u32> {
    let both = MARK_FEATURE | MKMK_FEATURE;
    let mut no_base = false;
    let mut out = Vec::with_capacity(run.len());
    for (i, &(gid, kind)) in run.iter().enumerate() {
        match kind {
            Ignorable::Zwj => no_base |= !font.is_mark_glyph(gid),
            Ignorable::Other => {}
            Ignorable::No => {
                let mut bits = both;
                if no_base {
                    bits &= !MARK_FEATURE;
                }
                // The glyph a mark-to-mark lookup stacks this one on.
                let under = run[..i].iter().rev().find_map(|&(g, k)| match k {
                    Ignorable::Zwj => Some(true),
                    Ignorable::Other => None,
                    Ignorable::No if font.is_mark_glyph(g) && mkmk_skips(gid, g) => None,
                    Ignorable::No => Some(false),
                });
                if under == Some(true) {
                    bits &= !MKMK_FEATURE;
                }
                no_base &= font.is_mark_glyph(gid);
                out.push(bits);
                continue;
            }
        }
        out.push(both);
    }
    out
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
/// `ignorable` (one per glyph, or empty for none) says which glyphs are
/// default-ignorable characters' that no substitution before changed:
/// those the last substitutions leave as they are are kept out of the
/// positioning lookups' run (see [`Ignorable`]). The last substitutions
/// then see them in a call of their own (a ZWNJ keeps two letters from
/// forming a ligature), and again without them in the call that positions
/// where that forms the same glyphs.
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
    ignorable: &[Ignorable],
) -> Vec<Placed> {
    let gpos_kern = || {
        font.gpos_features_for_script(tables.gpos, None)
            .iter()
            .any(|f| f.tag == *b"kern")
    };
    let zero_marks = !kind.spacing_marks && info.marks.zeroes_marks(gpos_kern);
    // Marks whose advance goes before positioning, which can give one back,
    // are positioned in a copy of the font where they have none.
    let early = zero_marks && info.marks.gpos && zeroes_marks_early(kind, tables);
    let run = Run {
        glyphs,
        last,
        tables,
        kind,
        scale,
        face_idx,
        info,
        ignorable,
        zero_marks,
    };
    match early.then(|| info.early_font()).flatten() {
        Some(early) => position_in(early, &run, false),
        None => position_in(font, &run, zero_marks),
    }
}

/// What [`position`] positions, and whether its marks lose their advance.
struct Run<'a> {
    glyphs: &'a [(u16, u32)],
    last: &'a [([u8; 4], u32)],
    tables: &'a Tables,
    kind: RunKind,
    scale: f32,
    face_idx: u16,
    info: &'a FaceShaping,
    ignorable: &'a [Ignorable],
    zero_marks: bool,
}

/// [`position`] in `font`, the lookup engine giving every mark no advance
/// before positioning and keeping it so (`zero_advances`) or not.
fn position_in(font: &oxideav_ttf::Font<'_>, run: &Run<'_>, zero_advances: bool) -> Vec<Placed> {
    let Run {
        glyphs,
        last,
        tables,
        kind,
        scale,
        face_idx,
        info,
        ignorable,
        zero_marks,
    } = *run;
    // A glyph `morx` deleted (a ligature's other parts) is none to the
    // lookup engine; `kerx` and Apple's `kern` see where it was.
    let deleted: Vec<u32> = (0..glyphs.len() as u32)
        .filter(|&i| glyphs[i as usize].0 == super::morx::DELETED)
        .collect();
    let run: Vec<RunGlyph> = glyphs
        .iter()
        .enumerate()
        .filter(|(_, g)| g.0 != super::morx::DELETED)
        .map(|(i, &(gid, mask))| RunGlyph::new(gid, i as u32).with_mask(mask))
        .collect();
    let plan = &info.marks;
    let mut options = ShapeOptions::new(tables.gpos).with_zero_mark_advances(zero_advances);
    if kind.rtl {
        options = options.with_direction(Direction::RightToLeft);
    }
    // The script the last substitutions go by, where the font lists any.
    let gsub = match &tables.gsub {
        Some((script, listed)) if last.iter().any(|(f, _)| listed.contains(f)) => Some(*script),
        _ => None,
    };
    let with_last = |options: ShapeOptions| {
        last.iter().fold(options, |options, &(tag, mask)| {
            options.with_shape_feature(ShapeFeature::new(tag).with_mask(mask))
        })
    };
    let kerx = info
        .kerx
        .as_ref()
        .filter(|kerx| kerx.applies(font, tables.gpos));
    // The positioning features, `mark` and `mkmk` where a ZWJ is left out
    // of the run on the glyphs it lets them act on (see [`joiner_masks`]).
    let positioning = |mut options: ShapeOptions, zwj: bool| {
        for &feature in POSITION_FEATURES {
            if kerx.is_some_and(|kerx| !kerx.keeps(feature)) {
                continue;
            }
            options = match &feature {
                b"mark" if zwj => options.with_masked_feature(feature, MARK_FEATURE),
                b"mkmk" if zwj => options.with_masked_feature(feature, MKMK_FEATURE),
                _ => options.with_feature(feature),
            };
        }
        options
    };
    // Each glyph of the run positioned that positioning steps over, if any.
    let mut hidden: Vec<bool> = Vec::new();
    let substituted = |run: &[RunGlyph], script: [u8; 4]| -> Vec<RunGlyph> {
        font.shape_glyphs(run, &with_last(ShapeOptions::new(script)))
            .iter()
            .map(|g| RunGlyph::new(g.glyph_id, g.cluster))
            .collect()
    };
    let mut shaped = if ignorable.iter().all(|&k| k == Ignorable::No) {
        let options = positioning(options, false);
        match gsub {
            Some(script) if script == tables.gpos => {
                let shaped = font.shape_glyphs(&run, &with_last(options.clone()));
                match letters_and_marks_only(font, &run, &shaped) {
                    true => font.shape_glyphs(&substituted(&run, script), &options),
                    false => shaped,
                }
            }
            Some(script) => font.shape_glyphs(&substituted(&run, script), &options),
            None => font.shape_glyphs(&run, &options),
        }
    } else {
        // The last substitutions see every glyph.
        let after: Vec<RunGlyph> = match gsub {
            Some(script) => substituted(&run, script),
            None => run.clone(),
        };
        let kinds: Vec<Ignorable> = after
            .iter()
            .map(|g| {
                let at = g.cluster as usize;
                match ignorable.get(at) {
                    Some(&k) if glyphs[at].0 == g.glyph_id => k,
                    _ => Ignorable::No,
                }
            })
            .collect();
        let zwj = kinds.contains(&Ignorable::Zwj);
        let options = positioning(options, zwj);
        let masks = match zwj {
            true => {
                // What each `mkmk` lookup steps over looking for the mark to
                // stack one on: marks of another class or set.
                let filters: Vec<(u16, u16, Option<u16>)> = font
                    .gpos_features_for_script(tables.gpos, None)
                    .iter()
                    .filter(|f| f.tag == *b"mkmk")
                    .flat_map(|f| f.lookup_indices.iter())
                    .map(|&i| {
                        let set = font.gpos_lookup_mark_filtering_set(i);
                        (i, font.gpos_lookup_flags(i) & 0xFF10, set)
                    })
                    .collect();
                let skips = |mark, gid| {
                    filters
                        .iter()
                        .filter(|&&(i, ..)| font.gpos_lookup_covers(i, mark))
                        .all(|&(_, flags, set)| font.lookup_skips_glyph(flags, set, gid))
                };
                let run: Vec<(u16, Ignorable)> = after
                    .iter()
                    .zip(&kinds)
                    .map(|(g, &k)| (g.glyph_id, k))
                    .collect();
                joiner_masks(font, &run, skips)
            }
            false => Vec::new(),
        };
        let mask_of = |i: usize| masks.get(i).copied().unwrap_or(0);
        let mut visible: Vec<RunGlyph> = Vec::with_capacity(after.len());
        // The clusters left out, and each glyph's masks of `mark` and
        // `mkmk` by its cluster, for the glyphs before the substitutions.
        let mut left_out: Vec<u32> = Vec::new();
        let mut bits: Vec<(u32, u32)> = Vec::new();
        for (i, g) in after.iter().enumerate() {
            if kinds[i] == Ignorable::No {
                let mask = glyphs[g.cluster as usize].1;
                visible.push(RunGlyph::new(g.glyph_id, g.cluster).with_mask(mask | mask_of(i)));
                if zwj {
                    bits.push((g.cluster, mask_of(i)));
                }
            } else {
                left_out.push(g.cluster);
            }
        }
        hidden = kinds.iter().map(|&k| k != Ignorable::No).collect();
        let shaped = match gsub {
            Some(script) if script == tables.gpos && left_out.is_empty() => {
                font.shape_glyphs(&run, &with_last(options.clone()))
            }
            Some(script) if script == tables.gpos => {
                // In the call that positions, where they form without the
                // ignorable glyphs what they formed with them.
                // A glyph the substitutions take apart has the bits any of
                // its parts has.
                let both = MARK_FEATURE | MKMK_FEATURE;
                let without: Vec<RunGlyph> = run
                    .iter()
                    .filter(|g| !left_out.contains(&g.cluster))
                    .map(|g| {
                        let mut of = bits.iter().filter(|b| b.0 == g.cluster).peekable();
                        let bits = match (zwj, of.peek()) {
                            (false, _) => 0,
                            (true, None) => both,
                            (true, Some(_)) => of.fold(0, |all, b| all | b.1),
                        };
                        g.with_mask(g.mask | bits)
                    })
                    .collect();
                let one = font.shape_glyphs(&without, &with_last(options.clone()));
                let logical = |i: usize| if kind.rtl { one.len() - 1 - i } else { i };
                let same = one.len() == visible.len()
                    && visible.iter().enumerate().all(|(i, v)| {
                        let g = &one[logical(i)];
                        (g.glyph_id, g.cluster) == (v.glyph_id, v.cluster)
                    })
                    && !letters_and_marks_only(font, &without, &one);
                match same {
                    true => one,
                    false => font.shape_glyphs(&visible, &options),
                }
            }
            _ => font.shape_glyphs(&visible, &options),
        };
        if left_out.is_empty() {
            hidden.clear();
            shaped
        } else {
            // Back in their places, after the others are positioned (see
            // below), with no advance.
            let template = shaped.first().copied();
            let mut shaped = shaped.into_iter();
            let mut logical: Vec<ShapedGlyph> = Vec::with_capacity(after.len());
            if kind.rtl {
                shaped = shaped.rev().collect::<Vec<_>>().into_iter();
            }
            let mut put_back = Vec::new();
            for (g, &skip) in after.iter().zip(&hidden) {
                if skip {
                    put_back.push(*g);
                    if let Some(mut t) = template {
                        (t.glyph_id, t.cluster) = (g.glyph_id, g.cluster);
                        (t.x_offset, t.y_offset, t.x_advance, t.y_advance) = (0, 0, 0, 0);
                        logical.push(t);
                    }
                } else {
                    logical.extend(shaped.next());
                }
            }
            if template.is_none() {
                // Nothing but ignorable glyphs.
                return hidden_only(font, &put_back, face_idx);
            }
            if kind.rtl {
                logical.reverse();
                hidden.reverse();
            }
            logical
        }
    };
    let hidden_at = |i: usize| hidden.get(i).copied().unwrap_or(false);
    let px = |units: i32| units as f32 * scale;
    if plan.places_no_marks() {
        // As HarfBuzz in a font with no `GPOS`: a mark that lost its
        // advance moves back by it, in left-to-right text (not with
        // `morx`, which Apple Color Emoji's sequences rely on); then the
        // marks are placed by fallback, before `kerx` and Apple's `kern`
        // put their kerning on the advance before the next letter.
        let adjust = !kind.rtl && !plan.morx;
        if zero_marks && adjust {
            for (i, g) in shaped.iter_mut().enumerate() {
                if !hidden_at(i) && font.is_mark_glyph(g.glyph_id) {
                    g.x_offset -= i32::from(font.glyph_advance(g.glyph_id));
                }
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
            // Its ligatures' parts, but in a font with `morx`, which
            // HarfBuzz shapes with it, giving its ligatures none.
            let input = if plan.morx { &[][..] } else { glyphs };
            fallback.position(font, &mut shaped, input, &hidden, adjust);
        }
    }
    if let Some(kerx) = kerx {
        kerx.kern(
            font,
            &mut shaped,
            kind.rtl,
            !plan.synthesized,
            &deleted,
            &hidden,
        );
        for (i, g) in shaped.iter_mut().enumerate() {
            if hidden_at(i) {
                (g.x_advance, g.x_offset) = (0, 0);
            }
        }
    }
    // A font without a space keeps the glyph (HarfBuzz leaves it out),
    // with no advance: a glyph per character, which the caret steps over.
    let space = match hidden.is_empty() {
        true => None,
        false => font.glyph_index(' ').filter(|&g| g != 0),
    };
    let mut out: Vec<Placed> = shaped
        .iter()
        .enumerate()
        .map(|(i, g)| Placed {
            glyph: PositionedGlyph {
                glyph_id: match hidden_at(i) {
                    true => space.unwrap_or(g.glyph_id),
                    false => g.glyph_id,
                },
                x_offset: px(g.x_offset),
                // Font units go up, pixels down.
                y_offset: 0.0 - px(g.y_offset),
                x_advance: px(g.x_advance),
                face_idx,
            },
            from: g.cluster as usize,
            hidden: hidden_at(i),
        })
        .collect();
    if kind.rtl {
        // The engine hands a right-to-left run back in drawing order.
        out.reverse();
    }
    out
}

/// A run of ignorable glyphs alone (`put_back`, each its glyph and where
/// it comes from), drawn as `font`'s space with no advance (as themselves
/// in a font without a space, see [`position`]).
fn hidden_only(font: &oxideav_ttf::Font<'_>, put_back: &[RunGlyph], face_idx: u16) -> Vec<Placed> {
    let space = font.glyph_index(' ').filter(|&g| g != 0);
    put_back
        .iter()
        .map(|g| Placed {
            glyph: PositionedGlyph {
                glyph_id: space.unwrap_or(g.glyph_id),
                x_offset: 0.0,
                y_offset: 0.0,
                x_advance: 0.0,
                face_idx,
            },
            from: g.cluster as usize,
            hidden: true,
        })
        .collect()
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
/// A default-ignorable character's glyph is not: HarfBuzz takes its
/// advance away after tracking.
fn track(run: &mut [Placed], continues: impl Fn(usize) -> bool, tracking: f32, rtl: bool) {
    if tracking == 0.0 {
        return;
    }
    for (i, placed) in run.iter_mut().enumerate() {
        let glyph = &mut placed.glyph;
        let attached = glyph.x_advance == 0.0 && (glyph.x_offset != 0.0 || glyph.y_offset != 0.0);
        if i > 0 && !rtl && attached {
            glyph.x_offset -= tracking;
        }
        if (i == 0 || !continues(placed.from)) && !placed.hidden {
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
                early: Default::default(),
                gsub_scripts: table(b"GSUB").map(script_list_tags).unwrap_or_default(),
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

/// `text` (no emoji sequence in it, or none a color face has) shaped
/// through `chain` ([`shape_plain`]), the text between its soft hyphens
/// (U+00AD) apart, each of those the first face's space with no advance:
/// the layout draws the hyphen of a line that breaks at one itself (see
/// [`linebreak`](super::linebreak)), after the letters and not kerned with
/// them, and measures the letters before it as they are drawn here.
/// HarfBuzz kerns the letters either side of a soft hyphen.
fn shape_text(chain: &FaceChain, text: &str, size_px: f32) -> Vec<PositionedGlyph> {
    const SOFT_HYPHEN: char = '\u{AD}';
    if !text.contains(SOFT_HYPHEN) {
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
    for (i, piece) in text.split(SOFT_HYPHEN).enumerate() {
        if i > 0 {
            out.extend(blank);
        }
        if !piece.is_empty() {
            out.append(&mut shape_plain(chain, piece, size_px));
        }
    }
    out
}

/// `text`, without a soft hyphen, shaped through `chain`: cut into runs of
/// one script, since a font lists its features per script (punctuation,
/// digits and spaces go with the letters before them), each run mapped to
/// glyphs through the chain. Kerning stops at a run's end, as it does at
/// a change of font.
///
/// The characters that only say where a line may break (U+200B ZERO WIDTH
/// SPACE) or may not (U+2060 WORD JOINER, U+FEFF ZERO WIDTH NO-BREAK
/// SPACE) are default-ignorable: each is drawn as the font's space with no
/// advance, whatever the font has for it (often nothing, the missing-glyph
/// box an em wide), and positioning steps over it (see [`Ignorable`]).
fn shape_plain(chain: &FaceChain, text: &str, size_px: f32) -> Vec<PositionedGlyph> {
    // Latin and what has no script: one run, mapped without the chain.
    if let Some(mut mapped) = simple_mapping(chain, text) {
        // The only default-ignorable character it maps alone.
        let tags = match text.contains('\u{200B}') {
            true => ignorable_tags(&mut Faces::new(chain), text, &mut mapped, Vec::new()),
            false => Vec::new(),
        };
        return shape_mapped_tagged(chain, &mapped, &tags, RunKind::LATIN, size_px)
            .unwrap_or_else(|| shape_fallback(chain, text, size_px));
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::with_capacity(chars.len());
    let mut faces = Faces::new(chain);
    let mut at = 0;
    for run in script_runs(&chars) {
        let len: usize = chars[run.start..run.end].iter().map(|c| c.len_utf8()).sum();
        let piece = &text[at..at + len];
        at += len;
        if has_shaper(run.script) {
            // Each stretch with the shaper its faces send it to.
            let run_chars = &chars[run.start..run.end];
            let mut before = run.start.checked_sub(1).map(|at| chars[at]);
            let mut start = 0;
            for (end, shaper) in shapers(&mut faces, run_chars, run.script) {
                let part = &run_chars[start..end];
                let args = (run.script, shaper, before, size_px);
                out.append(&mut shape_complex(chain, &mut faces, part, args));
                before = part.last().copied();
                start = end;
            }
            continue;
        }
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
        if joining::joins(run.script)
            && let Some(mut run) = shape_joining(chain, piece, run.script, size_px)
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
        let mut mapped: Vec<(u16, u16)> = glyphs.iter().map(|g| (g.face_idx, g.glyph_id)).collect();
        let mut tags = continuation_tags(chain, piece, &mapped);
        if piece.contains(is_ignorable) {
            tags = ignorable_tags(&mut faces, piece, &mut mapped, tags);
        }
        match shape_mapped_tagged(
            chain,
            &mapped,
            &tags,
            RunKind::of(run.script, piece),
            size_px,
        ) {
            Some(mut run) => out.append(&mut run),
            None => out.append(&mut shape_fallback(chain, piece, size_px)),
        }
    }
    out
}

/// Whether `script` is shaped in syllables by a shaper of its own: the
/// Indic scripts, Khmer, Myanmar and the scripts of the Universal Shaping
/// Engine. Which of HarfBuzz's shapers a run of one goes through, each
/// font decides ([`Faces::shaper`]).
fn has_shaper(script: Script) -> bool {
    indic::shapes(script)
        || matches!(script, Script::Khmer | Script::Myanmar)
        || universal::shapes(script)
}

/// The stretches of `chars`, a run of `script` (one that [has a
/// shaper](has_shaper)), each with the shaper HarfBuzz would shape it with
/// in the faces that draw it ([`Faces::shaper`]): each stretch's end and
/// shaper. A stretch begins at a letter of the script whose face (the
/// first that has it) has another shaper than the one before; what goes
/// with a letter (a mark, a space, a digit) stays in its stretch, and so
/// does a letter no face has. One stretch where no face has any of its
/// letters (marks alone, say), of the shaper of the face of the first
/// character a face has, else of the first face.
fn shapers(faces: &mut Faces<'_>, chars: &[char], script: Script) -> Vec<(usize, Shaper)> {
    let mut out: Vec<(usize, Shaper)> = Vec::new();
    let mut last: Option<(u16, Shaper)> = None;
    for (i, &c) in chars.iter().enumerate() {
        if !intl::unicode::general_category(c).is_letter() {
            continue;
        }
        let Some((idx, _)) = faces.first_with(c) else {
            continue;
        };
        let shaper = match last {
            Some((face, shaper)) if face == idx => shaper,
            _ => faces.shaper(idx, script),
        };
        last = Some((idx, shaper));
        match out.last_mut() {
            Some((_, current)) if *current == shaper => {}
            Some((end, _)) => {
                *end = i;
                out.push((chars.len(), shaper));
            }
            None => out.push((chars.len(), shaper)),
        }
    }
    if out.is_empty() {
        let idx = chars.iter().find_map(|&c| faces.first_with(c));
        let shaper = faces.shaper(idx.map_or(0, |(idx, _)| idx), script);
        out.push((chars.len(), shaper));
    }
    out
}

/// A stretch of a run (see [`shapers`]), `chars`, shaped as HarfBuzz's
/// `shaper` shapes it (`args`: the run's script, the shaper, the character
/// before the stretch, if any, and the text size): its vowels
/// [constrained](vowels) where the shaper does it (the Indic shaper's
/// and the Universal Shaping Engine's), then normalized for its fonts
/// ([`normalize`]), then, but where faces shaped with `morx` draw it
/// ([`shape_aat`]), each syllable put in order ([`myanmar::shape_run`],
/// [`universal::shape`], [`shape_indic`]), or, for the default shaper,
/// not ([`shape_default`]).
fn shape_complex(
    chain: &FaceChain,
    faces: &mut Faces<'_>,
    chars: &[char],
    (script, shaper, before, size_px): (Script, Shaper, Option<char>, f32),
) -> Vec<PositionedGlyph> {
    let mut chars = chars.to_vec();
    if matches!(shaper, Shaper::Indic | Shaper::Use) {
        vowels::constrain(&mut chars, script);
    }
    if let Some(normalized) = normalize::normalize(&chars, script, faces) {
        chars = normalized;
    }
    let piece: String = chars.into_iter().collect();
    if let Some(run) = shape_aat(chain, faces, &piece, script, size_px) {
        return run;
    }
    let run = match shaper {
        Shaper::Myanmar => myanmar::shape_run(chain, &piece, size_px),
        Shaper::Use => universal::shape(chain, &piece, script, size_px),
        Shaper::Indic | Shaper::Khmer => shape_indic(chain, &piece, script, size_px, before),
        _ => shape_default(chain, &piece, script, size_px),
    };
    run.unwrap_or_else(|| shape_fallback(chain, &piece, size_px))
}

/// The substitution features of HarfBuzz's default shaper, applied
/// together with the positioning (see [`position`]).
const DEFAULT_FEATURES: &[([u8; 4], u32)] = &[
    (*b"ccmp", 0),
    (*b"locl", 0),
    (*b"rlig", 0),
    (*b"calt", 0),
    (*b"clig", 0),
    (*b"liga", 0),
    (*b"rclt", 0),
];

/// A run of a script with a shaper of its own that HarfBuzz shapes with
/// its default shaper in the faces that draw it (see [`Shaper::of`]): an
/// Indic script, Myanmar or a script of the Universal Shaping Engine in a
/// font that lists it under the default script or Latin, Myanmar in one
/// that lists it under `mymr`, any of them in a font shaped with `morx`.
/// Its characters mapped to glyphs as they come ([`map_chars`]), with no
/// syllable put in order nor dotted circle put in, and given the default
/// shaper's features alone ([`DEFAULT_FEATURES`]), those of a face with
/// `morx` its `morx`. `None` if a face can't be read.
fn shape_default(
    chain: &FaceChain,
    piece: &str,
    script: Script,
    size_px: f32,
) -> Option<Vec<PositionedGlyph>> {
    let chars: Vec<char> = piece.chars().collect();
    let mut faces = Faces::new(chain);
    let mapped = map_chars(&mut faces, &chars);
    let kind = RunKind::of(script, piece);
    let mut out = Vec::with_capacity(chars.len());
    let mut start = 0;
    while start < mapped.len() {
        let face_idx = mapped[start].0;
        let end = mapped[start..]
            .iter()
            .position(|g| g.0 != face_idx)
            .map_or(mapped.len(), |n| start + n);
        let info = faces.info(face_idx);
        let run = info.with_font(chain.face(face_idx), |font| {
            if info.morx.is_some() {
                // Through the font's `morx`, as `shape_aat` shapes it.
                let gids: Vec<u16> = mapped[start..end].iter().map(|g| g.1).collect();
                let tags = ignorable_tags_of(&chars[start..end]);
                return shape_syllables(font, &gids, &tags, size_px, face_idx, &info, kind);
            }
            let tables = Tables::of(font, &info, kind);
            let glyphs: Vec<Glyph> = (start..end)
                .map(|i| Glyph {
                    gid: mapped[i].1,
                    from: i as u32,
                    ..Glyph::default()
                })
                .collect();
            // The default shaper takes away a mark's advance (an Indic
            // script's spacing vowel signs' too, which its own shaper keeps).
            let kind = RunKind {
                spacing_marks: false,
                ..kind
            };
            let last = DEFAULT_FEATURES;
            finish(
                font, &glyphs, last, &tables, &chars, &mapped, kind, size_px, face_idx, &info,
            )
        })?;
        out.extend(run);
        start = end;
    }
    Some(out)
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

/// `tags` (see [`continuation_tags`], empty for none) with the
/// [tags](ignorable_tag) of the glyphs of `piece`'s default-ignorable
/// characters, the chain having mapped `piece` to `mapped` a glyph for each
/// character; each such glyph from the face of the glyph before it (that
/// face's glyph for it, or none), so that positioning steps over it rather
/// than ending at it, as HarfBuzz positions it with the run's font. The
/// tags unchanged where the glyphs aren't one per character.
fn ignorable_tags(
    faces: &mut Faces<'_>,
    piece: &str,
    mapped: &mut [(u16, u16)],
    mut tags: Vec<u32>,
) -> Vec<u32> {
    if piece.chars().count() != mapped.len() {
        return tags;
    }
    if tags.is_empty() {
        tags = vec![0; mapped.len()];
    }
    for (i, c) in piece.chars().enumerate() {
        let tag = ignorable_tag(c);
        if tag == 0 {
            continue;
        }
        tags[i] |= tag;
        if let Some(&(face, _)) = i.checked_sub(1).and_then(|at| mapped.get(at))
            && mapped[i].0 != face
        {
            mapped[i] = (face, faces.glyph(face, c).unwrap_or(0));
        }
    }
    tags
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
            let tags = ignorable_tags_of(&chars[start..end]);
            shape_syllables(font, &gids, &tags, size_px, face_idx, &info, kind)
        })?;
        out.extend(run);
    }
    Some(out)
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

/// A run of one script, given as each glyph's face and id, with each
/// glyph's tag (its syllable, whether it continues a grapheme, whether it
/// is a default-ignorable character's: see [`shape_syllables`], empty for
/// none): every stretch one face draws is shaped in that face. `None` if
/// a face can't be read.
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

/// A glyph's tags (see [`shape_syllables`]) when it is a default-ignorable
/// character's ([`Ignorable::Other`]), or a ZWJ's ([`Ignorable::Zwj`]).
const IGNORABLE: u32 = 1 << 30;
const ZWJ: u32 = 1 << 29;

/// The [tags](shape_syllables) of a glyph of `c` that say what it is to
/// positioning: [`IGNORABLE`] or [`ZWJ`] for a default-ignorable character.
fn ignorable_tag(c: char) -> u32 {
    match Ignorable::of(c) {
        Ignorable::No => 0,
        Ignorable::Zwj => ZWJ,
        Ignorable::Other => IGNORABLE,
    }
}

/// The [tags](ignorable_tag) of a glyph for each of `chars`, for
/// [`shape_syllables`]: empty where none is a default-ignorable character.
fn ignorable_tags_of(chars: &[char]) -> Vec<u32> {
    match chars.iter().any(|&c| is_ignorable(c)) {
        true => chars.iter().map(|&c| ignorable_tag(c)).collect(),
        false => Vec::new(),
    }
}

/// [`shape_run`] with each glyph's tag (`tags`, one per glyph, or empty for
/// none): its syllable, in the low bits, [`CONTINUES`] for a glyph that
/// continues the grapheme of the one before, and [`IGNORABLE`] or [`ZWJ`]
/// for a default-ignorable character's. The ligatures of the positional
/// features are formed within a syllable, as HarfBuzz forms them; the
/// font's [tracking](Tracking) widens a grapheme's first glyph. A glyph
/// keeps the tag of the one it comes from through the substitutions (a
/// ligature, its first part's), but a default-ignorable character's glyph
/// a lookup changes is no longer one.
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
    let tables = Tables::of(font, info, kind);
    let tracking = info.tracking_at(size_px);
    if let Some(morx) = &info.morx {
        let shaped = super::morx::apply(morx, font.glyph_count(), gids, kind.rtl);
        let ignorable = morx_ignorables(gids, tags, &shaped);
        let shaped: Vec<(u16, u32)> = shaped.into_iter().map(|gid| (gid, 0)).collect();
        let mut run = position(
            font,
            &shaped,
            &[],
            &tables,
            kind,
            scale,
            face_idx,
            info,
            &ignorable,
        );
        track(&mut run, |_| false, tracking * scale, kind.rtl);
        return run.into_iter().map(|placed| placed.glyph).collect();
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
                    .map(|(gid, from)| {
                        let tag = tags.get(from).copied().unwrap_or(0);
                        match glyphs.get(from) == Some(&gid) {
                            true => (gid, tag),
                            false => (gid, tag & !(IGNORABLE | ZWJ)),
                        }
                    })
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
        tags.get(at..at + count).is_none_or(|of| {
            of.iter()
                .all(|&s| (s ^ of[0]) & !(CONTINUES | IGNORABLE | ZWJ) == 0)
        })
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
                kept.extend(tags.get(i).map(|t| t & !(IGNORABLE | ZWJ)));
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
    let ignorable: Vec<Ignorable> = match tags.iter().any(|&t| t & (IGNORABLE | ZWJ) != 0) {
        true => tags
            .iter()
            .map(|&t| match t & (IGNORABLE | ZWJ) {
                0 => Ignorable::No,
                ZWJ => Ignorable::Zwj,
                _ => Ignorable::Other,
            })
            .collect(),
        false => Vec::new(),
    };
    let mut run = position(
        font, &shaped, LAST, &tables, kind, scale, face_idx, info, &ignorable,
    );
    let continues = |from: usize| tags.get(from).is_some_and(|&t| t & CONTINUES != 0);
    track(&mut run, continues, tracking * scale, kind.rtl);
    run.into_iter().map(|placed| placed.glyph).collect()
}

/// Which of the glyphs `morx` gave for `gids` (tagged `tags`, see
/// [`shape_syllables`]) are default-ignorable characters' (see
/// [`Ignorable`]), `morx` keeping no track of what a glyph comes from:
/// every glyph such a character of the run is mapped to (the missing glyph
/// where every character the font has none for is one). HarfBuzz keeps a
/// glyph `morx` changed one too. Empty for none.
fn morx_ignorables(gids: &[u16], tags: &[u32], shaped: &[u16]) -> Vec<Ignorable> {
    if !tags.iter().any(|&t| t & (IGNORABLE | ZWJ) != 0) {
        return Vec::new();
    }
    let kind = |t: u32| match t & (IGNORABLE | ZWJ) {
        0 => Ignorable::No,
        ZWJ => Ignorable::Zwj,
        _ => Ignorable::Other,
    };
    let missing = gids
        .iter()
        .zip(tags)
        .all(|(&gid, &t)| gid != 0 || kind(t) != Ignorable::No);
    shaped
        .iter()
        .map(|&g| {
            gids.iter()
                .zip(tags)
                .find(|&(&gid, &t)| gid == g && kind(t) != Ignorable::No && (g != 0 || missing))
                .map_or(Ignorable::No, |(_, &t)| kind(t))
        })
        .collect()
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
    /// Its syllable (the Indic scripts, Khmer, Myanmar, the Universal
    /// Shaping Engine's): the index of the syllable's first character,
    /// shifted 8 bits, then HarfBuzz's number for it (`syllable()`: a
    /// serial number, shifted 4 bits, and the syllable's kind; see
    /// [`pieces`]). A syllable HarfBuzz cuts is that many syllables here.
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

/// The most glyphs HarfBuzz takes for one syllable
/// (`HB_MAX_SYLLABLE_LENGTH`). Since 14.3 it walks a longer one (to
/// reorder it, to mask its glyphs) a piece of so many glyphs at a time
/// ([`for_each_syllable`]), which bounds the time the reordering takes
/// (its sorts and moves take the square of a syllable's length); since
/// 15.2 it also cuts it into syllables of so many to begin with
/// ([`pieces`]), so that its dotted circles and the features it applies
/// per syllable see those pieces. 8.3 does neither.
const MAX_SYLLABLE: usize = 64;

/// The syllables HarfBuzz 15.2 shapes the text in, from those of its
/// syllable machine (`cuts`: each one's end and kind): each one's end and
/// HarfBuzz's number for it (`syllable()`), a serial number from 1 to 15
/// and round again, shifted 4 bits, and its kind. One of more than
/// [`MAX_SYLLABLE`] characters is cut into pieces of so many and one of
/// the rest, each a syllable of the same kind (`hb_syllabic_record_cut`):
/// all but the last numbered in turn with the two lowest numbers that are
/// neither its own, which the last piece keeps, nor the syllable's before.
/// With `lead`, the first of `cuts` is what comes before the first
/// syllable (the joiners the Universal Shaping Engine's machine doesn't
/// read), which has no number.
fn pieces(cuts: &[(usize, u32)], lead: bool) -> Vec<(usize, u32)> {
    let mut out = Vec::with_capacity(cuts.len());
    let (mut start, mut before, mut n) = (0, 0, 0);
    for (i, &(end, kind)) in cuts.iter().enumerate() {
        if lead && i == 0 {
            out.push((end, kind));
            start = end;
            continue;
        }
        let serial = n % 15 + 1;
        n += 1;
        if end - start > MAX_SYLLABLE {
            let serials = cut_serials(before, serial);
            let mut at = start;
            let mut j = 0;
            while end - at > MAX_SYLLABLE {
                at += MAX_SYLLABLE;
                out.push((at, serials[j] << 4 | kind));
                j ^= 1;
            }
        }
        out.push((end, serial << 4 | kind));
        (start, before) = (end, serial);
    }
    out
}

/// The two serial numbers HarfBuzz gives in turn to the pieces of a cut
/// syllable but its last: the lowest that are neither `before`, the
/// syllable's before, nor `own`, the syllable's, which its last piece keeps.
fn cut_serials(before: u32, own: u32) -> [u32; 2] {
    let mut serials = [0; 2];
    let mut serial = 1;
    for s in &mut serials {
        while serial == before || serial == own {
            serial += 1;
        }
        *s = serial;
        serial += 1;
    }
    serials
}

/// `glyphs`' syllables cut again where [`for_each_syllable`] would cut one
/// longer than [`MAX_SYLLABLE`] glyphs (a dotted circle put in, a glyph a
/// lookup split), as [`pieces`] cuts the characters, so that the
/// features applied per syllable after see those pieces
/// (`hb_syllabic_record_cut`, HarfBuzz's Indic shaper before its initial
/// reordering).
fn cut_syllables(glyphs: &mut [Glyph]) {
    let mut start = 0;
    while start < glyphs.len() {
        let syllable = glyphs[start].syllable;
        let end = glyphs[start..]
            .iter()
            .position(|g| g.syllable != syllable)
            .map_or(glyphs.len(), |n| start + n);
        if end - start > MAX_SYLLABLE {
            let before = start
                .checked_sub(1)
                .map_or(0, |i| glyphs[i].syllable >> 4 & 0xF);
            let serials = cut_serials(before, syllable >> 4 & 0xF);
            let mut at = start;
            let mut j = 0;
            while end - at > MAX_SYLLABLE {
                for g in &mut glyphs[at..at + MAX_SYLLABLE] {
                    g.syllable = syllable & !0xF0 | serials[j] << 4;
                }
                at += MAX_SYLLABLE;
                j ^= 1;
            }
        }
        start = end;
    }
}

/// `f` on the glyphs of each syllable of `glyphs` in turn (those of one
/// syllable follow each other), at most [`MAX_SYLLABLE`] of them at a
/// time, as HarfBuzz walks the syllables (`foreach_syllable`): a syllable
/// that grew longer since it was cut (see [`pieces`]) is taken in pieces
/// of so many.
fn for_each_syllable(glyphs: &mut [Glyph], f: impl FnMut(&mut [Glyph])) {
    for_each_syllable_of(glyphs, |g| g.syllable, f);
}

/// [`for_each_syllable`] over `items`, `syllable` giving an item's.
fn for_each_syllable_of<T>(
    items: &mut [T],
    syllable: impl Fn(&T) -> u32,
    mut f: impl FnMut(&mut [T]),
) {
    let mut start = 0;
    while start < items.len() {
        let of = syllable(&items[start]);
        let limit = items.len().min(start + MAX_SYLLABLE);
        let end = items[start..limit]
            .iter()
            .position(|item| syllable(item) != of)
            .map_or(limit, |n| start + n);
        f(&mut items[start..end]);
        start = end;
    }
}

/// Whether HarfBuzz puts a dotted circle at the start of the syllable
/// `syllable` (see [`Glyph::syllable`]), of the kind `broken` has no base,
/// the syllable it last put one in being `last` (0 for none)
/// (`hb_syllabic_insert_dotted_circles`). It tells syllables apart by
/// their number only, so a syllable with no base numbered as the last that
/// got one (15 syllables on, or a piece of a cut syllable, see [`pieces`])
/// gets none.
fn takes_circle(syllable: u32, broken: u32, last: u32) -> bool {
    syllable & 0xF == broken && syllable & 0xFF != last & 0xFF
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
    substitute_glyphs_in(font, glyphs, script, features, false).unwrap_or_default()
}

/// [`substitute_glyphs`]; with `within`, `None` where a ligature may have
/// taken glyphs of two syllables.
fn substitute_glyphs_in(
    font: &oxideav_ttf::Font<'_>,
    glyphs: &[Glyph],
    script: [u8; 4],
    features: &[([u8; 4], u32)],
    within: bool,
) -> Option<Vec<Glyph>> {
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
        if within {
            // A glyph gone from a syllable was taken by a ligature of its
            // own syllable only where one begins before it there: the
            // lookup may have stepped over the glyphs between (marks, other
            // ligatures).
            let mut ligature = vec![false; glyphs.len()];
            for s in &shaped {
                let at = s.cluster as usize;
                ligature[at] |= s.glyph_id != glyphs[at].gid;
            }
            let mut begun = false;
            for i in 0..glyphs.len() {
                if i == 0 || glyphs[i].syllable != glyphs[i - 1].syllable {
                    begun = false;
                }
                if !kept[i] && !begun {
                    return None;
                }
                begun |= ligature[i];
            }
        }
        for gone in (0..glyphs.len()).filter(|&i| !kept[i]) {
            if let Some(j) = shaped.iter().rposition(|s| (s.cluster as usize) < gone) {
                out[j].ligated = true;
            }
        }
    }
    Some(out)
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

    /// The shaper HarfBuzz shapes a run of `script` with in face `idx`: as
    /// its script tags decide ([`FaceShaping::shaper`]), but the default
    /// one for a face shaped with `morx` (HarfBuzz's `_hb_ot_shaper_dumber`,
    /// which applies the default shaper's normalization and its `morx`).
    fn shaper(&mut self, idx: u16, script: Script) -> Shaper {
        let info = self.info(idx);
        match info.morx {
            Some(_) => Shaper::Default,
            None => info.shaper(script),
        }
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
            script: Script::Hebrew,
            tags: &[*b"hebr"],
            rtl: true,
            spacing_marks: false,
            fallback_marks: FallbackMarks::Yes,
        };
        let info = self.info(font);
        info.with_font(self.chain.face(font), |f| {
            let script = Tables::of(f, &info, HEBREW).gpos;
            f.gpos_features_for_script(script, None)
                .iter()
                .any(|feature| feature.tag == *b"mark")
        })
        .unwrap_or(false)
    }

    fn shaper(&mut self, font: u16, script: Script) -> Shaper {
        Faces::shaper(self, font, script)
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
/// direction mark): hidden after shaping, as HarfBuzz hides it. HarfBuzz's
/// list (`hb_unicode_funcs_t::is_default_ignorable`): Unicode's
/// `Default_Ignorable_Code_Point` but the Hangul fillers (U+115F, U+1160,
/// U+3164, U+FFA0), which fonts draw, and the shorthand format controls.
fn is_ignorable(c: char) -> bool {
    matches!(c as u32,
        0x00AD
        | 0x034F
        | 0x061C
        | 0x17B4..=0x17B5
        | 0x180B..=0x180F
        | 0x200B..=0x200F
        | 0x202A..=0x202E
        | 0x2060..=0x206F
        | 0xFE00..=0xFE0F
        | 0xFEFF
        | 0xFFF0..=0xFFF8
        | 0x1D173..=0x1D17A
        | 0xE0000..=0xE0FFF)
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
/// nothing (joiners, selectors) stepped over by positioning and drawn as
/// the font's space with no advance where no lookup changed their glyph:
/// what HarfBuzz does with them (see [`Ignorable`]).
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
    let ignorable_at = |g: &Glyph| {
        let i = g.from as usize;
        match g.gid == mapped[i].1 {
            true => Ignorable::of(chars[i]),
            false => Ignorable::No,
        }
    };
    let ignorable: Vec<Ignorable> = match glyphs.iter().any(|g| ignorable_at(g) != Ignorable::No) {
        true => glyphs.iter().map(ignorable_at).collect(),
        false => Vec::new(),
    };
    let mut run = position(
        font, &input, last, tables, kind, scale, face_idx, info, &ignorable,
    );
    let continues = |at: usize| continues(chars[glyphs[at].from as usize]);
    track(
        &mut run,
        continues,
        info.tracking_at(size_px) * scale,
        kind.rtl,
    );
    run.into_iter().map(|placed| placed.glyph).collect()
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
/// `pref` between them): the joining forms together (of its joining
/// scripts, N'Ko, Mongolian, Adlam …), after the syllables' own features.
/// In a font that lists such a script under the default script or Latin
/// alone, HarfBuzz's default shaper joins nothing ([`shape_default`]).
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
            let tables = Tables::of(font, &info, kind);
            if info.morx.is_some() {
                // Through the font's `morx`, as `shape_aat` shapes it.
                let gids: Vec<u16> = glyphs.iter().map(|g| g.gid).collect();
                let tags = ignorable_tags_of(&chars[start..end]);
                return Some(shape_syllables(
                    font, &gids, &tags, size_px, face_idx, &info, kind,
                ));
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
/// consonant), cut into syllables (a long one in [`pieces`]) and shaped as
/// HarfBuzz shapes them ([`indic`], [`khmer`]). Each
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
    let broken = if khmer {
        khmer::BROKEN_CLUSTER
    } else {
        indic::BROKEN_CLUSTER
    };
    let mut props: Vec<(u8, u8)> = chars.iter().map(|&c| props_of(c)).collect();
    let cats: Vec<u8> = props.iter().map(|p| p.0).collect();
    let cuts = match khmer {
        true => khmer::syllables(&cats),
        false => indic::syllables(&cats),
    };
    // HarfBuzz's syllables, a long one in pieces, each numbered as it
    // numbers them (see `Glyph::syllable`).
    let mut cuts = pieces(&cuts, false);
    // A dotted circle at the start of a syllable that has no base (after
    // its repha, Malayalam's DOT REPH), as HarfBuzz puts one, where the
    // face that draws the syllable has one.
    const DOTTED_CIRCLE: char = '\u{25CC}';
    if cuts.iter().any(|&(_, syllable)| syllable & 0xF == broken) {
        let mut with: Vec<char> = Vec::with_capacity(chars.len() + 2);
        let mut ends = Vec::with_capacity(cuts.len());
        let (mut start, mut last) = (0, 0);
        for &(end, syllable) in &cuts {
            let repha = match khmer {
                true => 0,
                false => props[start..end]
                    .iter()
                    .take_while(|p| p.0 == indic::REPHA)
                    .count(),
            };
            with.extend(&chars[start..start + repha]);
            if takes_circle(syllable, broken, last)
                && let Some((idx, _)) = faces.first_with(chars[start])
                && faces.info(idx).morx.is_none()
                && faces.glyph(idx, DOTTED_CIRCLE).is_some()
            {
                with.push(DOTTED_CIRCLE);
                last = syllable;
            }
            with.extend(&chars[start + repha..end]);
            ends.push((with.len(), syllable));
            start = end;
        }
        chars = with;
        props = chars.iter().map(|&c| props_of(c)).collect();
        cuts = ends;
    }
    // Each syllable's characters from the face of its first (past a dotted
    // circle put in), where it has them.
    let mut glyphs: Vec<(u16, Glyph)> = Vec::with_capacity(chars.len());
    let mut start = 0;
    for &(end, number) in &cuts {
        let first = chars[start..end]
            .iter()
            .find(|&&c| c != DOTTED_CIRCLE)
            .unwrap_or(&chars[start]);
        let main = faces.first_with(*first).map(|(idx, _)| idx);
        // A word starts after what is no letter, mark or format character
        // (HarfBuzz's test for `init`, which `indic::shape` makes again of
        // the glyph the syllable before ends with once reordered).
        let word_start = start
            .checked_sub(1)
            .map(|at| chars[at])
            .or(before)
            .is_none_or(|c| !in_word(c));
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
                    syllable: (start as u32) << 8 | number,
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
                let of: Vec<char> = run.iter().map(|g| chars[g.from as usize]).collect();
                let tags = ignorable_tags_of(&of);
                return shape_syllables(font, &gids, &tags, size_px, face_idx, &info, kind);
            }
            let tables = Tables::of(font, &info, kind);
            let (shaped, last) = match khmer {
                true => (khmer::shape(font, &tables, run), khmer::LAST),
                false => (
                    indic::shape(font, &tables, &info, run, script, &chars),
                    indic::LAST,
                ),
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

/// Whether a word goes on after `c`: it is a letter, a mark or a format
/// character (HarfBuzz's test for the Indic scripts' `init`).
fn in_word(c: char) -> bool {
    use intl::unicode::GeneralCategory as Gc;
    matches!(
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
