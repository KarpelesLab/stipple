//! Telugu and Kannada, shaped as HarfBuzz's Indic shaper shapes them
//! (`hb-ot-shaper-indic.cc`): text cut into syllables, each syllable's
//! characters put in the order the font's lookups expect (the base
//! consonant found, the vowel signs after it and before the consonants
//! stacked under it, a reph kept at the start), the positional features
//! applied one at a time to the glyphs at their positions, the reph then
//! moved to the end of its syllable, and the presentation forms applied
//! last.
//!
//! The chain's own Indic pass takes Telugu's vowel signs E, EE and AI and
//! Kannada's I, E, EE and AI for signs drawn before the consonant and
//! moves them there; they are drawn above it, after it in the text. None
//! of these two scripts' vowel signs is written before its consonant.
//!
//! A character's category and position are HarfBuzz's (its
//! `gen-indic-table.py` over Unicode's `IndicSyllabicCategory.txt` and
//! `IndicPositionalCategory.txt`, which `intl` keeps), the syllables those
//! of its Ragel machine (`hb-ot-shaper-indic-machine.rl`).

use super::{FaceShaping, Glyph, Tables, substitute_glyphs};
use intl::unicode::script::Script;
use intl::unicode::{
    IndicPositionalCategory as Ipc, IndicSyllabicCategory as Isc, indic_positional_category,
    indic_syllabic_category,
};
use oxideav_ttf::{RunGlyph, ShapeOptions};

// A character's category (HarfBuzz's `I_Cat`).
const X: u8 = 0;
const C: u8 = 1;
const V: u8 = 2;
const N: u8 = 3;
const H: u8 = 4;
const ZWNJ: u8 = 5;
const ZWJ: u8 = 6;
const M: u8 = 7;
const SM: u8 = 8;
/// A cantillation mark (and HarfBuzz's VD, which is the same to it).
const A: u8 = 9;
const PLACEHOLDER: u8 = 10;
const DOTTED_CIRCLE: u8 = 11;
const RS: u8 = 12;
const MPST: u8 = 13;
const REPHA: u8 = 14;
const RA: u8 = 15;
const CM: u8 = 16;
const SYMBOL: u8 = 17;
const CS: u8 = 18;
const SMPST: u8 = 19;

// Where a glyph goes in its syllable, in the order they are sorted by
// (HarfBuzz's `indic_position_t`).
const START: u8 = 0;
const RA_TO_BECOME_REPH: u8 = 1;
const PRE_M: u8 = 2;
const PRE_C: u8 = 3;
const BASE_C: u8 = 4;
const AFTER_MAIN: u8 = 5;
const ABOVE_C: u8 = 6;
const BEFORE_SUB: u8 = 7;
const BELOW_C: u8 = 8;
const AFTER_SUB: u8 = 9;
const POST_C: u8 = 11;
const SMVD: u8 = 13;
const END: u8 = 14;

// The kinds of syllable, in the low bits of a glyph's syllable.
const CONSONANT_SYLLABLE: u32 = 0;
const VOWEL_SYLLABLE: u32 = 1;
const STANDALONE_CLUSTER: u32 = 2;
const SYMBOL_CLUSTER: u32 = 3;
pub(super) const BROKEN_CLUSTER: u32 = 4;
const NON_INDIC_CLUSTER: u32 = 5;

// The glyph masks of the features that act at some positions only.
const RPHF: u32 = 1 << 0;
const PREF: u32 = 1 << 1;
const BLWF: u32 = 1 << 2;
const ABVF: u32 = 1 << 3;
const HALF: u32 = 1 << 4;
const PSTF: u32 = 1 << 5;
const INIT: u32 = 1 << 6;

/// The features applied before the syllables are reordered.
const FIRST: &[([u8; 4], u32)] = &[(*b"locl", 0), (*b"ccmp", 0)];

/// The basic features, applied one at a time after the syllables are
/// reordered: on the whole run, or on the glyphs at their positions.
const BASIC: &[([u8; 4], u32)] = &[
    (*b"nukt", 0),
    (*b"akhn", 0),
    (*b"rphf", RPHF),
    (*b"rkrf", 0),
    (*b"pref", PREF),
    (*b"blwf", BLWF),
    (*b"abvf", ABVF),
    (*b"half", HALF),
    (*b"pstf", PSTF),
    (*b"vatu", 0),
    (*b"cjct", 0),
];

