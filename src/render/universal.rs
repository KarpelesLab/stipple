//! The scripts HarfBuzz shapes with its Universal Shaping Engine
//! (`hb-ot-shaper-use.cc`): Tibetan, Sinhala, the scripts of Indonesia
//! and the Philippines (Balinese, Javanese, Sundanese, Buginese, Batak,
//! Tagalog …), Tai Tham, Cham, Chakma, Lepcha, Limbu, Brahmi and the
//! other historic Brahmic scripts (Kaithi, Khojki, Newa, Modi, Grantha
//! …), and the joining scripts but Arabic and Syriac (N'Ko, Mongolian,
//! Adlam …).
//!
//! The text (a dotted circle put between a vowel and a vowel sign that
//! would look like another vowel together, see [`super::vowels`]) is cut
//! into syllables by HarfBuzz's grammar
//! (`hb-ot-shaper-use-machine.rl`, see [`syllables`]) over each
//! character's category ([`category`], HarfBuzz's own table), and in each
//! face that draws it:
//!
//! - `locl`, `ccmp`, `nukt` and `akhn`, each syllable on its own (a lookup
//!   reads no glyph of another);
//! - `rphf` on a syllable's first glyphs (its repha, else its first
//!   three), the glyph it substituted taken for a repha; `pref`, the glyph
//!   it substituted taken for a vowel sign drawn before the base; the
//!   other basic features (`rkrf`, `abvf`, `blwf`, `half`, `pstf`, `vatu`,
//!   `cjct`), each syllable on its own;
//! - a dotted circle put in each syllable with no base (after its repha),
//!   where the face has one, and each syllable put in order: a repha moved
//!   after the base, before the first glyph drawn after it, and what is
//!   drawn before the base (vowel signs and modifiers written so, `pref`'s
//!   forms) moved to the syllable's start, or after a virama left there;
//! - the joining forms (`isol`, `init`, `medi`, `fina`): of each letter
//!   in a joining script, from its `Joining_Type` ([`joining`]); of each
//!   syllable elsewhere, from the syllables around it;
//! - last the presentation forms and the ligatures on by default, which
//!   the caller applies with the positioning.
//!
//! A syllable of more than 64 characters is shaped in pieces of 64, as
//! HarfBuzz 15.2 shapes it (see [`super::pieces`]).
//!
//! The Indic scripts are shaped so too in a font that lists them under
//! Microsoft's tags for this engine (`dev3`, `bng3` …). A font that lists
//! the script's substitutions under the default script or Latin is shaped
//! as HarfBuzz shapes it then, with its default shaper: the caller doesn't
//! send it here (see [`super::Shaper::of`]).

use super::joining::{self, Form};
use super::{Faces, Glyph, RunKind, Tables, USE_STAGES, finish, shape_run};
use crate::render::shaping::PositionedGlyph;
use intl::unicode::script::Script;
use oxideav_scribe::FaceChain;
use oxideav_ttf::{RunGlyph, ShapeOptions};
use std::cell::{Cell, RefCell};
use std::marker::PhantomData;
use std::rc::Rc;

#[path = "universal_table.rs"]
mod table;

// A character's category, HarfBuzz's numbers (`use_syllable_machine_ex_*`).
const O: u8 = 0;
const B: u8 = 1;
const N: u8 = 4;
const GB: u8 = 5;
const CGJ: u8 = 6;
const SUB: u8 = 11;
const H: u8 = 12;
const HN: u8 = 13;
const ZWNJ: u8 = 14;
const WJ: u8 = 16;
const R: u8 = 18;
const VPRE: u8 = 22;
const VMPRE: u8 = 23;
const FABV: u8 = 24;
const FBLW: u8 = 25;
const FPST: u8 = 26;
const MABV: u8 = 27;
const MBLW: u8 = 28;
const MPST: u8 = 29;
const MPRE: u8 = 30;
const CMABV: u8 = 31;
const CMBLW: u8 = 32;
const VABV: u8 = 33;
const VBLW: u8 = 34;
const VPST: u8 = 35;
const VMABV: u8 = 37;
const VMBLW: u8 = 38;
const VMPST: u8 = 39;
const SMABV: u8 = 41;
const SMBLW: u8 = 42;
const CS: u8 = 43;
const IS: u8 = 44;
const FMABV: u8 = 45;
const FMBLW: u8 = 46;
const FMPST: u8 = 47;
const SK: u8 = 48;
const G: u8 = 49;
const J: u8 = 50;
const SB: u8 = 51;
const SE: u8 = 52;
const HVM: u8 = 53;
const HM: u8 = 54;
const HR: u8 = 55;
const RK: u8 = 56;
const SP: u8 = 57;

// The kinds of syllable, in the low bits of a glyph's syllable.
const VIRAMA_TERMINATED: u32 = 0;
const SAKOT_TERMINATED: u32 = 1;
const STANDARD: u32 = 2;
const NUMBER_JOINER_TERMINATED: u32 = 3;
const NUMERAL: u32 = 4;
const SYMBOL: u32 = 5;
const HIEROGLYPH: u32 = 6;
const BROKEN: u32 = 7;
const NON_CLUSTER: u32 = 8;

/// The glyph mask of `rphf`, past the joining forms' (see [`Form::mask`]).
const RPHF: u32 = 1 << 8;

