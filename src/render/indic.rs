//! The Indic scripts (Devanagari, Bengali, Gurmukhi, Gujarati, Oriya,
//! Tamil, Telugu, Kannada, Malayalam), shaped as HarfBuzz's Indic shaper
//! shapes them (`hb-ot-shaper-indic.cc`): text cut into syllables, each
//! syllable's characters put in the order the font's lookups expect (the
//! base consonant found, the vowel signs drawn before it moved before the
//! syllable, the others after it, a reph kept at the start), the positional
//! features applied one at a time to the glyphs at their positions, then
//! the vowel sign drawn before moved back after the half forms, the reph
//! moved to where its script draws it, and the presentation forms applied
//! last (with `init` on a vowel sign drawn first at the start of a word).
//!
//! A character's category and position are HarfBuzz's (its
//! `gen-indic-table.py` over Unicode's `IndicSyllabicCategory.txt` and
//! `IndicPositionalCategory.txt`, which `intl` keeps, with its overrides),
//! the syllables those of its Ragel machine
//! (`hb-ot-shaper-indic-machine.rl`), each script's virama, reph and
//! below-base forms its `indic_configs`. Each feature applies to each
//! syllable on its own, as HarfBuzz applies them, but the ligatures on by
//! default. A syllable of more than 64 characters is shaped in pieces of
//! 64, as HarfBuzz 15.2 shapes it (see [`super::pieces`]).

use super::{FaceShaping, Glyph, Tables, for_each_syllable, substitute_glyphs};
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
pub(super) const REPHA: u8 = 14;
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
const BEFORE_POST: u8 = 10;
const POST_C: u8 = 11;
const AFTER_POST: u8 = 12;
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

/// The presentation forms, applied together after the reph is put in its
/// place, each syllable on its own, as HarfBuzz applies them: a halant
/// form of a consonant takes no VIRAMA of the next syllable, over a vowel
/// sign its lookup steps over.
const PRESENTATION: &[([u8; 4], u32)] = &[
    (*b"init", INIT),
    (*b"pres", 0),
    (*b"abvs", 0),
    (*b"blws", 0),
    (*b"psts", 0),
    (*b"haln", 0),
];

/// The ligatures on by default, but `liga`, which HarfBuzz turns off for
/// these scripts, applied to the whole run after the presentation forms
/// (HarfBuzz applies both at once, a lookup at a time in the font's order,
/// which in Noto's fonts but a few lookups gives the same). The caller
/// applies them, with the positioning.
pub(super) const LAST: &[([u8; 4], u32)] =
    &[(*b"rlig", 0), (*b"calt", 0), (*b"clig", 0), (*b"rclt", 0)];

/// Whether `script` is shaped here.
pub(super) fn shapes(script: Script) -> bool {
    config(script).is_some()
}

/// How a script's reph is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RephMode {
    /// RA, VIRAMA.
    Implicit,
    /// RA, VIRAMA, ZWJ (Telugu).
    Explicit,
    /// A character of its own, in the order it is read (Malayalam's DOT
    /// REPH).
    Logical,
}

/// What differs between the scripts (HarfBuzz's `indic_configs`).
#[derive(Clone, Copy, Debug)]
struct Config {
    virama: char,
    /// Where the reph goes, once formed: a position.
    reph_pos: u8,
    reph_mode: RephMode,
    /// Whether `blwf` acts on the consonants before the base too.
    blwf_before_base: bool,
}