/// The features applied together after the reph is put in its place: the
/// presentation forms and the ligatures on by default, but `liga`, which
/// HarfBuzz turns off for these scripts. The caller applies them, with the
/// positioning.
pub(super) const LAST: &[([u8; 4], u32)] = &[
    (*b"init", INIT),
    (*b"pres", 0),
    (*b"abvs", 0),
    (*b"blws", 0),
    (*b"psts", 0),
    (*b"haln", 0),
    (*b"rlig", 0),
    (*b"calt", 0),
    (*b"clig", 0),
    (*b"rclt", 0),
];

/// Whether `script` is shaped here.
pub(super) fn shapes(script: Script) -> bool {
    matches!(script, Script::Telugu | Script::Kannada)
}

/// The category and position of `c` in a Telugu or Kannada syllable.
pub(super) fn props(c: char) -> (u8, u8) {
    let isc = indic_syllabic_category(c);
    let ipc = indic_positional_category(c);
    let mut cat = match isc {
        Isc::Avagraha => SYMBOL,
        Isc::Bindu | Isc::GeminationMark | Isc::SyllableModifier | Isc::Visarga => SM,
        Isc::BrahmiJoiningNumber | Isc::ConsonantPlaceholder | Isc::Number | Isc::NumberJoiner => {
            PLACEHOLDER
        }
        Isc::CantillationMark => A,
        Isc::Consonant
        | Isc::ConsonantDead
        | Isc::ConsonantHeadLetter
        | Isc::ConsonantInitialPostfixed => C,
        Isc::ConsonantFinal
        | Isc::ConsonantMedial
        | Isc::ConsonantSubjoined
        | Isc::ConsonantSucceedingRepha => CM,
        Isc::ConsonantKiller | Isc::PureKiller | Isc::VowelDependent => M,
        Isc::ConsonantPrecedingRepha => REPHA,
        Isc::ConsonantWithStacker => CS,
        Isc::InvisibleStacker | Isc::Virama => H,
        Isc::Joiner => ZWJ,
        Isc::NonJoiner => ZWNJ,
        Isc::Nukta | Isc::ToneMark => N,
        Isc::RegisterShifter => RS,
        Isc::Vowel | Isc::VowelIndependent => V,
        _ => X,
    };
    if cat == SM && ipc == Ipc::NotApplicable {
        cat = SMPST;
    }
    cat = match c {
        '\u{0C30}' | '\u{0CB0}' => RA,
        '\u{0C80}' => PLACEHOLDER,
        '\u{25CC}' => DOTTED_CIRCLE,
        _ => cat,
    };
    let side = match ipc {
        Ipc::NotApplicable => END,
        Ipc::Left => PRE_C,
        Ipc::Top | Ipc::TopAndLeft => ABOVE_C,
        Ipc::Bottom | Ipc::TopAndBottom | Ipc::TopAndBottomAndLeft => BELOW_C,
        Ipc::Overstruck => AFTER_MAIN,
        Ipc::VisualOrderLeft => PRE_M,
        _ => POST_C,
    };
    let pos = match cat {
        C | CS | RA | CM | V | PLACEHOLDER | DOTTED_CIRCLE => BASE_C,
        M | MPST => matra_position(c, side),
        SM | SMPST | A | SYMBOL => SMVD,
        RS | H => side,
        _ => END,
    };
    (cat, pos)
}

/// Where a vowel sign written on `side` of its consonant goes: after the
/// base consonant and before the consonants stacked under it, but
/// Telugu's vowel signs R and RR and Kannada's from R to LENGTH MARK,
/// which go after those (HarfBuzz's `matra_pos_*`).
fn matra_position(c: char, side: u8) -> u8 {
    let u = c as u32;
    match side {
        PRE_C => PRE_M,
        POST_C => match u {
            0x0C00..=0x0C7F if u > 0x0C42 => AFTER_SUB,
            0x0C80..=0x0CFF if (0x0CC3..=0x0CD6).contains(&u) => AFTER_SUB,
            0x0C00..=0x0CFF => BEFORE_SUB,
            _ => AFTER_SUB,
        },
        ABOVE_C | BELOW_C => match u {
            0x0C00..=0x0CFF => BEFORE_SUB,
            _ => AFTER_SUB,
        },
        side => side,
    }
}

/// The canonical decomposition of a vowel sign written in two parts.
fn decomposition(c: char) -> Option<(char, char)> {
    Some(match c {
        '\u{0C48}' => ('\u{0C46}', '\u{0C56}'),
        '\u{0CC0}' => ('\u{0CBF}', '\u{0CD5}'),
        '\u{0CC7}' => ('\u{0CC6}', '\u{0CD5}'),
        '\u{0CC8}' => ('\u{0CC6}', '\u{0CD6}'),
        '\u{0CCA}' => ('\u{0CC6}', '\u{0CC2}'),
        '\u{0CCB}' => ('\u{0CCA}', '\u{0CD5}'),
        _ => return None,
    })
}

