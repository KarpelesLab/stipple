//! Khmer, shaped as HarfBuzz's Khmer shaper shapes it
//! (`hb-ot-shaper-khmer.cc`): the text cut into syllables by HarfBuzz's
//! grammar (`hb-ot-shaper-khmer-machine.rl`), and in each syllable, before
//! any lookup, a COENG RO (the subscript RO, drawn before its consonant)
//! and a vowel sign drawn before the consonant moved to its start; then
//! `locl`, `ccmp` and the positional features together, each syllable on
//! its own (`pref` on the
//! COENG RO alone; `blwf`, `abvf`, `pstf` on all but the syllable's first
//! character; `cfar` after a COENG RO), and last the presentation forms
//! with the ligatures on by default (not `liga`, which HarfBuzz leaves off
//! for Khmer), which the caller applies with the positioning. A syllable
//! of more than 64 characters is shaped in pieces of 64, as HarfBuzz 15.2
//! shapes it (see [`super::pieces`]).

use super::{Glyph, Tables};
use intl::unicode::{
    IndicPositionalCategory as Ipc, IndicSyllabicCategory as Isc, indic_positional_category,
    indic_syllabic_category,
};

// A character's category (HarfBuzz's `K_Cat`).
const X: u8 = 0;
const C: u8 = 1;
const V: u8 = 2;
const ZWNJ: u8 = 5;
const ZWJ: u8 = 6;
const PLACEHOLDER: u8 = 10;
const DOTTED_CIRCLE: u8 = 11;
const COENG: u8 = 14;
const RA: u8 = 15;
const VABV: u8 = 20;
const VBLW: u8 = 21;
const VPRE: u8 = 22;
const VPST: u8 = 23;
const ROBATIC: u8 = 25;
const XGROUP: u8 = 26;
const YGROUP: u8 = 27;

// The kinds of syllable, in the low bits of a glyph's syllable.
const CONSONANT_SYLLABLE: u32 = 0;
pub(super) const BROKEN_CLUSTER: u32 = 1;
const NON_KHMER_CLUSTER: u32 = 2;

// The glyph masks of the features that act at some positions only.
const PREF: u32 = 1 << 0;
const BLWF: u32 = 1 << 1;
const ABVF: u32 = 1 << 2;
const PSTF: u32 = 1 << 3;
const CFAR: u32 = 1 << 4;

/// The substitutions after the reordering, applied together.
const FIRST: &[([u8; 4], u32)] = &[
    (*b"locl", 0),
    (*b"ccmp", 0),
    (*b"pref", PREF),
    (*b"blwf", BLWF),
    (*b"abvf", ABVF),
    (*b"pstf", PSTF),
    (*b"cfar", CFAR),
];

/// The presentation forms and the ligatures on by default, but `liga`: the
/// caller applies them, together, with the positioning.
pub(super) const LAST: &[([u8; 4], u32)] = &[
    (*b"pres", 0),
    (*b"abvs", 0),
    (*b"blws", 0),
    (*b"psts", 0),
    (*b"rlig", 0),
    (*b"calt", 0),
    (*b"clig", 0),
    (*b"rclt", 0),
];

/// The category of `c` in a Khmer syllable.
pub(super) fn category(c: char) -> u8 {
    match c {
        '\u{179A}' => RA,
        '\u{17C9}' | '\u{17CA}' | '\u{17CC}' => ROBATIC,
        '\u{17C6}' | '\u{17CB}' | '\u{17CD}'..='\u{17D1}' => XGROUP,
        '\u{17C7}' | '\u{17C8}' | '\u{17D3}' | '\u{17DD}' => YGROUP,
        '\u{17D9}' | '\u{2015}' | '\u{2022}' | '\u{25FB}'..='\u{25FE}' => PLACEHOLDER,
        '\u{25CC}' => DOTTED_CIRCLE,
        _ => match indic_syllabic_category(c) {
            Isc::Consonant
            | Isc::ConsonantDead
            | Isc::ConsonantHeadLetter
            | Isc::ConsonantInitialPostfixed => C,
            Isc::Vowel | Isc::VowelIndependent => V,
            Isc::InvisibleStacker | Isc::Virama => COENG,
            Isc::Joiner => ZWJ,
            Isc::NonJoiner => ZWNJ,
            Isc::ConsonantPlaceholder
            | Isc::Number
            | Isc::NumberJoiner
            | Isc::BrahmiJoiningNumber => PLACEHOLDER,
            Isc::VowelDependent => match indic_positional_category(c) {
                Ipc::Left => VPRE,
                Ipc::Top | Ipc::TopAndLeft => VABV,
                Ipc::Bottom | Ipc::TopAndBottom | Ipc::TopAndBottomAndLeft => VBLW,
                Ipc::NotApplicable => X,
                _ => VPST,
            },
            _ => X,
        },
    }
}