/// The features between the first stage and the basic ones, each a stage
/// of its own.
const REPHA: &[([u8; 4], u32)] = &[(*b"rphf", RPHF)];
const PREF: &[([u8; 4], u32)] = &[(*b"pref", 0)];

/// The categories drawn after the base, which a repha goes before.
const POST_BASE: u64 = flag(FABV)
    | flag(FBLW)
    | flag(FPST)
    | flag(FMABV)
    | flag(FMBLW)
    | flag(FMPST)
    | flag(MABV)
    | flag(MBLW)
    | flag(MPST)
    | flag(MPRE)
    | flag(VABV)
    | flag(VBLW)
    | flag(VPST)
    | flag(VPRE)
    | flag(VMABV)
    | flag(VMBLW)
    | flag(VMPST)
    | flag(VMPRE);

const fn flag(cat: u8) -> u64 {
    1 << cat
}

/// Whether HarfBuzz shapes `script` with the Universal Shaping Engine
/// (`hb_ot_shaper_categorize`), in a font that has substitutions of the
/// script's own. Of Unicode 17's scripts: those of HarfBuzz 15.2. Its 8.3
/// shaped the scripts new in Unicode 16 and 17 (Garay, Gurung Khema, Kirat
/// Rai, Ol Onal, Sunuwar, Todhri, Tulu-Tigalari, Beria Erfe, Sidetic, Tai
/// Yo, Tolong Siki) with its default shaper.
pub(super) fn shapes(script: Script) -> bool {
    use Script::*;
    matches!(
        script,
        Tibetan
            | Mongolian
            | Sinhala
            | Buhid
            | Hanunoo
            | Tagalog
            | Tagbanwa
            | Limbu
            | TaiLe
            | Buginese
            | Kharoshthi
            | SylotiNagri
            | Tifinagh
            | Balinese
            | Nko
            | PhagsPa
            | Cham
            | KayahLi
            | Lepcha
            | Rejang
            | Saurashtra
            | Sundanese
            | EgyptianHieroglyphs
            | Javanese
            | Kaithi
            | MeeteiMayek
            | TaiTham
            | TaiViet
            | Batak
            | Brahmi
            | Mandaic
            | Chakma
            | Miao
            | Sharada
            | Takri
            | Duployan
            | Grantha
            | Khojki
            | Khudawadi
            | Mahajani
            | Manichaean
            | Modi
            | PahawhHmong
            | PsalterPahlavi
            | Siddham
            | Tirhuta
            | Ahom
            | Multani
            | Adlam
            | Bhaiksuki
            | Marchen
            | Newa
            | MasaramGondi
            | Soyombo
            | ZanabazarSquare
            | Dogra
            | GunjalaGondi
            | HanifiRohingya
            | Makasar
            | Medefaidrin
            | OldSogdian
            | Sogdian
            | Elymaic
            | Nandinagari
            | NyiakengPuachueHmong
            | Wancho
            | Chorasmian
            | DivesAkuru
            | KhitanSmallScript
            | Yezidi
            | CyproMinoan
            | OldUyghur
            | Tangsa
            | Toto
            | Vithkuqi
            | Kawi
            | NagMundari
            | Garay
            | GurungKhema
            | KiratRai
            | OlOnal
            | Sunuwar
            | Todhri
            | TuluTigalari
            | BeriaErfe
            | Sidetic
            | TaiYo
            | TolongSiki
    )
}

/// The category of `c` in a syllable (see [`table`]).
pub(super) fn category(c: char) -> u8 {
    let key = (c as u32) << 8 | 0xFF;
    let at = table::RANGES.partition_point(|&range| range <= key);
    table::RANGES
        .get(at.wrapping_sub(1))
        .map_or(O, |&range| range as u8)
}

/// The text's syllables, given each character's category (`cats`) and
/// whether it is a Unicode mark (`marks`): each one's end (exclusive) and
/// kind, as HarfBuzz's syllable machine cuts them (the longest match at
/// each place, the first rule listed on a tie); and whether the first is
/// what comes before the first character the machine reads, which stands
/// on its own but is no syllable to HarfBuzz.
///
/// The machine doesn't read the characters of category `CGJ` (joiners,
/// variation selectors), nor a ZERO WIDTH NON-JOINER before a mark: each
/// goes with the syllable before it.
fn syllables(cats: &[u8], marks: &[bool]) -> (Vec<(usize, u32)>, bool) {
    if cats.is_empty() {
        return (Vec::new(), false);
    }
    let read: Vec<usize> = (0..cats.len())
        .filter(|&i| match cats[i] {
            CGJ => false,
            ZWNJ => !(i + 1..cats.len())
                .find(|&j| cats[j] != CGJ)
                .is_some_and(|j| marks[j]),
            _ => true,
        })
        .collect();
    let seen: Vec<u8> = read.iter().map(|&i| cats[i]).collect();
    let mut out = Vec::new();
    // What comes before the first character read stands on its own.
    let lead = read.first().is_none_or(|&first| first > 0);
    if lead {
        out.push((read.first().copied().unwrap_or(cats.len()), NON_CLUSTER));
    }
    let mut at = 0;
    while at < seen.len() {
        let (len, kind) = longest(&seen, at);
        at += len;
        out.push((read.get(at).copied().unwrap_or(cats.len()), kind));
    }
    (out, lead)
}