/// Push the parts of `c`, a vowel sign written in two (or three) parts,
/// onto `out`, as far as `has` says the font has them: what HarfBuzz's
/// normalization does for these scripts, which always splits such a sign
/// where the font can draw its parts (and never joins them again).
/// `false`, pushing nothing, where it can't be split.
pub(super) fn decompose(c: char, has: &mut impl FnMut(char) -> bool, out: &mut Vec<char>) -> bool {
    let Some((a, b)) = decomposition(c) else {
        return false;
    };
    if !has(b) {
        return false;
    }
    if decompose(a, has, out) {
        out.push(b);
        return true;
    }
    if has(a) {
        out.extend([a, b]);
        return true;
    }
    false
}

/// `cats` cut into syllables: each one's end (exclusive) and kind, as
/// HarfBuzz's syllable machine cuts them (the longest match at each place,
/// the first kind listed on a tie).
pub(super) fn syllables(cats: &[u8]) -> Vec<(usize, u32)> {
    let m = Machine(cats);
    let mut out = Vec::new();
    let mut at = 0;
    while at < cats.len() {
        let candidates = [
            (m.consonant_syllable(at), CONSONANT_SYLLABLE),
            (m.vowel_syllable(at), VOWEL_SYLLABLE),
            (m.standalone_cluster(at), STANDALONE_CLUSTER),
            (m.symbol_cluster(at), SYMBOL_CLUSTER),
            (m.is(at, SMPST).then_some(at + 1), NON_INDIC_CLUSTER),
            (m.broken_cluster(at), BROKEN_CLUSTER),
        ];
        let mut best = (at + 1, NON_INDIC_CLUSTER);
        let mut longest = at;
        for (end, kind) in candidates {
            if let Some(end) = end
                && end > longest
            {
                longest = end;
                best = (end, kind);
            }
        }
        out.push(best);
        at = best.0;
    }
    out
}

/// HarfBuzz's Indic syllable grammar, over categories. Each rule matches
/// greedily from a position and gives where its match ends.
struct Machine<'a>(&'a [u8]);

