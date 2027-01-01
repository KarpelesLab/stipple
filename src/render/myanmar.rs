//! Myanmar, shaped as HarfBuzz's Myanmar shaper shapes it
//! (`hb-ot-shaper-myanmar.cc`): the text cut into syllables by HarfBuzz's
//! grammar (`hb-ot-shaper-myanmar-machine.rl`), each syllable's `locl` and
//! `ccmp` applied, a dotted circle put at the start of a cluster with no
//! consonant to sit on, then each syllable put in the order the font's
//! lookups expect (Microsoft's Myanmar rules): the vowel signs drawn
//! before the consonant (E, SHAN E) first, the last written first, then
//! the medial RA, the consonant, a kinzi (written before the consonant),
//! and an anusvara or AI written after a vowel sign below before that
//! sign. Then `rphf`, `pref`, `blwf` and `pstf`, one at a time, each
//! syllable on its own, and last the presentation forms with the ligatures
//! on by default (`liga` too, which HarfBuzz leaves on for Myanmar), which
//! the caller applies with the positioning.
//!
//! A character's category is HarfBuzz's (its `gen-indic-table.py`), and
//! its grammar, those of HarfBuzz 15.2. HarfBuzz 8.3 differs on few
//! strings: it calls the superscript digits (U+00B2, U+00B3, U+2074,
//! U+2082–U+2084) visargas where 15.2 calls them visargas of no position
//! (`SMPst`), which alone are a cluster with no dotted circle; its grammar
//! takes a visarga (`SM`) after the Pwo tones (`PT`) alone where 15.2
//! takes them in any order; it calls the Vedic JIHVAMULIYA and UPADHMANIYA
//! (U+1CF5, U+1CF6) consonants, 15.2 consonants with a stacker; and it
//! knows nothing of the digits of Myanmar Extended-C (U+116D0–U+116E3),
//! placeholders in 15.2. 15.2 also cuts a syllable of more than 64
//! characters into pieces of 64, which 8.3 doesn't; stipple does as 15.2
//! (see [`super::pieces`]).

use super::{Faces, Glyph, RunKind, Tables};
use crate::render::shaping::PositionedGlyph;
use intl::unicode::script::Script;
use oxideav_scribe::FaceChain;

// A character's category (HarfBuzz's `M_Cat`), the number HarfBuzz's
// Indic table gives it: one the grammar doesn't name (an Indic vowel sign,
// a Khmer mark) is a cluster of its own.
const X: u8 = 0;
const C: u8 = 1;
const IV: u8 = 2;
const DB: u8 = 3;
const H: u8 = 4;
const ZWNJ: u8 = 5;
const ZWJ: u8 = 6;
const SM: u8 = 8;
const A: u8 = 9;
const GB: u8 = 10;
const DOTTED_CIRCLE: u8 = 11;
const RA: u8 = 15;
const CS: u8 = 18;
const VABV: u8 = 20;
const VBLW: u8 = 21;
const VPRE: u8 = 22;
const VPST: u8 = 23;
const AS: u8 = 32;
const MH: u8 = 35;
const MR: u8 = 36;
const MW: u8 = 37;
const MY: u8 = 38;
const PT: u8 = 39;
const VS: u8 = 40;
const ML: u8 = 41;
const SMPST: u8 = 57;

// A glyph's position in its syllable (HarfBuzz's `ot_position_t`, those
// the Myanmar shaper gives), by which it is sorted.
const PRE_M: u8 = 2;
const PRE_C: u8 = 3;
const BASE_C: u8 = 4;
const AFTER_MAIN: u8 = 5;
const BEFORE_SUB: u8 = 7;
const BELOW_C: u8 = 8;
const AFTER_SUB: u8 = 9;

// The kinds of syllable, in the low bits of a glyph's syllable (see
// `Glyph::syllable`).
const CONSONANT_SYLLABLE: u32 = 0;
const BROKEN_CLUSTER: u32 = 1;
const NON_MYANMAR_CLUSTER: u32 = 2;