/// `cats` cut into syllables: each one's end (exclusive) and kind, as
/// HarfBuzz's syllable machine cuts them (the longest match at each place).
pub(super) fn syllables(cats: &[u8]) -> Vec<(usize, u32)> {
    let m = Machine(cats);
    let mut out = Vec::new();
    let mut at = 0;
    while at < cats.len() {
        let consonant = m.consonant_syllable(at);
        let broken = m.broken_cluster(at).filter(|&end| end > at);
        let best = match (consonant, broken) {
            (Some(c), Some(b)) if b > c => (b, BROKEN_CLUSTER),
            (Some(c), _) => (c, CONSONANT_SYLLABLE),
            (None, Some(b)) => (b, BROKEN_CLUSTER),
            (None, None) => (at + 1, NON_KHMER_CLUSTER),
        };
        out.push(best);
        at = best.0;
    }
    out
}

/// HarfBuzz's Khmer syllable grammar, over categories. Each rule matches
/// greedily from a position and gives where its match ends.
struct Machine<'a>(&'a [u8]);

impl Machine<'_> {
    fn is(&self, at: usize, cat: u8) -> bool {
        self.0.get(at) == Some(&cat)
    }

    /// `joiner = ZWJ | ZWNJ`
    fn joiner(&self, at: usize) -> bool {
        self.is(at, ZWJ) || self.is(at, ZWNJ)
    }

    /// `c = C | Ra | V`
    fn c(&self, at: usize) -> bool {
        self.is(at, C) || self.is(at, RA) || self.is(at, V)
    }

    /// `cn = c ((ZWJ | ZWNJ)? Robatic)?`
    fn cn(&self, at: usize) -> Option<usize> {
        if !self.c(at) {
            return None;
        }
        let robatic = at + 1 + usize::from(self.joiner(at + 1));
        Some(if self.is(robatic, ROBATIC) {
            robatic + 1
        } else {
            at + 1
        })
    }

    /// `xgroup = (joiner* Xgroup)*`
    fn xgroup(&self, mut at: usize) -> usize {
        loop {
            let mut j = at;
            while self.joiner(j) {
                j += 1;
            }
            if !self.is(j, XGROUP) {
                return at;
            }
            at = j + 1;
        }
    }

    /// `matra_group = VPre? xgroup VBlw? xgroup (joiner? VAbv)? xgroup VPst?`
    fn matra_group(&self, at: usize) -> usize {
        let mut at = at + usize::from(self.is(at, VPRE));
        at = self.xgroup(at);
        at += usize::from(self.is(at, VBLW));
        at = self.xgroup(at);
        let above = at + usize::from(self.joiner(at));
        if self.is(above, VABV) {
            at = above + 1;
        }
        at = self.xgroup(at);
        at + usize::from(self.is(at, VPST))
    }

    /// `syllable_tail = xgroup matra_group xgroup (Coeng c)? ygroup`
    fn syllable_tail(&self, at: usize) -> usize {
        let mut at = self.xgroup(at);
        at = self.matra_group(at);
        at = self.xgroup(at);
        if self.is(at, COENG) && self.c(at + 1) {
            at += 2;
        }
        while self.is(at, YGROUP) {
            at += 1;
        }
        at
    }

    /// `broken_cluster = Robatic? (Coeng cn)* (Coeng | syllable_tail)`
    fn broken_cluster(&self, mut at: usize) -> Option<usize> {
        at += usize::from(self.is(at, ROBATIC));
        while self.is(at, COENG)
            && let Some(end) = self.cn(at + 1)
        {
            at = end;
        }
        let coeng = self.is(at, COENG).then_some(at + 1);
        Some(self.syllable_tail(at).max(coeng.unwrap_or(at)))
    }

    /// `consonant_syllable = (cn | PLACEHOLDER | DOTTEDCIRCLE) broken_cluster`
    fn consonant_syllable(&self, at: usize) -> Option<usize> {
        let base = self.cn(at).or_else(|| {
            (self.is(at, PLACEHOLDER) || self.is(at, DOTTED_CIRCLE)).then_some(at + 1)
        })?;
        self.broken_cluster(base)
    }
}

/// The glyphs of a Khmer run in `font` (`glyphs` carrying each character's
/// [category] and syllable, see [`syllables`]), each syllable reordered,
/// after all but the [`LAST`] features.
pub(super) fn shape(
    font: &oxideav_ttf::Font<'_>,
    tables: &Tables,
    mut glyphs: Vec<Glyph>,
) -> Vec<Glyph> {
    let listed = tables.gsub.as_ref().map_or(&[][..], |(_, l)| &l[..]);
    let cfar = listed.contains(b"cfar");
    // A syllable its dotted circle made longer than HarfBuzz takes one is
    // reordered in two pieces, as HarfBuzz reorders it.
    super::for_each_syllable(&mut glyphs, |syllable| {
        if syllable[0].syllable & 0xF != NON_KHMER_CLUSTER {
            reorder(syllable, cfar);
        }
    });
    match &tables.gsub {
        Some((script, listed)) if FIRST.iter().any(|(f, _)| listed.contains(f)) => {
            super::indic::substitute_syllables(font, &glyphs, *script, FIRST)
        }
        _ => glyphs,
    }
}