impl Machine<'_> {
    fn is(&self, at: usize, cat: u8) -> bool {
        self.0.get(at) == Some(&cat)
    }

    fn any(&self, at: usize, cats: &[u8]) -> bool {
        self.0.get(at).is_some_and(|c| cats.contains(c))
    }

    /// `z = ZWJ | ZWNJ`
    fn z(&self, at: usize) -> bool {
        self.any(at, &[ZWJ, ZWNJ])
    }

    /// `sm = SM | SMPst`
    fn sm(&self, at: usize) -> bool {
        self.any(at, &[SM, SMPST])
    }

    /// `n = ((ZWNJ? RS)? (N N?)?)`
    fn n(&self, mut at: usize) -> usize {
        if self.is(at, ZWNJ) && self.is(at + 1, RS) {
            at += 2;
        } else if self.is(at, RS) {
            at += 1;
        }
        if self.is(at, N) {
            at += 1;
            if self.is(at, N) {
                at += 1;
            }
        }
        at
    }

    /// `cn = c ZWJ? n?` with `c = C | Ra`
    fn cn(&self, at: usize) -> Option<usize> {
        if !self.any(at, &[C, RA]) {
            return None;
        }
        let at = at + 1 + usize::from(self.is(at + 1, ZWJ));
        Some(self.n(at))
    }

    /// `halant_group = z? H (ZWJ N?)?`
    fn halant_group(&self, at: usize) -> Option<usize> {
        let at = at + usize::from(self.z(at) && self.is(at + 1, H));
        if !self.is(at, H) {
            return None;
        }
        let mut at = at + 1;
        if self.is(at, ZWJ) {
            at += 1 + usize::from(self.is(at + 1, N));
        }
        Some(at)
    }

    /// `final_halant_group = halant_group | H ZWNJ`
    fn final_halant_group(&self, at: usize) -> Option<usize> {
        let plain = (self.is(at, H) && self.is(at + 1, ZWNJ)).then_some(at + 2);
        self.halant_group(at).max(plain)
    }

    /// `matra_group = z* (M | sm? MPst) N? H?`
    fn matra_group(&self, mut at: usize) -> Option<usize> {
        while self.z(at) {
            at += 1;
        }
        if self.is(at, M) {
            at += 1;
        } else {
            let after = at + usize::from(self.sm(at));
            if !self.is(after, MPST) {
                return None;
            }
            at = after + 1;
        }
        at += usize::from(self.is(at, N));
        at += usize::from(self.is(at, H));
        Some(at)
    }

    /// `syllable_tail = (z? sm sm? ZWNJ?)? (A | VD)*`
    fn syllable_tail(&self, mut at: usize) -> usize {
        let sm = at + usize::from(self.z(at));
        if self.sm(sm) {
            at = sm + 1;
            at += usize::from(self.sm(at));
            at += usize::from(self.is(at, ZWNJ));
        }
        while self.is(at, A) {
            at += 1;
        }
        at
    }

    /// `complex_syllable_tail = (halant_group cn)* medial_group
    /// halant_or_matra_group syllable_tail`, where `medial_group = CM?` and
    /// `halant_or_matra_group = final_halant_group | matra_group*`.
    fn complex_syllable_tail(&self, mut at: usize) -> usize {
        while let Some(next) = self.halant_group(at).and_then(|h| self.cn(h)) {
            at = next;
        }
        at += usize::from(self.is(at, CM));
        let mut matras = at;
        while let Some(next) = self.matra_group(matras) {
            if next == matras {
                break;
            }
            matras = next;
        }
        let at = self.final_halant_group(at).unwrap_or(at).max(matras);
        self.syllable_tail(at)
    }

    /// `reph = Ra H | Repha`: where it ends, or `at` without one.
    fn reph(&self, at: usize) -> usize {
        if self.is(at, RA) && self.is(at + 1, H) {
            at + 2
        } else if self.is(at, REPHA) {
            at + 1
        } else {
            at
        }
    }

    /// `consonant_syllable = (Repha | CS)? cn complex_syllable_tail`
    fn consonant_syllable(&self, at: usize) -> Option<usize> {
        let at = at + usize::from(self.any(at, &[REPHA, CS]));
        Some(self.complex_syllable_tail(self.cn(at)?))
    }

    /// `vowel_syllable = reph? V n? (ZWJ | complex_syllable_tail)`
    fn vowel_syllable(&self, at: usize) -> Option<usize> {
        let at = [self.reph(at), at].into_iter().find(|&v| self.is(v, V))?;
        let at = self.n(at + 1);
        let joined = self.is(at, ZWJ).then_some(at + 1);
        Some(self.complex_syllable_tail(at).max(joined.unwrap_or(at)))
    }

    /// `standalone_cluster = ((Repha | CS)? PLACEHOLDER | reph?
    /// DOTTEDCIRCLE) n? complex_syllable_tail`
    fn standalone_cluster(&self, at: usize) -> Option<usize> {
        let placeholder = at + usize::from(self.any(at, &[REPHA, CS]));
        let base = if self.is(placeholder, PLACEHOLDER) {
            placeholder
        } else {
            [self.reph(at), at]
                .into_iter()
                .find(|&d| self.is(d, DOTTED_CIRCLE))?
        };
        Some(self.complex_syllable_tail(self.n(base + 1)))
    }

    /// `symbol_cluster = Symbol N? syllable_tail`
    fn symbol_cluster(&self, at: usize) -> Option<usize> {
        if !self.is(at, SYMBOL) {
            return None;
        }
        let at = at + 1 + usize::from(self.is(at + 1, N));
        Some(self.syllable_tail(at))
    }

    /// `broken_cluster = reph? n? complex_syllable_tail`, not empty.
    fn broken_cluster(&self, at: usize) -> Option<usize> {
        let end = self.complex_syllable_tail(self.n(self.reph(at)));
        (end > at).then_some(end)
    }
}

/// How a font shapes the script, as far as the reordering needs to know.
struct Plan {
    kannada: bool,
    /// Telugu's reph is formed of RA, VIRAMA and ZWJ only; Kannada's of
    /// RA and VIRAMA.
    explicit_reph: bool,
    /// The font's script tag is the first Indic spec's (`telu`, `knda`).
    old_spec: bool,
    rphf: bool,
    pref: bool,
}

fn is_one_of(g: &Glyph, cats: &[u8]) -> bool {
    !g.ligated && cats.contains(&g.cat)
}

fn is_consonant(g: &Glyph) -> bool {
    is_one_of(g, &[C, CS, RA, CM, V, PLACEHOLDER, DOTTED_CIRCLE])
}