/// The substitutions applied to each syllable on its own, a stage at a
/// time: `locl` and `ccmp` before the syllables are reordered, then the
/// basic features one at a time, each to all of a syllable's glyphs.
const STAGES: [&[([u8; 4], u32)]; 5] = [
    &[(*b"locl", 0), (*b"ccmp", 0)],
    &[(*b"rphf", 0)],
    &[(*b"pref", 0)],
    &[(*b"blwf", 0)],
    &[(*b"pstf", 0)],
];

/// The presentation forms and the ligatures on by default, applied to the
/// whole run together: the caller applies them with the positioning.
const LAST: &[([u8; 4], u32)] = &[
    (*b"pres", 0),
    (*b"abvs", 0),
    (*b"blws", 0),
    (*b"psts", 0),
    (*b"rlig", 0),
    (*b"calt", 0),
    (*b"clig", 0),
    (*b"liga", 0),
    (*b"rclt", 0),
];

/// The categories of the Myanmar block (U+1000–U+109F), by range.
const BLOCK: [u8; 0xA0] = {
    const RANGES: &[(u16, u16, u8)] = &[
        (0x1000, 0x1020, C),
        (0x1004, 0x1004, RA),
        (0x101B, 0x101B, RA),
        (0x1021, 0x102A, IV),
        (0x102B, 0x102C, VPST),
        (0x102D, 0x102E, VABV),
        (0x102F, 0x1030, VBLW),
        (0x1031, 0x1031, VPRE),
        (0x1032, 0x1032, A),
        (0x1033, 0x1035, VABV),
        (0x1036, 0x1036, A),
        (0x1037, 0x1037, DB),
        (0x1038, 0x1038, SM),
        (0x1039, 0x1039, H),
        (0x103A, 0x103A, AS),
        (0x103B, 0x103B, MY),
        (0x103C, 0x103C, MR),
        (0x103D, 0x103D, MW),
        (0x103E, 0x103E, MH),
        (0x103F, 0x103F, C),
        (0x1040, 0x104B, GB),
        (0x104E, 0x104E, C),
        (0x1050, 0x1051, C),
        (0x1052, 0x1055, IV),
        (0x1056, 0x1057, VPST),
        (0x1058, 0x1059, VBLW),
        (0x105A, 0x105A, RA),
        (0x105B, 0x105D, C),
        (0x105E, 0x105F, MY),
        (0x1060, 0x1060, ML),
        (0x1061, 0x1061, C),
        (0x1062, 0x1062, VPST),
        (0x1063, 0x1064, PT),
        (0x1065, 0x1066, C),
        (0x1067, 0x1068, VPST),
        (0x1069, 0x106D, PT),
        (0x106E, 0x1070, C),
        (0x1071, 0x1074, VABV),
        (0x1075, 0x1081, C),
        (0x1082, 0x1082, MW),
        (0x1083, 0x1083, VPST),
        (0x1084, 0x1084, VPRE),
        (0x1085, 0x1086, VABV),
        (0x1087, 0x108D, SM),
        (0x108E, 0x108E, C),
        (0x108F, 0x108F, SM),
        (0x1090, 0x1099, GB),
        (0x109A, 0x109C, SM),
        (0x109D, 0x109D, VABV),
    ];
    let mut table = [X; 0xA0];
    let mut i = 0;
    while i < RANGES.len() {
        let (first, last, cat) = RANGES[i];
        let mut u = first;
        while u <= last {
            table[(u - 0x1000) as usize] = cat;
            u += 1;
        }
        i += 1;
    }
    table
};