fn config(script: Script) -> Option<Config> {
    let (virama, reph_pos, reph_mode, blwf_before_base) = match script {
        Script::Devanagari => ('\u{094D}', BEFORE_POST, RephMode::Implicit, true),
        Script::Bengali => ('\u{09CD}', AFTER_SUB, RephMode::Implicit, true),
        Script::Gurmukhi => ('\u{0A4D}', BEFORE_SUB, RephMode::Implicit, true),
        Script::Gujarati => ('\u{0ACD}', BEFORE_POST, RephMode::Implicit, true),
        Script::Oriya => ('\u{0B4D}', AFTER_MAIN, RephMode::Implicit, true),
        Script::Tamil => ('\u{0BCD}', AFTER_POST, RephMode::Implicit, true),
        Script::Telugu => ('\u{0C4D}', AFTER_POST, RephMode::Explicit, false),
        Script::Kannada => ('\u{0CCD}', AFTER_POST, RephMode::Implicit, false),
        Script::Malayalam => ('\u{0D4D}', AFTER_MAIN, RephMode::Logical, true),
        _ => return None,
    };
    Some(Config {
        virama,
        reph_pos,
        reph_mode,
        blwf_before_base,
    })
}

/// The category and position of `c` in an Indic syllable.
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
    // HarfBuzz's own (its `category_overrides`).
    cat = match c {
        '\u{0930}' | '\u{09B0}' | '\u{09F0}' | '\u{0A30}' | '\u{0AB0}' | '\u{0B30}'
        | '\u{0BB0}' | '\u{0C30}' | '\u{0CB0}' | '\u{0D30}' => RA,
        '\u{0953}' | '\u{0954}' | '\u{0CF3}' => SM,
        '\u{0A40}' => MPST,
        '\u{0A51}' => M,
        '\u{0A72}' | '\u{0A73}' => C,
        '\u{0AFB}' | '\u{0B55}' => N,
        '\u{09FC}' | '\u{0C80}' | '\u{0D04}' => PLACEHOLDER,
        '\u{2015}' | '\u{2022}' | '\u{25FB}'..='\u{25FE}' => PLACEHOLDER,
        '\u{0CF1}' | '\u{0CF2}' => CS,
        '\u{1CE2}'..='\u{1CE8}' | '\u{1CED}' => A,
        '\u{1CE9}'..='\u{1CEC}' | '\u{1CEE}'..='\u{1CF1}' | '\u{A8F2}'..='\u{A8F7}' => SYMBOL,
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
        // Gurmukhi's UDAAT goes where a consonant below would, Oriya's
        // CANDRABINDU where a vowel sign above would.
        M if c == '\u{0A51}' => BELOW_C,
        SM if c == '\u{0B01}' => BEFORE_SUB,
        C | CS | RA | CM | V | PLACEHOLDER | DOTTED_CIRCLE => BASE_C,
        M | MPST => matra_position(c, side),
        SM | SMPST | A | SYMBOL => SMVD,
        RS | H => side,
        _ => END,
    };
    (cat, pos)
}