fn is_joiner(g: &Glyph) -> bool {
    is_one_of(g, &[ZWJ, ZWNJ])
}

fn is_halant(g: &Glyph) -> bool {
    is_one_of(g, &[H])
}

/// The glyphs of `glyphs` substituted for a Telugu or Kannada run in
/// `font` (`glyphs` carrying each character's [props] and syllable, see
/// [`syllables`]), all but the [`LAST`] features.
pub(super) fn shape(
    font: &oxideav_ttf::Font<'_>,
    tables: &Tables,
    info: &FaceShaping,
    mut glyphs: Vec<Glyph>,
    script: Script,
) -> Vec<Glyph> {
    // A font with no substitutions for the script still has its syllables
    // put in order.
    let (tag, listed) = match &tables.gsub {
        Some((tag, listed)) => (*tag, &listed[..]),
        None => (*b"DFLT", &[][..]),
    };
    let has = |feature: &[u8; 4]| listed.contains(feature);
    let plan = Plan {
        kannada: script == Script::Kannada,
        explicit_reph: script == Script::Telugu,
        old_spec: !matches!(tag[3], b'2' | b'3'),
        rphf: has(b"rphf"),
        pref: has(b"pref"),
    };
    let stage = |glyphs: Vec<Glyph>, features: &[([u8; 4], u32)]| {
        if features.iter().any(|(f, _)| has(f)) {
            substitute_glyphs(font, &glyphs, tag, features)
        } else {
            glyphs
        }
    };
    let would = |feature: [u8; 4], gids: &[u16]| {
        has(&feature) && would_substitute(font, info, tag, feature, gids)
    };
    glyphs = stage(glyphs, FIRST);
    // Which consonants the font gives a form below or after the base.
    let virama = match script {
        Script::Kannada => '\u{0CCD}',
        _ => '\u{0C4D}',
    };
    if let Some(virama) = font.glyph_index(virama).filter(|&g| g != 0) {
        for g in glyphs.iter_mut().filter(|g| g.pos == BASE_C) {
            let (before, after) = ([virama, g.gid], [g.gid, virama]);
            let either = |feature: &[u8; 4]| would(*feature, &before) || would(*feature, &after);
            g.pos = if either(b"blwf") || either(b"vatu") {
                BELOW_C
            } else if either(b"pstf") || either(b"pref") {
                POST_C
            } else {
                BASE_C
            };
        }
    }
    for_each_syllable(&mut glyphs, |syllable| {
        if !matches!(
            syllable[0].syllable & 0xF,
            SYMBOL_CLUSTER | NON_INDIC_CLUSTER
        ) {
            initial_reordering(syllable, &plan, &would);
        }
    });
    for feature in BASIC {
        glyphs = stage(glyphs, std::slice::from_ref(feature));
    }
    for_each_syllable(&mut glyphs, |syllable| final_reordering(syllable, &plan));
    glyphs
}

/// `f` on each syllable of `glyphs` (the glyphs of one syllable follow each
/// other).
fn for_each_syllable(glyphs: &mut [Glyph], mut f: impl FnMut(&mut [Glyph])) {
    let mut start = 0;
    while start < glyphs.len() {
        let syllable = glyphs[start].syllable;
        let end = glyphs[start..]
            .iter()
            .position(|g| g.syllable != syllable)
            .map_or(glyphs.len(), |n| start + n);
        f(&mut glyphs[start..end]);
        start = end;
    }
}

/// Whether the lookups of `feature` under `script` would substitute
/// `gids`, shaped alone: kept per face, by the glyphs asked about.
fn would_substitute(
    font: &oxideav_ttf::Font<'_>,
    info: &FaceShaping,
    script: [u8; 4],
    feature: [u8; 4],
    gids: &[u16],
) -> bool {
    let mut key = [u16::MAX; 3];
    key[..gids.len().min(3)].copy_from_slice(&gids[..gids.len().min(3)]);
    let mut cache = info.would.lock().unwrap_or_else(|e| e.into_inner());
    *cache.entry((script, feature, key)).or_insert_with(|| {
        let run: Vec<RunGlyph> = gids
            .iter()
            .enumerate()
            .map(|(i, &gid)| RunGlyph::new(gid, i as u32))
            .collect();
        let out = font.shape_glyphs(&run, &ShapeOptions::new(script).with_feature(feature));
        out.len() != gids.len() || out.iter().zip(gids).any(|(o, &g)| o.glyph_id != g)
    })
}