/// The longest match of HarfBuzz's grammar in `cats` from `at`, and its
/// kind (see [`Machine::longest`]): matched in a word of places, which
/// holds a match of up to 63 characters, else in twice as many words as
/// often as a match goes past them.
fn longest(cats: &[u8], at: usize) -> (usize, u32) {
    let machine = Machine::<u64>::new(cats, at, 1);
    let mut found = machine.longest();
    let mut over = machine.over.get();
    let mut words = 2;
    while over {
        let machine = Machine::<Wide>::new(cats, at, words);
        found = machine.longest();
        over = machine.over.get();
        words *= 2;
    }
    found
}

/// A set of the places a match can end, bit `i` for `at + i` (see
/// [`Machine`]), in a window of a number of words of 64 places: one
/// ([`u64`]) for a match of fewer than 64 characters, which most are,
/// else as many as a match needs ([`Wide`]).
trait Ends: Clone {
    /// The empty match, in a window of `words` words.
    fn here(words: usize) -> Self;
    fn is_empty(&self) -> bool;
    fn or(&self, other: &Self) -> Self;
    fn or_assign(&mut self, other: &Self);
    /// The places that aren't `other`'s.
    fn and_not(&self, other: &Self) -> Self;
    /// The furthest place.
    fn last(&self) -> Option<usize>;
    /// A character of one of `cats` after each of `ends` (see
    /// [`Machine::one`]).
    fn one(m: &Machine<'_, Self>, ends: &Self, cats: u64) -> Self;
    /// Any number of them (see [`Machine::star`]).
    fn star(m: &Machine<'_, Self>, ends: &Self, cats: u64) -> Self;
}

impl Ends for u64 {
    fn here(_: usize) -> u64 {
        1
    }

    fn is_empty(&self) -> bool {
        *self == 0
    }

    fn or(&self, other: &u64) -> u64 {
        self | other
    }

    fn or_assign(&mut self, other: &u64) {
        *self |= other;
    }

    fn and_not(&self, other: &u64) -> u64 {
        self & !other
    }

    fn last(&self) -> Option<usize> {
        (*self != 0).then(|| 63 - self.leading_zeros() as usize)
    }

    fn one(m: &Machine<'_, u64>, ends: &u64, cats: u64) -> u64 {
        let mut out = 0;
        let mut rest = *ends;
        while rest != 0 {
            let i = rest.trailing_zeros();
            rest &= rest - 1;
            if m.is(i as usize, cats) {
                match i {
                    63 => m.over.set(true),
                    _ => out |= 2 << i,
                }
            }
        }
        out
    }

    fn star(m: &Machine<'_, u64>, ends: &u64, cats: u64) -> u64 {
        m.repeat(ends, |ends| m.one(ends, cats))
    }
}

/// [`Ends`] in a window of more than a word: the words from the `lo`th
/// on, the others empty, so that a set of few places, as [`Machine::repeat`]
/// adds them, takes few words to work on.
#[derive(Clone, Debug, Default)]
struct Wide {
    lo: usize,
    words: Vec<u64>,
}

impl Wide {
    fn word(&self, k: usize) -> u64 {
        k.checked_sub(self.lo)
            .and_then(|k| self.words.get(k))
            .copied()
            .unwrap_or(0)
    }

    /// The word after its last.
    fn hi(&self) -> usize {
        self.lo + self.words.len()
    }

    /// Without its empty words at either end.
    fn trimmed(mut self) -> Wide {
        while self.words.last() == Some(&0) {
            self.words.pop();
        }
        let empty = self.words.iter().take_while(|&&w| w == 0).count();
        self.words.drain(..empty);
        self.lo = if self.words.is_empty() {
            0
        } else {
            self.lo + empty
        };
        self
    }
}

impl Ends for Wide {
    fn here(_: usize) -> Wide {
        Wide {
            lo: 0,
            words: vec![1],
        }
    }

    fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    fn or(&self, other: &Wide) -> Wide {
        let mut out = self.clone();
        out.or_assign(other);
        out
    }

    fn or_assign(&mut self, other: &Wide) {
        if other.is_empty() {
            return;
        }
        if self.is_empty() {
            *self = other.clone();
            return;
        }
        if other.lo < self.lo {
            let more = self.lo - other.lo;
            self.words.splice(0..0, std::iter::repeat_n(0, more));
            self.lo = other.lo;
        }
        if other.hi() > self.hi() {
            self.words.resize(other.hi() - self.lo, 0);
        }
        for (k, &w) in other.words.iter().enumerate() {
            self.words[other.lo - self.lo + k] |= w;
        }
    }

    fn and_not(&self, other: &Wide) -> Wide {
        let words = self.words.iter().enumerate();
        Wide {
            lo: self.lo,
            words: words.map(|(k, &w)| w & !other.word(self.lo + k)).collect(),
        }
        .trimmed()
    }

    fn last(&self) -> Option<usize> {
        let &w = self.words.last()?;
        Some((self.hi() - 1) * 64 + 63 - w.leading_zeros() as usize)
    }

    fn one(m: &Machine<'_, Wide>, ends: &Wide, cats: u64) -> Wide {
        let mask = m.mask(cats);
        let mut out = vec![0; ends.words.len() + 1];
        for (k, &w) in ends.words.iter().enumerate() {
            let x = w & mask.word(ends.lo + k);
            out[k] |= x << 1;
            out[k + 1] |= x >> 63;
        }
        if ends.hi() == m.words && out.pop().is_some_and(|w| w != 0) {
            m.over.set(true);
        }
        Wide {
            lo: ends.lo,
            words: out,
        }
        .trimmed()
    }

    /// Parabix's MatchStar: `((ends & mask) + mask) ^ mask | ends`, the
    /// sum carried from word to word: adding a place in a run of the
    /// categories' characters carries to the run's end.
    fn star(m: &Machine<'_, Wide>, ends: &Wide, cats: u64) -> Wide {
        let mask = m.mask(cats);
        let mut out = Vec::with_capacity(ends.words.len() + 1);
        let mut carry = false;
        let mut k = ends.lo;
        while k < m.words && (k < ends.hi() || carry) {
            let (e, mk) = (ends.word(k), mask.word(k));
            let (sum, first) = (e & mk).overflowing_add(mk);
            let (sum, second) = sum.overflowing_add(u64::from(carry));
            carry = first || second;
            out.push((sum ^ mk) | e);
            k += 1;
        }
        if carry {
            m.over.set(true);
        }
        Wide {
            lo: ends.lo,
            words: out,
        }
        .trimmed()
    }
}

/// HarfBuzz's USE syllable grammar over categories, matched from `at`:
/// each rule maps the places a match can have reached to those it can
/// reach after the rule. A match that could go past the window of
/// `words` words of places sets `over`.
struct Machine<'a, E> {
    cats: &'a [u8],
    at: usize,
    words: usize,
    over: Cell<bool>,
    /// The places whose character is of one of some categories, for
    /// [`Wide`].
    masks: RefCell<Vec<(u64, Rc<Wide>)>>,
    ends: PhantomData<E>,
}

impl<'a, E: Ends> Machine<'a, E> {
    fn new(cats: &'a [u8], at: usize, words: usize) -> Self {
        Machine {
            cats,
            at,
            words,
            over: Cell::new(false),
            masks: RefCell::new(Vec::new()),
            ends: PhantomData,
        }
    }