/// The category of `c` in a Myanmar syllable (HarfBuzz's
/// `hb_indic_get_categories`, of a character a run of Myanmar can hold:
/// Myanmar's own, and the digits, joiners, selectors and placeholders of
/// no script).
pub(super) fn category(c: char) -> u8 {
    match c {
        '\u{1000}'..='\u{109F}' => BLOCK[c as usize - 0x1000],
        '\u{A9E0}'..='\u{A9E4}'
        | '\u{A9E7}'..='\u{A9EF}'
        | '\u{A9FA}'..='\u{A9FE}'
        | '\u{AA60}'..='\u{AA6F}'
        | '\u{AA71}'..='\u{AA73}'
        | '\u{AA7A}'
        | '\u{AA7E}'..='\u{AA7F}' => C,
        '\u{A9E5}' => VABV,
        '\u{AA7B}' => PT,
        '\u{AA7C}'..='\u{AA7D}' => DB,
        '\u{A9F0}'..='\u{A9F9}'
        | '\u{AA74}'..='\u{AA76}'
        | '\u{116D0}'..='\u{116E3}'
        | '0'..='9'
        | '-'
        | '\u{00A0}'
        | '\u{00D7}'
        | '\u{2010}'..='\u{2015}'
        | '\u{2022}'
        | '\u{25FB}'..='\u{25FE}' => GB,
        '\u{00B2}' | '\u{00B3}' | '\u{2074}' | '\u{2082}'..='\u{2084}' => SMPST,
        '\u{200C}' => ZWNJ,
        '\u{200D}' => ZWJ,
        '\u{25CC}' => DOTTED_CIRCLE,
        '\u{FE00}'..='\u{FE0F}' => VS,
        // The signs of the Indic blocks of no script of their own a run of
        // Myanmar can hold (Devanagari's stress signs, the Vedic signs), as
        // HarfBuzz's table has them.
        '\u{0951}'..='\u{0952}'
        | '\u{1CD0}'..='\u{1CD2}'
        | '\u{1CD4}'..='\u{1CE8}'
        | '\u{1CED}'
        | '\u{1CF4}'
        | '\u{1CF7}'..='\u{1CF9}' => A,
        '\u{0953}'..='\u{0954}' => SM,
        '\u{1CF2}'..='\u{1CF3}' => C,
        '\u{1CF5}'..='\u{1CF6}' => CS,
        '\u{1CFA}' => GB,
        _ => X,
    }
}

/// `cats` cut into syllables: each one's end (exclusive) and kind, as
/// HarfBuzz's syllable machine cuts them (the longest match at each place,
/// the first kind listed on a tie).
pub(super) fn syllables(cats: &[u8]) -> Vec<(usize, u32)> {
    let m = Machine(cats);
    let mut out = Vec::new();
    let mut at = 0;
    while at < cats.len() {
        let joiner = matches!(cats[at], ZWJ | ZWNJ | SMPST).then_some(at + 1);
        let candidates = [
            (m.consonant_syllable(at), CONSONANT_SYLLABLE),
            (joiner, NON_MYANMAR_CLUSTER),
            (Some(m.broken_cluster(at)), BROKEN_CLUSTER),
        ];
        let mut best = (at + 1, NON_MYANMAR_CLUSTER);
        let mut longest = at;
        for (end, kind) in candidates {
            if let Some(end) = end.filter(|&end| end > longest) {
                longest = end;
                best = (end, kind);
            }
        }
        out.push(best);
        at = best.0;
    }
    out
}

/// HarfBuzz's Myanmar syllable grammar, over categories. Each rule matches
/// from a position and gives where its longest match ends. Taking each
/// part's longest match in turn gives the rule's: what a part could leave
/// to the part after (an ASAT the medials could take after the ASATs
/// before them) the part after can take no further. But for a kinzi's RA,
/// which could also be the consonant, tried both ways.
struct Machine<'a>(&'a [u8]);