/// One syllable put in the order its glyphs are drawn, the features that
/// act at some positions masked to those positions
/// (`initial_reordering_consonant_syllable`).
fn initial_reordering(gl: &mut [Glyph], plan: &Plan, would: &impl Fn([u8; 4], &[u16]) -> bool) {
    let end = gl.len();
    // Kannada's RA, VIRAMA, ZWJ is taken for RA, ZWJ, VIRAMA, as Windows
    // takes it.
    if plan.kannada
        && end >= 3
        && is_one_of(&gl[0], &[RA])
        && is_one_of(&gl[1], &[H])
        && is_one_of(&gl[2], &[ZWJ])
    {
        gl.swap(1, 2);
    }
    // The base consonant: from the end, the first consonant with no form
    // below or after the base, else the first consonant after a reph.
    let mut base = end;
    let mut has_reph = false;
    let mut limit = 0;
    if plan.rphf
        && end >= 3
        && ((!plan.explicit_reph && !is_joiner(&gl[2])) || (plan.explicit_reph && gl[2].cat == ZWJ))
    {
        let ra_h = [gl[0].gid, gl[1].gid, gl[2].gid];
        if would(*b"rphf", &ra_h[..2]) || (plan.explicit_reph && would(*b"rphf", &ra_h)) {
            limit = 2;
            while limit < end && is_joiner(&gl[limit]) {
                limit += 1;
            }
            base = 0;
            has_reph = true;
        }
    }
    let mut i = end;
    let mut seen_below = false;
    loop {
        i -= 1;
        if is_consonant(&gl[i]) {
            if gl[i].pos != BELOW_C && (gl[i].pos != POST_C || seen_below) {
                base = i;
                break;
            }
            seen_below |= gl[i].pos == BELOW_C;
            base = i;
        } else if i > 0 && gl[i].cat == ZWJ && gl[i - 1].cat == H {
            // A ZWJ after a VIRAMA asks for a half form: the base is after.
            break;
        }
        if i <= limit {
            break;
        }
    }
    if has_reph && base == 0 && limit <= 2 {
        // No consonant after it: RA is the base, and no reph.
        has_reph = false;
    }
    for g in &mut gl[..base.min(end)] {
        g.pos = g.pos.min(PRE_C);
    }
    if base < end {
        gl[base].pos = BASE_C;
    }
    if has_reph {
        gl[0].pos = RA_TO_BECOME_REPH;
    }
    // The first spec's fonts want the VIRAMA after the base's last
    // consonant.
    if plan.old_spec
        && let Some(i) = (base + 1..end).find(|&i| gl[i].cat == H)
    {
        let mut j = end - 1;
        while j > i && !(is_consonant(&gl[j]) || (plan.kannada && gl[j].cat == H)) {
            j -= 1;
        }
        if gl[j].cat != H && j > i {
            gl[i..=j].rotate_left(1);
        }
    }
    // Marks and joiners go with what is before them.
    let mut last = START;
    for i in 0..end {
        if matches!(gl[i].cat, ZWJ | ZWNJ | N | RS | CM | H) {
            gl[i].pos = last;
            if gl[i].cat == H
                && gl[i].pos == PRE_M
                && let Some(j) = (1..=i).rev().find(|&j| gl[j - 1].pos != PRE_M)
            {
                gl[i].pos = gl[j - 1].pos;
            }
        } else if gl[i].pos != SMVD {
            if gl[i].cat == MPST && i > 0 && gl[i - 1].cat == SM {
                gl[i - 1].pos = gl[i].pos;
            }
            last = gl[i].pos;
        }
    }
    // A consonant after the base takes what is between it and the
    // consonant or vowel sign before.
    let mut last = base;
    for i in base + 1..end {
        if is_consonant(&gl[i]) {
            for j in last + 1..i {
                if gl[j].pos < SMVD {
                    gl[j].pos = gl[i].pos;
                }
            }
            last = i;
        } else if matches!(gl[i].cat, M | MPST) {
            last = i;
        }
    }
    gl.sort_by_key(|g| g.pos);
    let base = gl.iter().position(|g| g.pos == BASE_C).unwrap_or(end);
    // The features that act at some positions.
    for g in gl.iter_mut().take_while(|g| g.pos == RA_TO_BECOME_REPH) {
        g.mask |= RPHF;
    }
    for g in &mut gl[..base] {
        g.mask |= HALF;
    }
    for g in gl.iter_mut().skip(base + 1) {
        g.mask |= BLWF | ABVF | PSTF;
    }
    if plan.pref && base + 2 < end {
        for i in base + 1..end - 1 {
            if would(*b"pref", &[gl[i].gid, gl[i + 1].gid]) {
                gl[i].mask |= PREF;
                gl[i + 1].mask |= PREF;
                break;
            }
        }
    }
    // A ZWNJ keeps the consonants before it from taking half forms.
    for i in 1..end {
        if is_joiner(&gl[i]) {
            let non_joiner = gl[i].cat == ZWNJ;
            let mut j = i;
            loop {
                j -= 1;
                if non_joiner {
                    gl[j].mask &= !HALF;
                }
                if j == 0 || is_consonant(&gl[j]) {
                    break;
                }
            }
        }
    }
}