/// Where a vowel sign written on `side` of its consonant goes, by script
/// (HarfBuzz's `matra_position_indic`): one written on the left before the
/// syllable, the others after the base, the consonants below it or those
/// after it.
fn matra_position(c: char, side: u8) -> u8 {
    let u = c as u32;
    let (deva, beng, guru, gujr, orya, taml, telu, knda, mlym) = (
        0x0900, 0x0980, 0x0A00, 0x0A80, 0x0B00, 0x0B80, 0x0C00, 0x0C80, 0x0D00,
    );
    let block = u & !0x7F;
    match side {
        PRE_C => PRE_M,
        POST_C => match block {
            b if b == deva => AFTER_SUB,
            b if [beng, guru, gujr, orya, taml, mlym].contains(&b) => AFTER_POST,
            b if b == telu && u <= 0x0C42 => BEFORE_SUB,
            b if b == knda && !(0x0CC3..=0x0CD6).contains(&u) => BEFORE_SUB,
            _ => AFTER_SUB,
        },
        ABOVE_C => match block {
            b if b == guru => AFTER_POST,
            b if b == orya => AFTER_MAIN,
            b if b == telu || b == knda => BEFORE_SUB,
            _ => AFTER_SUB,
        },
        BELOW_C => match block {
            b if [guru, gujr, taml, mlym].contains(&b) => AFTER_POST,
            b if b == telu || b == knda => BEFORE_SUB,
            _ => AFTER_SUB,
        },
        side => side,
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
    script: Script,
    config: Config,
    /// The font's script tag is the first Indic spec's (`deva`, `knda` …).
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

/// The glyphs of `glyphs` substituted for a run of an Indic script in
/// `font` (`glyphs` carrying each character's [props] and syllable, see
/// [`syllables`]; `chars` the characters they come from), all but the
/// [`LAST`] features.
pub(super) fn shape(
    font: &oxideav_ttf::Font<'_>,
    tables: &Tables,
    info: &FaceShaping,
    mut glyphs: Vec<Glyph>,
    script: Script,
    chars: &[char],
) -> Vec<Glyph> {
    let Some(config) = config(script) else {
        return glyphs;
    };
    // A font with no substitutions for the script still has its syllables
    // put in order.
    let (tag, listed) = match &tables.gsub {
        Some((tag, listed)) => (*tag, &listed[..]),
        None => (*b"DFLT", &[][..]),
    };
    let has = |feature: &[u8; 4]| listed.contains(feature);
    let plan = Plan {
        script,
        config,
        old_spec: !matches!(tag[3], b'2' | b'3'),
        rphf: has(b"rphf"),
        pref: has(b"pref"),
    };
    let stage = |glyphs: Vec<Glyph>, features: &[([u8; 4], u32)]| {
        if features.iter().any(|(f, _)| has(f)) {
            substitute_syllables(font, &glyphs, tag, features)
        } else {
            glyphs
        }
    };
    let would = |feature: [u8; 4], gids: &[u16]| {
        has(&feature) && would_substitute(font, info, tag, feature, gids)
    };
    glyphs = stage(glyphs, FIRST);
    // Which consonants the font gives a form below or after the base.
    if let Some(virama) = font.glyph_index(config.virama).filter(|&g| g != 0) {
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
    // A syllable its dotted circle (or `locl`, `ccmp`) made longer than
    // HarfBuzz takes one is cut again, so that the basic features and the
    // final reordering see the pieces the initial reordering does.
    super::cut_syllables(&mut glyphs);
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
    // A syllable starts a word after a glyph of no letter or mark (a
    // dotted circle the syllable before was reordered to end with), as
    // HarfBuzz tells; the first one where its character does.
    let mut after: Option<bool> = None;
    for_each_syllable(&mut glyphs, |syllable| {
        if let Some(letter) = after {
            syllable.iter_mut().for_each(|g| g.word_start = !letter);
        }
        final_reordering(syllable, &plan);
        after = syllable
            .last()
            .map(|g| super::in_word(chars[g.from as usize]));
    });
    match PRESENTATION.iter().any(|(f, _)| has(f)) {
        true => each_syllable(font, &glyphs, tag, PRESENTATION),
        false => glyphs,
    }
}

/// `glyphs` after the lookups of `features` (see [`substitute_glyphs`]),
/// each syllable on its own, as HarfBuzz applies the features it applies
/// per syllable (`F_PER_SYLLABLE`: the Indic and Khmer shapers' `locl`,
/// `ccmp` and positional features): a ligature takes no glyph of another
/// syllable, so a VIRAMA that ends one and the RA that starts the next
/// form no RA below. Over the whole run at once where no glyph of a
/// syllable is gone but after a ligature of its own (see
/// [`super::substitute_glyphs_in`]): one stage over each syllable costs
/// half again as much.
pub(super) fn substitute_syllables(
    font: &oxideav_ttf::Font<'_>,
    glyphs: &[Glyph],
    script: [u8; 4],
    features: &[([u8; 4], u32)],
) -> Vec<Glyph> {
    match super::substitute_glyphs_in(font, glyphs, script, features, true) {
        Some(out) => out,
        None => each_syllable(font, glyphs, script, features),
    }
}

/// `glyphs` after the lookups of `features`, each syllable on its own.
fn each_syllable(
    font: &oxideav_ttf::Font<'_>,
    glyphs: &[Glyph],
    script: [u8; 4],
    features: &[([u8; 4], u32)],
) -> Vec<Glyph> {
    let mut out = Vec::with_capacity(glyphs.len());
    for syllable in glyphs.chunk_by(|a, b| a.syllable == b.syllable) {
        out.extend(substitute_glyphs(font, syllable, script, features));
    }
    out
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
    let kannada = plan.script == Script::Kannada;
    // Kannada's RA, VIRAMA, ZWJ is taken for RA, ZWJ, VIRAMA, as Windows
    // takes it.
    if kannada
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
    let mode = plan.config.reph_mode;
    if plan.rphf
        && end >= 3
        && ((mode == RephMode::Implicit && !is_joiner(&gl[2]))
            || (mode == RephMode::Explicit && gl[2].cat == ZWJ))
    {
        let ra_h = [gl[0].gid, gl[1].gid, gl[2].gid];
        if would(*b"rphf", &ra_h[..2]) || (mode == RephMode::Explicit && would(*b"rphf", &ra_h)) {
            limit = 2;
            while limit < end && is_joiner(&gl[limit]) {
                limit += 1;
            }
            base = 0;
            has_reph = true;
        }
    } else if mode == RephMode::Logical && gl[0].cat == REPHA {
        limit = 1;
        while limit < end && is_joiner(&gl[limit]) {
            limit += 1;
        }
        base = 0;
        has_reph = true;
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
        while j > i && !(is_consonant(&gl[j]) || (kannada && gl[j].cat == H)) {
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
    // The base again; vowel signs written before it, more than one, in the
    // order they are read.
    let mut base = end;
    let (mut first_left, mut last_left) = (end, end);
    for (i, g) in gl.iter().enumerate() {
        if g.pos == BASE_C {
            base = i;
            break;
        } else if g.pos == PRE_M {
            first_left = first_left.min(i);
            last_left = i;
        }
    }
    if first_left < last_left {
        gl[first_left..=last_left].reverse();
        let mut i = first_left;
        for j in first_left..=last_left {
            if matches!(gl[j].cat, M | MPST) {
                gl[i..=j].reverse();
                i = j + 1;
            }
        }
    }
    // The features that act at some positions.
    for g in gl.iter_mut().take_while(|g| g.pos == RA_TO_BECOME_REPH) {
        g.mask |= RPHF;
    }
    let before_base = if !plan.old_spec && plan.config.blwf_before_base {
        HALF | BLWF
    } else {
        HALF
    };
    for g in &mut gl[..base] {
        g.mask |= before_base;
    }
    for g in gl.iter_mut().skip(base + 1) {
        g.mask |= BLWF | ABVF | PSTF;
    }
    // The first spec's Devanagari fonts draw a RA, VIRAMA before the base
    // below it (but before a ZWJ, which asks for the eyelash RA).
    if plan.old_spec && plan.script == Script::Devanagari {
        for i in 0..base.saturating_sub(1) {
            if gl[i].cat == RA && gl[i + 1].cat == H && (i + 2 == base || gl[i + 2].cat != ZWJ) {
                gl[i].mask |= BLWF;
                gl[i + 1].mask |= BLWF;
            }
        }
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

/// One syllable after the basic features (`final_reordering_syllable_indic`):
/// a vowel sign drawn before the base moved after the half forms before it,
/// a reph moved to where the script draws it, a pre-base form before the
/// base, and `init` asked of a vowel sign drawn first at the start of a
/// word.
fn final_reordering(gl: &mut [Glyph], plan: &Plan) {
    let end = gl.len();
    // Malayalam and Tamil have no half forms: a vowel sign goes before the
    // base, after the chillus and viramas the font formed.
    let no_half = matches!(plan.script, Script::Malayalam | Script::Tamil);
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
            // Malayalam: past the consonants below the base the font gave
            // no form to.
            if plan.script == Script::Malayalam {
                let mut i = base + 1;
                while i < end {
                    while i < end && is_joiner(&gl[i]) {
                        i += 1;
                    }
                    if i == end || !is_halant(&gl[i]) {
                        break;
                    }
                    i += 1;
                    while i < end && is_joiner(&gl[i]) {
                        i += 1;
                    }
                    if i < end && is_consonant(&gl[i]) && gl[i].pos == BELOW_C {
                        base = i;
                        gl[base].pos = BASE_C;
                    }
                    i += 1;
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
    // A vowel sign drawn before the base: after the last VIRAMA left before
    // the base (the half forms the font formed are before it), not one a
    // ZWJ follows.
    if end > 1 && base > 0 {
        let mut to = if base == end { base - 2 } else { base - 1 };
        if !no_half {
            loop {
                while to > 0 && !is_one_of(&gl[to], &[M, MPST, H]) {
                    to -= 1;
                }
                if is_halant(&gl[to]) && gl[to].pos != PRE_M {
                    if to + 1 < end && gl[to + 1].cat == ZWJ && to > 0 {
                        to -= 1;
                        continue;
                    }
                } else {
                    to = 0;
                }
                break;
            }
        }
        if to > 0 && gl[to].pos != PRE_M {
            for i in (1..=to).rev() {
                if gl[i - 1].pos == PRE_M {
                    let from = i - 1;
                    if from < base && base <= to {
                        base -= 1;
                    }
                    gl[from..=to].rotate_left(1);
                    to -= 1;
                }
            }
        }
    }
    // The reph, where it ligated (or Malayalam's DOT REPH, where it
    // didn't).
    if end > 1 && gl[0].pos == RA_TO_BECOME_REPH && ((gl[0].cat == REPHA) ^ gl[0].ligated) {
        // After the first VIRAMA left between it and the base.
        let after_virama = |gl: &[Glyph]| {
            let mut to = 1;
            while to < base && !is_halant(&gl[to]) {
                to += 1;
            }
            (to < base && is_halant(&gl[to]))
                .then(|| to + usize::from(to + 1 < base && is_joiner(&gl[to + 1])))
        };
        let reph_pos = plan.config.reph_pos;
        let mut to = if reph_pos == AFTER_POST {
            None
        } else {
            after_virama(gl)
        };
        // After the main consonant and what goes with it.
        if to.is_none() && reph_pos == AFTER_MAIN {
            let mut at = base;
            while at + 1 < end && gl[at + 1].pos <= AFTER_MAIN {
                at += 1;
            }
            to = (at < end).then_some(at);
        }
        // Before the first post-base consonant, vowel sign or modifier.
        if to.is_none() && reph_pos == AFTER_SUB {
            let mut at = base;
            while at + 1 < end && !matches!(gl[at + 1].pos, POST_C | AFTER_POST | SMVD) {
                at += 1;
            }
            to = (at < end).then_some(at);
        }
        let to = to.or_else(|| after_virama(gl)).unwrap_or_else(|| {
            // The end of the syllable, before its modifiers (and before a
            // VIRAMA after a vowel sign).
            let mut to = end - 1;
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
            to
        });
        gl[..=to].rotate_left(1);
        if base > 0 && base <= to {
            base -= 1;
        }
    }
    // A pre-base form that ligated goes before the base, after a VIRAMA
    // left there.
    if try_pref
        && base + 1 < end
        && let Some(i) = (base + 1..end).find(|&i| gl[i].mask & PREF != 0)
        && gl[i].ligated
    {
        let mut to = base;
        if !no_half {
            while to > 0 && !is_one_of(&gl[to - 1], &[M, MPST, H]) {
                to -= 1;
            }
        }
        if to > 0 && is_halant(&gl[to - 1]) && to < end && is_joiner(&gl[to]) {
            to += 1;
        }
        gl[to..=i].rotate_right(1);
    }
    // A vowel sign drawn first, at the start of a word, takes its initial
    // form.
    if gl[0].pos == PRE_M && gl[0].word_start {
        gl[0].mask |= INIT;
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

    /// HarfBuzz gives some characters other categories than Unicode's (its
    /// `category_overrides`): Bengali's VEDIC ANUSVARA and the bullet are
    /// placeholders, Gurmukhi's IRI and URA consonants, its UDAAT a vowel
    /// sign below, its II drawn after, the Vedic signs cantillation marks
    /// or symbols.
    #[test]
    fn categories_are_harfbuzzs() {
        assert_eq!(props('\u{09FC}'), (PLACEHOLDER, BASE_C));
        assert_eq!(props('\u{2022}'), (PLACEHOLDER, BASE_C));
        assert_eq!(props('\u{0A72}'), (C, BASE_C));
        assert_eq!(props('\u{0A51}'), (M, BELOW_C));
        assert_eq!(props('\u{0A40}'), (MPST, AFTER_POST));
        assert_eq!(props('\u{0CF2}'), (CS, BASE_C));
        assert_eq!(props('\u{0CF3}'), (SM, SMVD));
        assert_eq!(props('\u{1CE2}'), (A, SMVD));
        assert_eq!(props('\u{1CEF}'), (SYMBOL, SMVD));
        assert_eq!(props('\u{A8F2}'), (SYMBOL, SMVD));
        assert_eq!(props('\u{0B01}'), (SM, BEFORE_SUB));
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

    fn plan(script: Script) -> Plan {
        Plan {
            script,
            config: config(script).unwrap(),
            old_spec: false,
            rphf: true,
            pref: false,
        }
    }

    /// స్కా: the vowel sign AA goes after SA, the base, and before the KA
    /// stacked under it (whose form the font gives below the base), with its
    /// VIRAMA; the masks say which glyphs `blwf` acts on.
    #[test]
    fn a_vowel_sign_goes_between_the_base_and_the_consonants_under_it() {
        let mut gl = syllable("స్కా");
        gl[2].pos = BELOW_C;
        initial_reordering(&mut gl, &plan(Script::Telugu), &|_, _| false);
        assert_eq!(order(&gl), [0, 3, 1, 2]);
        assert_eq!(gl[0].mask, 0, "the base");
        assert!(gl[1..].iter().all(|g| g.mask & BLWF != 0));
        // Kannada's vowel sign I (above) goes there too, not before the
        // consonant.
        let mut gl = syllable("ಕಿ");
        initial_reordering(&mut gl, &plan(Script::Kannada), &|_, _| false);
        assert_eq!(order(&gl), [0, 1]);
    }

    /// Kannada's RA, VIRAMA before a consonant is a reph where the font forms
    /// one: kept first, masked for `rphf`, and once formed moved to the end
    /// of the syllable. Telugu's only with a ZWJ after the VIRAMA.
    #[test]
    fn a_reph_is_formed_first_and_moved_to_the_end() {
        let mut gl = syllable("ರ್ಮಾ");
        let would = |feature: [u8; 4], gids: &[u16]| &feature == b"rphf" && gids == [0, 1];
        initial_reordering(&mut gl, &plan(Script::Kannada), &would);
        assert_eq!(order(&gl), [0, 1, 2, 3]);
        assert_eq!((gl[0].pos, gl[0].mask & RPHF), (RA_TO_BECOME_REPH, RPHF));
        // `rphf` ligates RA and VIRAMA.
        gl.remove(1);
        gl[0].ligated = true;
        final_reordering(&mut gl, &plan(Script::Kannada));
        assert_eq!(order(&gl), [2, 3, 0]);
        // Telugu: no ZWJ, no reph.
        let mut gl = syllable("ర్మ");
        initial_reordering(&mut gl, &plan(Script::Telugu), &would);
        assert_ne!(gl[0].pos, RA_TO_BECOME_REPH);
    }

    /// `glyphs` with the one at `at` taken as a ligature of it and the next
    /// (as `rphf` or `half` forms one).
    fn ligate(mut gl: Vec<Glyph>, at: usize) -> Vec<Glyph> {
        gl.remove(at + 1);
        gl[at].ligated = true;
        gl
    }

    /// Devanagari's reph goes after the consonant it is drawn over (कर्म's
    /// र्म: MA, then the reph), as in Kannada; Malayalam's DOT REPH, written
    /// on its own and not formed by a ligature, after the consonant too.
    #[test]
    fn a_reph_goes_where_its_script_draws_it() {
        let rphf = |feature: [u8; 4], gids: &[u16]| &feature == b"rphf" && gids == [0, 1];
        let mut gl = syllable("र्म");
        initial_reordering(&mut gl, &plan(Script::Devanagari), &rphf);
        assert_eq!(gl[0].pos, RA_TO_BECOME_REPH);
        let mut gl = ligate(gl, 0);
        final_reordering(&mut gl, &plan(Script::Devanagari));
        assert_eq!(order(&gl), [2, 0]);
        let mut gl = syllable("\u{D4E}\u{D15}");
        initial_reordering(&mut gl, &plan(Script::Malayalam), &|_, _| false);
        assert_eq!(gl[0].pos, RA_TO_BECOME_REPH);
        final_reordering(&mut gl, &plan(Script::Malayalam));
        assert_eq!(order(&gl), [1, 0]);
    }

    /// A vowel sign drawn before its consonant goes before the syllable,
    /// then back after a VIRAMA the font left visible (स्ति: SA, VIRAMA, I,
    /// TA), and stays first where the font formed a half form; at the start
    /// of a word it takes `init` (Bengali's কে), elsewhere not.
    #[test]
    fn a_vowel_sign_drawn_before_goes_after_the_half_forms() {
        let mut gl = syllable("स्ति");
        initial_reordering(&mut gl, &plan(Script::Devanagari), &|_, _| false);
        assert_eq!(order(&gl), [3, 0, 1, 2]);
        let half = ligate(gl.clone(), 1);
        let mut visible = gl;
        final_reordering(&mut visible, &plan(Script::Devanagari));
        assert_eq!(order(&visible), [0, 1, 3, 2]);
        let mut half = half;
        final_reordering(&mut half, &plan(Script::Devanagari));
        assert_eq!(order(&half), [3, 0, 2]);
        for word_start in [true, false] {
            let mut gl = syllable("কে");
            gl.iter_mut().for_each(|g| g.word_start = word_start);
            initial_reordering(&mut gl, &plan(Script::Bengali), &|_, _| false);
            final_reordering(&mut gl, &plan(Script::Bengali));
            assert_eq!(order(&gl), [1, 0]);
            assert_eq!(gl[0].mask & INIT != 0, word_start);
        }
    }

    #[test]
    fn each_script_has_its_ra_and_vowel_sign_positions() {
        for ra in [
            '\u{930}', '\u{9B0}', '\u{A30}', '\u{AB0}', '\u{B30}', '\u{BB0}', '\u{D30}',
        ] {
            assert_eq!(props(ra), (RA, BASE_C), "{ra:?}");
        }
        assert_eq!(props('\u{93F}'), (M, PRE_M), "Devanagari I");
        assert_eq!(props('\u{940}'), (M, AFTER_SUB), "Devanagari II");
        assert_eq!(props('\u{9BE}'), (M, AFTER_POST), "Bengali AA");
        assert_eq!(props('\u{D4E}').0, REPHA, "Malayalam DOT REPH");
    }

    /// `n` of `s`.
    fn times(s: &str, n: usize) -> String {
        s.repeat(n)
    }

    /// `n` glyphs `gid`.
    fn run(gid: u16, n: usize) -> Vec<u16> {
        vec![gid; n]
    }

    /// A syllable of more than 64 characters is cut into pieces of 64, as
    /// HarfBuzz 15.2 cuts it (8.3 doesn't): each piece of a syllable with
    /// no base gets a dotted circle (glyph 1); a piece its circle made 65
    /// long is reordered as two, so the vowel sign I (glyph 2) left over
    /// stays after the circle the others went before; and `ccmp`, applied
    /// per syllable, forms no ligature (glyph 1 too) across pieces.
    #[test]
    fn a_long_syllable_is_shaped_in_pieces_as_harfbuzz_15_2_shapes_it() {
        use crate::render::shaping::tests::{font, ids, layout_table, ligature};
        let deva = font(['\u{25CC}', '\u{93F}'], Vec::new());
        let want = [run(2, 63), vec![1, 2], run(2, 6), vec![1]].concat();
        assert_eq!(ids(&deva, &times("\u{93F}", 70)), want);
        // KA (missing, glyph 0), 70 I: pieces of KA and 63, and of 7.
        let gsub = layout_table(b"dev2", &[(b"ccmp", 4, 0, ligature(2, 2, 1))]);
        let ccmp = font(['\u{25CC}', '\u{93F}'], vec![(b"GSUB", gsub)]);
        let want = [vec![2], run(1, 31), vec![0, 2], run(1, 3)].concat();
        assert_eq!(
            ids(&ccmp, &format!("\u{915}{}", times("\u{93F}", 70))),
            want
        );
    }

    /// HarfBuzz tells the syllables it puts a dotted circle in by their
    /// numbers, 1 to 15 and round again: a syllable with no base numbered
    /// as the last that got one gets none. So does the first piece of a
    /// long one, numbered 1 after a syllable numbered 1 got one.
    #[test]
    fn a_dotted_circle_goes_in_syllables_numbered_apart() {
        use crate::render::shaping::tests::{font, ids};
        let deva = font(['\u{25CC}', '\u{93F}'], Vec::new());
        let i = "\u{93F}";
        let want = [vec![2, 1], run(0, 14), vec![2]].concat();
        assert_eq!(ids(&deva, &format!("{i}{}{i}", times(" ", 14))), want);
        let want = [vec![2, 1], run(0, 13), vec![2, 1]].concat();
        assert_eq!(ids(&deva, &format!("{i}{}{i}", times(" ", 13))), want);
        let want = [vec![2, 1, 0], run(2, 70), vec![1]].concat();
        assert_eq!(ids(&deva, &format!("{i} {}", times(i, 70))), want);
    }

    /// A vowel sign drawn first takes its `init` form (glyph 0 here) after
    /// a dotted circle, as HarfBuzz tells a word's start from the glyph the
    /// syllable before ends with once reordered: a vowel sign with no
    /// consonant is drawn before its circle. So does the piece a long
    /// syllable's circle pushed out of the piece before.
    #[test]
    fn a_vowel_sign_after_a_dotted_circle_starts_a_word() {
        use crate::render::shaping::tests::{font, ids, layout_table, single_subst};
        let gsub = layout_table(b"bng2", &[(b"init", 1, 0, single_subst(2, 0))]);
        let beng = font(['\u{25CC}', '\u{9C7}'], vec![(b"GSUB", gsub)]);
        assert_eq!(ids(&beng, "\u{9C7}\u{995}\u{9C7}"), [0, 1, 0, 0]);
        let piece = [run(2, 63), vec![1, 0]].concat();
        let want = [vec![0], piece[1..].to_vec(), piece].concat();
        assert_eq!(ids(&beng, &times("\u{9C7}", 128)), want);
    }
}