impl Machine<'_> {
    fn is(&self, at: usize, cat: u8) -> bool {
        self.0.get(at) == Some(&cat)
    }

    fn any(&self, at: usize, cats: &[u8]) -> bool {
        self.0.get(at).is_some_and(|c| cats.contains(c))
    }

    /// `cat?`
    fn opt(&self, at: usize, cat: u8) -> usize {
        at + usize::from(self.is(at, cat))
    }

    /// `cat*`
    fn star(&self, mut at: usize, cat: u8) -> usize {
        while self.is(at, cat) {
            at += 1;
        }
        at
    }

    /// `k = Ra As H`, a kinzi.
    fn kinzi(&self, at: usize) -> Option<usize> {
        (self.is(at, RA) && self.is(at + 1, AS) && self.is(at + 2, H)).then_some(at + 3)
    }

    /// `(DB As?)?`
    fn dot_below(&self, at: usize) -> usize {
        match self.is(at, DB) {
            true => self.opt(at + 1, AS),
            false => at,
        }
    }

    /// `medial_group = MY? As? MR? ((MW MH? ML? | MH ML? | ML) As?)?`
    fn medial_group(&self, at: usize) -> usize {
        let at = self.opt(at, MY);
        let at = self.opt(at, AS);
        let at = self.opt(at, MR);
        let end = if self.is(at, MW) {
            self.opt(self.opt(at + 1, MH), ML)
        } else if self.is(at, MH) {
            self.opt(at + 1, ML)
        } else if self.is(at, ML) {
            at + 1
        } else {
            return at;
        };
        self.opt(end, AS)
    }

    /// `main_vowel_group = (VPre VS?)* VAbv* VBlw* A* (DB As?)?`
    fn main_vowel_group(&self, mut at: usize) -> usize {
        while self.is(at, VPRE) {
            at = self.opt(at + 1, VS);
        }
        let at = self.star(at, VABV);
        let at = self.star(at, VBLW);
        let at = self.star(at, A);
        self.dot_below(at)
    }

    /// `post_vowel_group = VPst MH? ML? As* VAbv* A* (DB As?)?`
    fn post_vowel_group(&self, at: usize) -> Option<usize> {
        if !self.is(at, VPST) {
            return None;
        }
        let at = self.opt(at + 1, MH);
        let at = self.opt(at, ML);
        let at = self.star(at, AS);
        let at = self.star(at, VABV);
        let at = self.star(at, A);
        Some(self.dot_below(at))
    }

    /// `tone_group = (SM | SMPst) | PT A* DB? As?`
    fn tone_group(&self, at: usize) -> Option<usize> {
        if self.any(at, &[SM, SMPST]) {
            return Some(at + 1);
        }
        if !self.is(at, PT) {
            return None;
        }
        let at = self.star(at + 1, A);
        let at = self.opt(at, DB);
        Some(self.opt(at, AS))
    }

    /// `complex_syllable_tail = As* medial_group main_vowel_group
    /// post_vowel_group* tone_group* (ZWJ | ZWNJ)?`
    fn complex_syllable_tail(&self, at: usize) -> usize {
        let at = self.star(at, AS);
        let at = self.medial_group(at);
        let mut at = self.main_vowel_group(at);
        while let Some(end) = self.post_vowel_group(at) {
            at = end;
        }
        while let Some(end) = self.tone_group(at) {
            at = end;
        }
        at + usize::from(self.any(at, &[ZWJ, ZWNJ]))
    }

    /// `syllable_tail = (H (C | Ra | IV) VS?)* (H | complex_syllable_tail)`
    fn syllable_tail(&self, mut at: usize) -> usize {
        while self.is(at, H) && self.any(at + 1, &[C, RA, IV]) {
            at = self.opt(at + 2, VS);
        }
        match self.is(at, H) {
            true => at + 1,
            false => self.complex_syllable_tail(at),
        }
    }

    /// `consonant_syllable = (k | CS)? (C | Ra | IV | GB | DOTTEDCIRCLE) VS?
    /// syllable_tail`
    fn consonant_syllable(&self, at: usize) -> Option<usize> {
        let body = |at: usize| {
            self.any(at, &[C, RA, IV, GB, DOTTED_CIRCLE])
                .then(|| self.syllable_tail(self.opt(at + 1, VS)))
        };
        let prefix = self.kinzi(at).or_else(|| self.is(at, CS).then_some(at + 1));
        body(at).max(prefix.and_then(body))
    }

    /// `broken_cluster = k? VS? syllable_tail`, which may match nothing.
    fn broken_cluster(&self, at: usize) -> usize {
        let body = |at: usize| self.syllable_tail(self.opt(at, VS));
        body(at).max(self.kinzi(at).map_or(at, body))
    }
}