/// One syllable after the basic features: a reph moved to the end, after
/// the consonants after the base, and a pre-base form before the base
/// (`final_reordering_syllable_indic`). Neither script has a vowel sign
/// drawn before its consonant to move.
fn final_reordering(gl: &mut [Glyph], plan: &Plan) {
    let end = gl.len();
    let mut try_pref = plan.pref;
    let mut base = 0;
    while base < end {
        if gl[base].pos >= BASE_C {
            if try_pref && base + 1 < end {
                if let Some(i) = (base + 1..end).find(|&i| gl[i].mask & PREF != 0)
                    && !gl[i].ligated
                {
                    base = i;
                    while base < end && is_halant(&gl[base]) {
                        base += 1;
                    }
                    if base < end {
                        gl[base].pos = BASE_C;
                    }
                    try_pref = false;
                }
                if base == end {
                    break;
                }
            }
            if base > 0 && gl[base].pos > BASE_C {
                base -= 1;
            }
            break;
        }
        base += 1;
    }
    if base == end && base > 0 && is_one_of(&gl[base - 1], &[ZWJ]) {
        base -= 1;
    }
    if base < end {
        while base > 0 && is_one_of(&gl[base], &[N, H]) {
            base -= 1;
        }
    }
    // The reph, where it ligated, goes after the consonants after the
    // base: after a VIRAMA left between it and the base, else at the end
    // of the syllable, before its syllable modifiers (and before a final
    // VIRAMA that follows a vowel sign).
    if end > 1 && gl[0].pos == RA_TO_BECOME_REPH && ((gl[0].cat == REPHA) ^ gl[0].ligated) {
        let mut to = 1;
        while to < base && !is_halant(&gl[to]) {
            to += 1;
        }
        if to < base && is_halant(&gl[to]) {
            if to + 1 < base && is_joiner(&gl[to + 1]) {
                to += 1;
            }
        } else {
            to = end - 1;
            while to > 0 && gl[to].pos == SMVD {
                to -= 1;
            }
            if is_halant(&gl[to]) {
                let mut i = base + 1;
                while i < to {
                    if matches!(gl[i].cat, M | MPST) {
                        to -= 1;
                    }
                    i += 1;
                }
            }
        }
        gl[..=to].rotate_left(1);
        if base > 0 && base <= to {
            base -= 1;
        }
    }
    // A pre-base form that ligated goes before the base.
    if try_pref
        && base + 1 < end
        && let Some(i) = (base + 1..end).find(|&i| gl[i].mask & PREF != 0)
        && gl[i].ligated
    {
        let mut to = base;
        while to > 0 && !is_one_of(&gl[to - 1], &[M, MPST, H]) {
            to -= 1;
        }
        if to > 0 && is_halant(&gl[to - 1]) && to < end && is_joiner(&gl[to]) {
            to += 1;
        }
        gl[to..=i].rotate_right(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cats(text: &str) -> Vec<u8> {
        text.chars().map(|c| props(c).0).collect()
    }

    #[test]
    fn vowel_signs_go_after_the_base() {
        // Telugu E, EE, AI and Kannada I, E: above the consonant, after it
        // in the order the font is given.
        for c in ['\u{0C46}', '\u{0C47}', '\u{0C48}', '\u{0CBF}', '\u{0CC6}'] {
            assert_eq!(props(c), (M, BEFORE_SUB), "{c:?}");
        }
        // Kannada's vowel sign R and its length marks go after the
        // consonants stacked under the base.
        assert_eq!(props('\u{0CC3}'), (M, AFTER_SUB));
        assert_eq!(props('\u{0CD5}'), (M, AFTER_SUB));
        assert_eq!(props('\u{0C30}'), (RA, BASE_C));
        assert_eq!(props('\u{0C4D}').0, H);
        assert_eq!(props('\u{0C02}'), (SM, SMVD));
    }

    #[test]
    fn syllables_are_cut_as_harfbuzz_cuts_them() {
        // న మ స్కా రం
        let ends: Vec<(usize, u32)> = syllables(&cats("నమస్కారం"));
        assert_eq!(
            ends,
            [
                (1, CONSONANT_SYLLABLE),
                (2, CONSONANT_SYLLABLE),
                (6, CONSONANT_SYLLABLE),
                (8, CONSONANT_SYLLABLE)
            ]
        );
        // A vowel, a space, and a vowel sign with nothing to sit on.
        let ends = syllables(&cats("ಅ ಿ"));
        assert_eq!(
            ends,
            [
                (1, VOWEL_SYLLABLE),
                (2, NON_INDIC_CLUSTER),
                (3, BROKEN_CLUSTER)
            ]
        );
    }

    /// `text`'s characters as one syllable's glyphs, each glyph's id its
    /// character's index.
    fn syllable(text: &str) -> Vec<Glyph> {
        text.chars()
            .enumerate()
            .map(|(i, c)| {
                let (cat, pos) = props(c);
                Glyph {
                    gid: i as u16,
                    from: i as u32,
                    cat,
                    pos,
                    ..Glyph::default()
                }
            })
            .collect()
    }

    fn order(glyphs: &[Glyph]) -> Vec<u32> {
        glyphs.iter().map(|g| g.from).collect()
    }

    const TELUGU: Plan = Plan {
        kannada: false,
        explicit_reph: true,
        old_spec: false,
        rphf: true,
        pref: false,
    };

    const KANNADA: Plan = Plan {
        kannada: true,
        explicit_reph: false,
        ..TELUGU
    };

    /// స్కా: the vowel sign AA goes after SA, the base, and before the KA
    /// stacked under it (whose form the font gives below the base), with its
    /// VIRAMA; the masks say which glyphs `blwf` acts on.
    #[test]
    fn a_vowel_sign_goes_between_the_base_and_the_consonants_under_it() {
        let mut gl = syllable("స్కా");
        gl[2].pos = BELOW_C;
        initial_reordering(&mut gl, &TELUGU, &|_, _| false);
        assert_eq!(order(&gl), [0, 3, 1, 2]);
        assert_eq!(gl[0].mask, 0, "the base");
        assert!(gl[1..].iter().all(|g| g.mask & BLWF != 0));
        // Kannada's vowel sign I (above) goes there too, not before the
        // consonant.
        let mut gl = syllable("ಕಿ");
        initial_reordering(&mut gl, &KANNADA, &|_, _| false);
        assert_eq!(order(&gl), [0, 1]);
    }

    /// Kannada's RA, VIRAMA before a consonant is a reph where the font forms
    /// one: kept first, masked for `rphf`, and once formed moved to the end
    /// of the syllable. Telugu's only with a ZWJ after the VIRAMA.
    #[test]
    fn a_reph_is_formed_first_and_moved_to_the_end() {
        let mut gl = syllable("ರ್ಮಾ");
        let would = |feature: [u8; 4], gids: &[u16]| &feature == b"rphf" && gids == [0, 1];
        initial_reordering(&mut gl, &KANNADA, &would);
        assert_eq!(order(&gl), [0, 1, 2, 3]);
        assert_eq!((gl[0].pos, gl[0].mask & RPHF), (RA_TO_BECOME_REPH, RPHF));
        // `rphf` ligates RA and VIRAMA.
        gl.remove(1);
        gl[0].ligated = true;
        final_reordering(&mut gl, &KANNADA);
        assert_eq!(order(&gl), [2, 3, 0]);
        // Telugu: no ZWJ, no reph.
        let mut gl = syllable("ర్మ");
        initial_reordering(&mut gl, &TELUGU, &would);
        assert_ne!(gl[0].pos, RA_TO_BECOME_REPH);
    }

    #[test]
    fn two_part_vowel_signs_split_where_the_font_has_the_parts() {
        let mut out = Vec::new();
        assert!(decompose('\u{0CCB}', &mut |_| true, &mut out));
        assert_eq!(out, ['\u{0CC6}', '\u{0CC2}', '\u{0CD5}']);
        out.clear();
        // Without O's first parts: O and the length mark.
        assert!(decompose('\u{0CCB}', &mut |c| c != '\u{0CC6}', &mut out));
        assert_eq!(out, ['\u{0CCA}', '\u{0CD5}']);
        out.clear();
        assert!(!decompose('\u{0C48}', &mut |c| c != '\u{0C56}', &mut out));
        assert!(out.is_empty());
    }
}