    /// Whether the character at `at + i` is of one of `cats`.
    fn is(&self, i: usize, cats: u64) -> bool {
        self.cats
            .get(self.at + i)
            .is_some_and(|&c| cats & flag(c) != 0)
    }

    /// The places of the window whose character is of one of `cats`.
    fn mask(&self, cats: u64) -> Rc<Wide> {
        if let Some((_, mask)) = self.masks.borrow().iter().find(|(of, _)| *of == cats) {
            return mask.clone();
        }
        let mut words = vec![0u64; self.words];
        let places = (self.words * 64).min(self.cats.len().saturating_sub(self.at));
        for i in (0..places).filter(|&i| self.is(i, cats)) {
            words[i / 64] |= 1 << (i % 64);
        }
        let mask = Rc::new(Wide { lo: 0, words });
        self.masks.borrow_mut().push((cats, mask.clone()));
        mask
    }

    /// A character of one of `cats` after each of `ends`.
    fn one(&self, ends: &E, cats: u64) -> E {
        E::one(self, ends, cats)
    }

    /// `cats?`
    fn opt(&self, ends: &E, cats: u64) -> E {
        ends.or(&self.one(ends, cats))
    }

    /// `cats*`
    fn star(&self, ends: &E, cats: u64) -> E {
        E::star(self, ends, cats)
    }

    /// `cats+`
    fn plus(&self, ends: &E, cats: u64) -> E {
        self.star(&self.one(ends, cats), cats)
    }

    /// `rule*`: `rule` from the places it reached last, as long as it
    /// reaches others (what a rule reaches from some places is what it
    /// reaches from each).
    fn repeat(&self, ends: &E, rule: impl Fn(&E) -> E) -> E {
        let mut all = ends.clone();
        let mut last = ends.clone();
        loop {
            last = rule(&last).and_not(&all);
            if last.is_empty() {
                return all;
            }
            all.or_assign(&last);
        }
    }

    /// `cats*` for each of `each`, in turn.
    fn stars(&self, ends: &E, each: &[u8]) -> E {
        each.iter()
            .fold(ends.clone(), |ends, &c| self.star(&ends, flag(c)))
    }

    /// `consonant_modifiers = CMAbv* CMBlw* ((h B | SUB) CMAbv* CMBlw*)*`,
    /// `h = H | HVM | IS | Sk`
    fn consonant_modifiers(&self, ends: &E) -> E {
        let h = flag(H) | flag(HVM) | flag(IS) | flag(SK);
        let modifiers = |ends: &E| self.stars(ends, &[CMABV, CMBLW]);
        self.repeat(&modifiers(ends), |ends| {
            let joined = self.one(&self.one(ends, h), flag(B));
            modifiers(&joined.or(&self.one(ends, flag(SUB))))
        })
    }