/// One syllable put in order, its glyphs masked for the features that act
/// at some positions (`reorder_consonant_syllable`): a COENG RO, masked for
/// `pref` (and what follows it for `cfar`), and a vowel sign drawn before
/// the consonant moved to the start.
fn reorder(gl: &mut [Glyph], cfar: bool) {
    let end = gl.len();
    for g in gl.iter_mut().skip(1) {
        g.mask |= BLWF | ABVF | PSTF;
    }
    let mut coengs = 0;
    let mut i = 1;
    while i < end {
        if gl[i].cat == COENG && coengs <= 2 && i + 1 < end {
            coengs += 1;
            if gl[i + 1].cat == RA {
                gl[i].mask |= PREF;
                gl[i + 1].mask |= PREF;
                gl[..=i + 1].rotate_right(2);
                if cfar {
                    for g in &mut gl[i + 2..] {
                        g.mask |= CFAR;
                    }
                }
                coengs = 2;
            }
        } else if gl[i].cat == VPRE {
            gl[..=i].rotate_right(1);
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cats(text: &str) -> Vec<u8> {
        text.chars().map(category).collect()
    }

    #[test]
    fn categories_and_syllables_are_harfbuzzs() {
        // ព្រះ: PO, COENG, RO, REAHMUK.
        assert_eq!(cats("ព្រះ"), [C, COENG, RA, YGROUP]);
        assert_eq!(cats("េែ"), [VPRE, VPRE]);
        assert_eq!(syllables(&cats("ព្រះរាជា")), [(4, 0), (6, 0), (8, 0)]);
        // A vowel sign with nothing to sit on, after a space.
        assert_eq!(
            syllables(&cats("ក ា")),
            [
                (1, CONSONANT_SYLLABLE),
                (2, NON_KHMER_CLUSTER),
                (3, BROKEN_CLUSTER)
            ]
        );
        // A TRIISAP (a robat) after a vowel sign, or alone, begins a cluster
        // with no consonant; after a digit (a placeholder), it goes with it.
        assert_eq!(
            syllables(&cats("ថិ៊")),
            [(2, CONSONANT_SYLLABLE), (3, BROKEN_CLUSTER)]
        );
        assert_eq!(syllables(&cats("៊")), [(1, BROKEN_CLUSTER)]);
        assert_eq!(syllables(&cats("៣៌ែ")), [(3, CONSONANT_SYLLABLE)]);
    }

    /// `text`'s characters as one syllable's glyphs, each glyph's id its
    /// character's index.
    fn syllable(text: &str) -> Vec<Glyph> {
        text.chars()
            .enumerate()
            .map(|(i, c)| Glyph {
                gid: i as u16,
                from: i as u32,
                cat: category(c),
                ..Glyph::default()
            })
            .collect()
    }

    /// The COENG RO of ក្រ goes before KA, masked for `pref`; the vowel sign E
    /// of កេ before it too; what follows a COENG RO is masked for `cfar`.
    #[test]
    fn a_coeng_ro_and_a_vowel_drawn_before_go_first() {
        let mut gl = syllable("ក្រា");
        reorder(&mut gl, true);
        let order: Vec<u32> = gl.iter().map(|g| g.from).collect();
        assert_eq!(order, [1, 2, 0, 3]);
        assert_eq!(gl[0].mask & PREF, PREF);
        assert_eq!(gl[2].mask & (PREF | BLWF), 0, "the consonant");
        assert_eq!(gl[3].mask & CFAR, CFAR);
        let mut gl = syllable("កេ");
        reorder(&mut gl, false);
        assert_eq!(gl.iter().map(|g| g.from).collect::<Vec<_>>(), [1, 0]);
    }

    /// A syllable of more than 64 characters is cut into pieces of 64, as
    /// HarfBuzz 15.2 cuts it (8.3 doesn't), each with its dotted circle
    /// (glyph 1). A piece its circle made 65 long is reordered as two, as
    /// HarfBuzz reorders it, and the first glyph of each is masked as a
    /// syllable's first: `abvf` makes the others TOANDAKHIAT (glyph 2)
    /// glyph 1, and the one left over stays itself.
    #[test]
    fn a_long_syllable_is_shaped_in_pieces_as_harfbuzz_15_2_shapes_it() {
        use crate::render::shaping::tests::{font, ids, layout_table, single_subst};
        let gsub = layout_table(b"khmr", &[(b"abvf", 1, 0, single_subst(2, 1))]);
        let khmer = font(['\u{25CC}', '\u{17CD}'], vec![(b"GSUB", gsub)]);
        let want = [vec![1; 64], vec![2], vec![1; 7]].concat();
        assert_eq!(ids(&khmer, &"\u{17CD}".repeat(70)), want);
    }
}