/// A run of Myanmar (normalized), its characters mapped to glyphs here,
/// cut into syllables and shaped as HarfBuzz shapes them ([`shape`]). Each
/// syllable is drawn by the first face that has its first character, each
/// character from that face where it has it (a joiner or selector it
/// hasn't, too, as its missing glyph). A face with `morx` and no `GSUB` is
/// shaped through its `morx` alone. `None` if a face can't be read.
pub(super) fn shape_run(
    chain: &FaceChain,
    piece: &str,
    size_px: f32,
) -> Option<Vec<PositionedGlyph>> {
    let chars: Vec<char> = piece.chars().collect();
    let cats: Vec<u8> = chars.iter().map(|&c| category(c)).collect();
    let mut faces = Faces::new(chain);
    let mut glyphs: Vec<(u16, Glyph)> = Vec::with_capacity(chars.len());
    let mut start = 0;
    for (end, number) in super::pieces(&syllables(&cats), false) {
        let main = faces.first_with(chars[start]).map(|(idx, _)| idx);
        for (i, &c) in chars.iter().enumerate().take(end).skip(start) {
            let in_main = main.and_then(|idx| Some((idx, faces.glyph(idx, c)?)));
            let other = || match super::is_ignorable(c) {
                true => None,
                false => faces.first_with(c),
            };
            let (idx, gid) = in_main.or_else(other).unwrap_or((main.unwrap_or(0), 0));
            glyphs.push((
                idx,
                Glyph {
                    gid,
                    from: i as u32,
                    syllable: (start as u32) << 8 | number,
                    cat: cats[i],
                    ..Glyph::default()
                },
            ));
        }
        start = end;
    }
    let mapped: Vec<(u16, u16)> = glyphs.iter().map(|&(idx, g)| (idx, g.gid)).collect();
    let kind = RunKind::of(Script::Myanmar, piece);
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
                let tags = super::ignorable_tags_of(&chars[start..end]);
                return super::shape_syllables(font, &gids, &tags, size_px, face_idx, &info, kind);
            }
            let tables = Tables::of(font, &info, kind);
            let shaped = shape(font, &tables, run);
            super::finish(
                font, &shaped, LAST, &tables, &chars, &mapped, kind, size_px, face_idx, &info,
            )
        })?;
        out.extend(run);
        start = end;
    }
    Some(out)
}

/// The glyphs of a Myanmar run in `font` (`glyphs` carrying each
/// character's [category] and syllable, see [`syllables`]) after all but
/// the [`LAST`] features ([`STAGES`]): `locl` and `ccmp`, the dotted
/// circles put in, each syllable reordered, then the basic features one at
/// a time.
fn shape(font: &oxideav_ttf::Font<'_>, tables: &Tables, mut glyphs: Vec<Glyph>) -> Vec<Glyph> {
    let (tag, listed) = match &tables.gsub {
        Some((tag, listed)) => (*tag, &listed[..]),
        None => (*b"DFLT", &[][..]),
    };
    for (n, features) in STAGES.into_iter().enumerate() {
        if features.iter().any(|(f, _)| listed.contains(f)) {
            glyphs = super::indic::substitute_syllables(font, &glyphs, tag, features);
        }
        if n > 0 {
            continue;
        }
        if let Some(dotted) = font.glyph_index('\u{25CC}').filter(|&g| g != 0) {
            glyphs = with_dotted_circles(glyphs, dotted);
        }
        // A syllable its dotted circle (or `locl`, `ccmp`) made longer than
        // HarfBuzz takes one is reordered in pieces, as HarfBuzz reorders
        // it.
        super::for_each_syllable(&mut glyphs, |syllable| {
            if syllable[0].syllable & 0xF != NON_MYANMAR_CLUSTER {
                reorder(syllable);
            }
        });
    }
    glyphs
}