    /// `complex_syllable_middle = consonant_modifiers medial_consonants
    /// dependent_vowels vowel_modifiers (Sk B)*`, with `medial_consonants =
    /// MPre? MAbv? MBlw? MPst?`, `dependent_vowels = VPre* VAbv* VBlw*
    /// VPst* | H` and `vowel_modifiers = HVM? VMPre* VMAbv* VMBlw* VMPst*`
    fn middle(&self, ends: &E) -> E {
        let ends = self.consonant_modifiers(ends);
        let ends = [MPRE, MABV, MBLW, MPST]
            .iter()
            .fold(ends, |ends, &c| self.opt(&ends, flag(c)));
        let ends = self
            .stars(&ends, &[VPRE, VABV, VBLW, VPST])
            .or(&self.one(&ends, flag(H)));
        let ends = self.stars(&self.opt(&ends, flag(HVM)), &[VMPRE, VMABV, VMBLW, VMPST]);
        self.repeat(&ends, |ends| self.one(&self.one(ends, flag(SK)), flag(B)))
    }

    /// `complex_syllable_tail = complex_syllable_middle final_consonants
    /// final_modifiers`, with `final_consonants = FAbv* FBlw* FPst*` and
    /// `final_modifiers = FMAbv* FMBlw* | FMPst?`
    fn complex_tail(&self, ends: &E) -> E {
        let ends = self.stars(&self.middle(ends), &[FABV, FBLW, FPST]);
        self.stars(&ends, &[FMABV, FMBLW])
            .or(&self.opt(&ends, flag(FMPST)))
    }

    /// `(HN N)*`
    fn numbers(&self, ends: &E) -> E {
        self.repeat(ends, |ends| self.one(&self.one(ends, flag(HN)), flag(N)))
    }

    /// `number_joiner_terminated_cluster_tail = (HN N)* HN`
    fn number_joiner_tail(&self, ends: &E) -> E {
        self.one(&self.numbers(ends), flag(HN))
    }

    /// `numeral_cluster_tail = (HN N)+`
    fn numeral_tail(&self, ends: &E) -> E {
        self.numbers(&self.one(&self.one(ends, flag(HN)), flag(N)))
    }

    /// `symbol_cluster_tail = SMAbv+ SMBlw* | SMBlw+`
    fn symbol_tail(&self, ends: &E) -> E {
        self.star(&self.plus(ends, flag(SMABV)), flag(SMBLW))
            .or(&self.plus(ends, flag(SMBLW)))
    }

    /// `virama_terminated_cluster_tail = consonant_modifiers (IS | RK)`
    fn virama_tail(&self, ends: &E) -> E {
        self.one(&self.consonant_modifiers(ends), flag(IS) | flag(RK))
    }

    /// `sakot_terminated_cluster_tail = complex_syllable_middle Sk`
    fn sakot_tail(&self, ends: &E) -> E {
        self.one(&self.middle(ends), flag(SK))
    }

    /// `tail = complex_syllable_tail | sakot_terminated_cluster_tail |
    /// symbol_cluster_tail | virama_terminated_cluster_tail`
    fn tail(&self, ends: &E) -> E {
        self.complex_tail(ends)
            .or(&self.sakot_tail(ends))
            .or(&self.symbol_tail(ends))
            .or(&self.virama_tail(ends))
    }

    /// `hieroglyph_cluster = SB* G HR? HM? SE* (J SB* (G HR? HM? SE*)?)*`
    fn hieroglyph(&self, here: &E) -> E {
        let glyph = |ends: &E| {
            let ends = self.opt(&self.opt(&self.one(ends, flag(G)), flag(HR)), flag(HM));
            self.star(&ends, flag(SE))
        };
        let ends = glyph(&self.star(here, flag(SB)));
        self.repeat(&ends, |ends| {
            let joined = self.star(&self.one(ends, flag(J)), flag(SB));
            joined.or(&glyph(&joined))
        })
    }