/// `glyphs` with a dotted circle (glyph `dotted`) at the start of each
/// cluster with no consonant, as HarfBuzz puts one after `ccmp`
/// (`hb_syllabic_insert_dotted_circles`, see [`super::takes_circle`]):
/// before the glyph that comes from the cluster's first character, which
/// a face of its own may draw.
fn with_dotted_circles(glyphs: Vec<Glyph>, dotted: u16) -> Vec<Glyph> {
    let starts = |i: usize, g: &Glyph| {
        g.syllable & 0xF == BROKEN_CLUSTER
            && g.from == g.syllable >> 8
            && (i == 0 || glyphs[i - 1].syllable != g.syllable)
    };
    if !glyphs.iter().enumerate().any(|(i, g)| starts(i, g)) {
        return glyphs;
    }
    let mut out = Vec::with_capacity(glyphs.len() + 1);
    let mut last = 0;
    for (i, &g) in glyphs.iter().enumerate() {
        if starts(i, &g) && super::takes_circle(g.syllable, BROKEN_CLUSTER, last) {
            last = g.syllable;
            out.push(Glyph {
                gid: dotted,
                mask: g.mask,
                from: g.from,
                syllable: g.syllable,
                cat: DOTTED_CIRCLE,
                ..Glyph::default()
            });
        }
        out.push(g);
    }
    out
}

/// Whether `g` can be a syllable's base (`is_consonant_myanmar`): a
/// consonant, an independent vowel, a placeholder or a dotted circle, not
/// part of a ligature.
fn is_consonant(g: &Glyph) -> bool {
    !g.ligated && matches!(g.cat, C | CS | RA | IV | GB | DOTTED_CIRCLE)
}

/// One syllable (a consonant syllable, or a broken cluster with its dotted
/// circle) put in order (`initial_reordering_consonant_syllable`): each
/// glyph given its position, then the glyphs sorted by it, the vowel signs
/// drawn before the consonant first in the reverse of the order they are
/// written, each with the variation selector after it.
fn reorder(gl: &mut [Glyph]) {
    let end = gl.len();
    // A kinzi (RA, ASAT, VIRAMA) at the start goes after the base, the
    // first consonant after it, or the glyph after it where none is.
    let kinzi = end >= 3 && gl[0].cat == RA && gl[1].cat == AS && gl[2].cat == H;
    let limit = if kinzi { 3 } else { 0 };
    let base = (limit..end).find(|&i| is_consonant(&gl[i])).unwrap_or(0);
    let mut i = 0;
    while i < limit {
        gl[i].pos = AFTER_MAIN;
        i += 1;
    }
    while i < base {
        gl[i].pos = PRE_C;
        i += 1;
    }
    if i < end {
        gl[i].pos = BASE_C;
        i += 1;
    }
    let mut pos = AFTER_MAIN;
    for i in i..end {
        gl[i].pos = match gl[i].cat {
            MR => PRE_C,
            VPRE => PRE_M,
            VS => gl[i - 1].pos,
            VBLW if pos == AFTER_MAIN => {
                pos = BELOW_C;
                pos
            }
            A if pos == BELOW_C => BEFORE_SUB,
            VBLW if pos == BELOW_C => pos,
            _ if pos == BELOW_C => {
                pos = AFTER_SUB;
                pos
            }
            _ => pos,
        };
    }
    // Sorted by position, as HarfBuzz sorts them (an insertion sort,
    // stable).
    for i in 1..end {
        let mut j = i;
        while j > 0 && gl[j - 1].pos > gl[j].pos {
            gl.swap(j - 1, j);
            j -= 1;
        }
    }
    // The vowel signs drawn before the consonant in the reverse of their
    // order, each keeping what follows it (a variation selector) after it.
    let first = gl.iter().position(|g| g.pos == PRE_M);
    let last = gl.iter().rposition(|g| g.pos == PRE_M);
    if let (Some(first), Some(last)) = (first, last)
        && first < last
    {
        gl[first..=last].reverse();
        let mut i = first;
        for j in first..=last {
            if gl[j].cat == VPRE {
                gl[i..=j].reverse();
                i = j + 1;
            }
        }
    }
}

#[cfg(test)]
#[path = "myanmar_tests.rs"]
mod tests;