    /// The longest match from `at`, and its kind: each rule (but the
    /// lone `FMPst`) with an optional ZWNJ after it.
    fn longest(&self) -> (usize, u32) {
        let here = E::here(self.words);
        // `complex_syllable_start = (R | CS)? (B | GB)`
        let start = self.one(&self.opt(&here, flag(R) | flag(CS)), flag(B) | flag(GB));
        let number = self.one(&here, flag(N));
        let symbol = self.one(&here, flag(O) | flag(GB) | flag(SB));
        let repha = self.opt(&here, flag(R));
        let broken = self
            .tail(&repha)
            .or(&self.number_joiner_tail(&repha))
            .or(&self.numeral_tail(&repha));
        let rules = [
            (self.virama_tail(&start), VIRAMA_TERMINATED),
            (self.sakot_tail(&start), SAKOT_TERMINATED),
            (self.complex_tail(&start), STANDARD),
            (self.number_joiner_tail(&number), NUMBER_JOINER_TERMINATED),
            (number.or(&self.numeral_tail(&number)), NUMERAL),
            (symbol.or(&self.tail(&symbol)), SYMBOL),
            (self.hieroglyph(&here), HIEROGLYPH),
            (self.one(&here, flag(FMPST)), NON_CLUSTER),
            (broken, BROKEN),
        ];
        let mut best = (0, NON_CLUSTER);
        for (ends, kind) in rules {
            let ends = match kind {
                NON_CLUSTER => ends,
                _ => self.opt(&ends, flag(ZWNJ)),
            };
            if let Some(len) = ends.last()
                && len > best.0
            {
                best = (len, kind);
            }
        }
        if best.0 == 0 { (1, NON_CLUSTER) } else { best }
    }
}

/// The joining form of each character of a run of a script that doesn't
/// join its letters (`setup_topographical_masks`), as a glyph mask: a
/// syllable that is no symbol, hieroglyph or lone character joins the
/// one before it when that one was isolated or final, and the one before
/// becomes initial or medial. A ZWNJ in a syllable keeps it from joining
/// the next, a syllable whose base is a placeholder (`GB`) from joining
/// either. `cuts` are the syllables (each one's end and kind, in the low
/// bits), the pieces of a long one each a syllable (see
/// [`super::pieces`]).
fn topographical(cats: &[u8], cuts: &[(usize, u32)]) -> Vec<u32> {
    let mut masks = vec![0; cats.len()];
    let (mut last_start, mut last) = (0, None);
    let mut start = 0;
    for &(end, kind) in cuts {
        let base = start + usize::from(matches!(cats[start], R | CS));
        let alone = base < end && cats[base] == GB;
        if alone || matches!(kind & 0xF, HIEROGLYPH | NON_CLUSTER | SYMBOL) {
            last = None;
        } else {
            let join = matches!(last, Some(Form::Fina | Form::Isol));
            if join {
                let before = match last {
                    Some(Form::Fina) => Form::Medi,
                    _ => Form::Init,
                };
                masks[last_start..start].fill(before.mask());
            }
            let form = if join { Form::Fina } else { Form::Isol };
            masks[start..end].fill(form.mask());
            last = Some(form);
        }
        last_start = start;
        if cats[start..end].contains(&ZWNJ) {
            last = None;
        }
        start = end;
    }
    masks
}

/// The dotted circle put in a syllable with no base.
const DOTTED_CIRCLE: char = '\u{25CC}';

/// A run of a USE script, or of an Indic script in a font made for this
/// engine (its vowels [constrained](super::vowels) and normalized), shaped
/// as HarfBuzz's Universal Shaping Engine shapes it: each syllable drawn
/// by the first face that has its first character, a dotted circle put in
/// a syllable that has no base where that face has one. A face with
/// `morx` (Apple's Sinhala MN, whatever else it has) is shaped through its
/// `morx`, as HarfBuzz shapes it (see [`super::FaceShaping::morx`]); a run
/// such faces draw alone doesn't come here. `None` if a face can't be
/// read.
pub(super) fn shape(
    chain: &FaceChain,
    piece: &str,
    script: Script,
    size_px: f32,
) -> Option<Vec<PositionedGlyph>> {
    let mut chars: Vec<char> = piece.chars().collect();
    let kind = RunKind::of(script, piece);
    let mut faces = Faces::new(chain);
    // The face of a syllable no face has a character of: that of the one
    // before, else that of the run's first letter.
    let letter = chars
        .iter()
        .copied()
        .find(|&c| intl::unicode::script::script(c) == script)
        .or(chars.first().copied())?;
    let idx = faces.first_with(letter).map_or(0, |(idx, _)| idx);
    let count = chars.len();
    let cats: Vec<u8> = chars.iter().map(|&c| category(c)).collect();
    let marks: Vec<bool> = chars.iter().map(|&c| intl::unicode::is_mark(c)).collect();
    // HarfBuzz's syllables, a long one in pieces, each numbered as it
    // numbers them (see `Glyph::syllable`).
    let (cuts, lead) = syllables(&cats, &marks);
    let cuts = super::pieces(&cuts, lead);
    let forms = if joining::joins(script) {
        joining::forms(&chars, script)
            .into_iter()
            .map(|form| form.map_or(0, Form::mask))
            .collect()
    } else {
        topographical(&cats, &cuts)
    };
    // Each syllable's characters from the face of its first, where it has
    // them; the dotted circles after the run's characters, each glyph
    // first in its syllable until the syllable is reordered.
    let mut glyphs: Vec<(u16, Glyph)> = Vec::with_capacity(count + 1);
    let mut mapped: Vec<(u16, u16)> = vec![(0, 0); count];
    let (mut start, mut last) = (0, 0);
    for &(end, number) in &cuts {
        let syllable = (start as u32) << 8 | number;
        // The face of the first character a face has (past a dotted
        // circle put between two vowels), else of the syllable before (a
        // ZWNJ on its own).
        let main = chars[start..end]
            .iter()
            .filter(|&&c| c != DOTTED_CIRCLE)
            .chain(&chars[start..end])
            .find_map(|&c| faces.first_with(c))
            .map_or(glyphs.last().map_or(idx, |g| g.0), |(idx, _)| idx);
        if super::takes_circle(number, BROKEN, last)
            && faces.info(main).morx.is_none()
            && let Some(gid) = faces.glyph(main, DOTTED_CIRCLE)
        {
            last = number;
            glyphs.push((
                main,
                Glyph {
                    gid,
                    mask: forms[start],
                    from: chars.len() as u32,
                    syllable,
                    cat: B,
                    ..Glyph::default()
                },
            ));
            chars.push(DOTTED_CIRCLE);
            mapped.push((main, gid));
        }
        // `rphf` acts on a repha, else on the first three glyphs.
        let repha = if cats[start] == R { 1 } else { 3 };
        for i in start..end {
            let c = chars[i];
            let (idx, gid) = faces
                .glyph(main, c)
                .map(|gid| (main, gid))
                .or_else(|| faces.first_with(c))
                .unwrap_or((main, 0));
            mapped[i] = (idx, gid);
            let rphf = if i - start < repha { RPHF } else { 0 };
            glyphs.push((
                idx,
                Glyph {
                    gid,
                    mask: forms[i] | rphf,
                    from: i as u32,
                    syllable,
                    cat: cats[i],
                    ..Glyph::default()
                },
            ));
        }
        start = end;
    }
    let mut out = Vec::with_capacity(glyphs.len());
    for run in glyphs.chunk_by(|a, b| a.0 == b.0) {
        let face_idx = run[0].0;
        let run: Vec<Glyph> = run.iter().map(|g| g.1).collect();
        let info = faces.info(face_idx);
        let run = info.with_font(chain.face(face_idx), |font| {
            if info.morx.is_some() {
                // Through the font's `morx`, as HarfBuzz shapes such a
                // font.
                let gids: Vec<u16> = run.iter().map(|g| g.gid).collect();
                return shape_run(font, &gids, size_px, face_idx, &info, kind);
            }
            let tables = Tables::of(font, &info, kind);
            let shaped = substitute_run(font, &tables, run, count);
            // The engine takes away a mark's advance (an Indic script's
            // spacing vowel signs' too, which its own shaper keeps).
            let kind = RunKind {
                spacing_marks: false,
                ..kind
            };
            finish(
                font,
                &shaped,
                USE_STAGES[3],
                &tables,
                &chars,
                &mapped,
                kind,
                size_px,
                face_idx,
                &info,
            )
        })?;
        out.extend(run);
    }
    Some(out)
}

/// One face's glyphs of a run, each syllable's together (a dotted circle
/// first, from a character past the run's `count`), after all but the
/// last stage of substitutions, each syllable put in order.
fn substitute_run(
    font: &oxideav_ttf::Font<'_>,
    tables: &Tables,
    run: Vec<Glyph>,
    count: usize,
) -> Vec<Glyph> {
    let (circles, mut gl): (Vec<Glyph>, Vec<Glyph>) =
        run.into_iter().partition(|g| g.from as usize >= count);
    if let Some((script, listed)) = &tables.gsub {
        let has = |stage: &[([u8; 4], u32)]| stage.iter().any(|(f, _)| listed.contains(f));
        let stage = |gl: &[Glyph], stage| substitute(font, *script, stage, gl);
        if has(USE_STAGES[0]) {
            gl = glyphs(stage(&gl, USE_STAGES[0]));
        }
        if has(REPHA) {
            let mut shaped = stage(&gl, REPHA);
            kept_by(font, *script, b"rphf", RPHF, &mut shaped);
            gl = taken(shaped, RPHF, R);
        }
        if has(PREF) {
            let mut shaped = stage(&gl, PREF);
            kept_by(font, *script, b"pref", 0, &mut shaped);
            gl = taken(shaped, 0, VPRE);
        }
        if has(USE_STAGES[1]) {
            gl = glyphs(stage(&gl, USE_STAGES[1]));
        }
    }
    // A dotted circle goes after the repha of its syllable (the circles in
    // the order of their syllables).
    if !circles.is_empty() {
        let mut with = Vec::with_capacity(gl.len() + circles.len());
        let mut done = 0;
        for circle in circles {
            let of = |g: &Glyph| g.syllable == circle.syllable;
            let Some(first) = gl[done..].iter().position(of) else {
                continue;
            };
            let mut at = done + first;
            while gl.get(at).is_some_and(|g| of(g) && g.cat == R) {
                at += 1;
            }
            with.extend_from_slice(&gl[done..at]);
            with.push(circle);
            done = at;
        }
        with.extend_from_slice(&gl[done..]);
        gl = with;
    }
    // A syllable its dotted circle (or a lookup) made longer than HarfBuzz
    // takes one is reordered in pieces, as HarfBuzz reorders it.
    super::for_each_syllable(&mut gl, reorder);
    match &tables.gsub {
        Some((script, listed)) if USE_STAGES[2].iter().any(|(f, _)| listed.contains(f)) => {
            super::substitute_glyphs(font, &gl, *script, USE_STAGES[2])
        }
        _ => gl,
    }
}

/// The glyphs of `shaped`, the first a lookup substituted in each
/// syllable taken for a glyph of category `cat` (HarfBuzz's
/// `record_rphf_use`, `record_pref_use`): the first among the syllable's
/// first glyphs whose mask shares a bit with `within`, or among all of
/// them for 0; in a syllable a lookup made longer than HarfBuzz takes one,
/// in each piece (see [`super::for_each_syllable`]).
fn taken(mut shaped: Vec<(Glyph, bool)>, within: u32, cat: u8) -> Vec<Glyph> {
    super::for_each_syllable_of(
        &mut shaped,
        |g| g.0.syllable,
        |syllable| {
            if let Some((g, _)) = syllable
                .iter_mut()
                .take_while(|(g, _)| within == 0 || g.mask & within != 0)
                .find(|(_, substituted)| *substituted)
            {
                g.cat = cat;
            }
        },
    );
    glyphs(shaped)
}

fn glyphs(shaped: Vec<(Glyph, bool)>) -> Vec<Glyph> {
    shaped.into_iter().map(|(g, _)| g).collect()
}

/// The glyphs of `shaped` (those whose mask shares a bit with `within`,
/// or all for 0) a single substitution of `feature` under `script` gives
/// back unchanged, counted as substituted, as HarfBuzz counts them: Noto
/// Sans Soyombo's `pref` maps its initial RA to itself so that the RA is
/// taken for a glyph drawn before the base.
fn kept_by(
    font: &oxideav_ttf::Font<'_>,
    script: [u8; 4],
    feature: &[u8; 4],
    within: u32,
    shaped: &mut [(Glyph, bool)],
) {
    let lookups: Vec<u16> = font
        .gsub_features_for_script(script, None)
        .into_iter()
        .filter(|f| &f.tag == feature)
        .flat_map(|f| f.lookup_indices)
        .collect();
    let unchanged = |(g, substituted): &&mut (Glyph, bool)| {
        !*substituted && (within == 0 || g.mask & within != 0)
    };
    for (g, substituted) in shaped.iter_mut().filter(unchanged) {
        *substituted = lookups.iter().any(|&lookup| {
            font.gsub_apply_lookup_type_1(lookup, g.gid) == Some(g.gid)
                && !font.lookup_skips_glyph(
                    font.gsub_lookup_flags(lookup),
                    font.gsub_lookup_mark_filtering_set(lookup),
                    g.gid,
                )
        });
    }
}

/// `glyphs` after the lookups of `features` (each with its mask, see
/// [`super::substitute_glyphs`]) under `script`, each syllable on its
/// own, as HarfBuzz applies the features it applies per syllable: a
/// lookup reads no glyph of another syllable. With each glyph, whether a
/// lookup substituted it (a ligature, a part of a glyph split, another
/// glyph). A ligature is [`Glyph::ligated`]; a part of a split glyph
/// but the first has a `pos` of 1 (HarfBuzz's ligature component), the
/// first and a ligature 0.
fn substitute(
    font: &oxideav_ttf::Font<'_>,
    script: [u8; 4],
    features: &[([u8; 4], u32)],
    glyphs: &[Glyph],
) -> Vec<(Glyph, bool)> {
    let options = features
        .iter()
        .fold(ShapeOptions::new(script), |options, &(tag, mask)| {
            if mask == 0 {
                options.with_feature(tag)
            } else {
                options.with_masked_feature(tag, mask)
            }
        });
    let mut out = Vec::with_capacity(glyphs.len());
    for syllable in glyphs.chunk_by(|a, b| a.syllable == b.syllable) {
        let run: Vec<RunGlyph> = syllable
            .iter()
            .enumerate()
            .map(|(i, g)| RunGlyph::new(g.gid, i as u32).with_mask(g.mask))
            .collect();
        let shaped = font.shape_glyphs(&run, &options);
        let mut parts = vec![0u32; syllable.len()];
        for s in &shaped {
            parts[s.cluster as usize] += 1;
        }
        let first = out.len();
        for (k, s) in shaped.iter().enumerate() {
            let from = s.cluster as usize;
            let mut g = Glyph {
                gid: s.glyph_id,
                ..syllable[from]
            };
            let split = parts[from] > 1;
            if split {
                g.pos = u8::from(k > 0 && shaped[k - 1].cluster == s.cluster);
            }
            out.push((g, split || g.gid != syllable[from].gid));
        }
        // A glyph gone from the syllable was taken into the glyph before
        // it.
        for gone in (0..syllable.len()).filter(|&i| parts[i] == 0) {
            if let Some(j) = shaped.iter().rposition(|s| (s.cluster as usize) < gone) {
                let (g, substituted) = &mut out[first + j];
                g.ligated = true;
                g.pos = 0;
                *substituted = true;
            }
        }
    }
    out
}

/// Whether `g` is a virama, of any kind, that formed no ligature.
fn is_halant(g: &Glyph) -> bool {
    matches!(g.cat, H | HVM | IS) && !g.ligated
}

/// One syllable put in order (`reorder_syllable_use`): a repha moved
/// before the first glyph drawn after the base (or to the end), and each
/// glyph drawn before the base moved to the start of the syllable, or
/// after the last virama before it.
fn reorder(gl: &mut [Glyph]) {
    if !matches!(
        gl[0].syllable & 0xF,
        VIRAMA_TERMINATED | SAKOT_TERMINATED | STANDARD | SYMBOL | BROKEN
    ) {
        return;
    }
    let end = gl.len();
    if gl[0].cat == R && end > 1 {
        for i in 1..end {
            let post = flag(gl[i].cat) & POST_BASE != 0 || is_halant(&gl[i]);
            if post || i == end - 1 {
                gl[..=i - usize::from(post)].rotate_left(1);
                break;
            }
        }
    }
    let mut to = 0;
    for i in 0..end {
        if is_halant(&gl[i]) {
            to = i + 1;
        } else if matches!(gl[i].cat, VPRE | VMPRE) && gl[i].pos == 0 && to < i {
            gl[to..=i].rotate_right(1);
        }
    }
}

#[cfg(test)]
#[path = "universal_tests.rs"]
mod tests;
