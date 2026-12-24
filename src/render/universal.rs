//! The scripts HarfBuzz shapes with its Universal Shaping Engine
//! (`hb-ot-shaper-use.cc`): Tibetan, Sinhala, the scripts of Indonesia
//! and the Philippines (Balinese, Javanese, Sundanese, Buginese, Batak,
//! Tagalog …), Tai Tham, Cham, Chakma, Lepcha, Limbu, Brahmi and the
//! other historic Brahmic scripts (Kaithi, Khojki, Newa, Modi, Grantha
//! …), and the joining scripts but Arabic and Syriac (N'Ko, Mongolian,
//! Adlam …).
//!
//! A dotted circle is put between a vowel and a vowel sign that would look
//! like another vowel together ([`split_lookalikes`]). The text is then
//! cut into syllables by HarfBuzz's grammar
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
//! A font that lists the script's substitutions under the default script
//! or Latin is shaped as HarfBuzz shapes it then, with its default
//! shaper: [`shape`] leaves it to the caller.

use super::joining::{self, Form};
use super::{Faces, Glyph, RunKind, Tables, USE_STAGES, finish, shape_run};
use intl::unicode::script::Script;
use oxideav_scribe::{FaceChain, PositionedGlyph};
use oxideav_ttf::{RunGlyph, ShapeOptions};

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
/// each place, the first rule listed on a tie).
///
/// The machine doesn't read the characters of category `CGJ` (joiners,
/// variation selectors), nor a ZERO WIDTH NON-JOINER before a mark: each
/// goes with the syllable before it. A match is at most 63 characters
/// long.
pub(super) fn syllables(cats: &[u8], marks: &[bool]) -> Vec<(usize, u32)> {
    if cats.is_empty() {
        return Vec::new();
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
    if read.first().is_none_or(|&first| first > 0) {
        out.push((read.first().copied().unwrap_or(cats.len()), NON_CLUSTER));
    }
    let mut at = 0;
    while at < seen.len() {
        let (len, kind) = Machine { cats: &seen, at }.longest();
        at += len;
        out.push((read.get(at).copied().unwrap_or(cats.len()), kind));
    }
    out
}

/// Where a match can end: bit `i` for `at + i`.
type Ends = u64;

/// The empty match.
const HERE: Ends = 1;

/// HarfBuzz's USE syllable grammar over categories, matched from `at`:
/// each rule maps the places a match can have reached to those it can
/// reach after the rule.
struct Machine<'a> {
    cats: &'a [u8],
    at: usize,
}

impl Machine<'_> {
    /// A character of one of `cats` after each of `ends`.
    fn one(&self, ends: Ends, cats: u64) -> Ends {
        let mut out = 0;
        let mut rest = ends & !(1 << 63);
        while rest != 0 {
            let i = rest.trailing_zeros();
            rest &= rest - 1;
            if self
                .cats
                .get(self.at + i as usize)
                .is_some_and(|&c| cats & flag(c) != 0)
            {
                out |= 2 << i;
            }
        }
        out
    }

    /// `cats?`
    fn opt(&self, ends: Ends, cats: u64) -> Ends {
        ends | self.one(ends, cats)
    }

    /// `cats*`
    fn star(&self, ends: Ends, cats: u64) -> Ends {
        self.repeat(ends, |ends| self.one(ends, cats))
    }

    /// `cats+`
    fn plus(&self, ends: Ends, cats: u64) -> Ends {
        self.star(self.one(ends, cats), cats)
    }

    /// `rule*`
    fn repeat(&self, mut ends: Ends, rule: impl Fn(Ends) -> Ends) -> Ends {
        loop {
            let more = ends | rule(ends);
            if more == ends {
                return ends;
            }
            ends = more;
        }
    }

    /// `cats*` for each of `each`, in turn.
    fn stars(&self, ends: Ends, each: &[u8]) -> Ends {
        each.iter().fold(ends, |ends, &c| self.star(ends, flag(c)))
    }

    /// `consonant_modifiers = CMAbv* CMBlw* ((h B | SUB) CMAbv* CMBlw*)*`,
    /// `h = H | HVM | IS | Sk`
    fn consonant_modifiers(&self, ends: Ends) -> Ends {
        let h = flag(H) | flag(HVM) | flag(IS) | flag(SK);
        let modifiers = |ends| self.stars(ends, &[CMABV, CMBLW]);
        self.repeat(modifiers(ends), |ends| {
            modifiers(self.one(self.one(ends, h), flag(B)) | self.one(ends, flag(SUB)))
        })
    }

    /// `complex_syllable_middle = consonant_modifiers medial_consonants
    /// dependent_vowels vowel_modifiers (Sk B)*`, with `medial_consonants =
    /// MPre? MAbv? MBlw? MPst?`, `dependent_vowels = VPre* VAbv* VBlw*
    /// VPst* | H` and `vowel_modifiers = HVM? VMPre* VMAbv* VMBlw* VMPst*`
    fn middle(&self, ends: Ends) -> Ends {
        let ends = self.consonant_modifiers(ends);
        let ends = [MPRE, MABV, MBLW, MPST]
            .iter()
            .fold(ends, |ends, &c| self.opt(ends, flag(c)));
        let ends = self.stars(ends, &[VPRE, VABV, VBLW, VPST]) | self.one(ends, flag(H));
        let ends = self.stars(self.opt(ends, flag(HVM)), &[VMPRE, VMABV, VMBLW, VMPST]);
        self.repeat(ends, |ends| self.one(self.one(ends, flag(SK)), flag(B)))
    }

    /// `complex_syllable_tail = complex_syllable_middle final_consonants
    /// final_modifiers`, with `final_consonants = FAbv* FBlw* FPst*` and
    /// `final_modifiers = FMAbv* FMBlw* | FMPst?`
    fn complex_tail(&self, ends: Ends) -> Ends {
        let ends = self.stars(self.middle(ends), &[FABV, FBLW, FPST]);
        self.stars(ends, &[FMABV, FMBLW]) | self.opt(ends, flag(FMPST))
    }

    /// `(HN N)*`
    fn numbers(&self, ends: Ends) -> Ends {
        self.repeat(ends, |ends| self.one(self.one(ends, flag(HN)), flag(N)))
    }

    /// `number_joiner_terminated_cluster_tail = (HN N)* HN`
    fn number_joiner_tail(&self, ends: Ends) -> Ends {
        self.one(self.numbers(ends), flag(HN))
    }

    /// `numeral_cluster_tail = (HN N)+`
    fn numeral_tail(&self, ends: Ends) -> Ends {
        self.numbers(self.one(self.one(ends, flag(HN)), flag(N)))
    }

    /// `symbol_cluster_tail = SMAbv+ SMBlw* | SMBlw+`
    fn symbol_tail(&self, ends: Ends) -> Ends {
        self.star(self.plus(ends, flag(SMABV)), flag(SMBLW)) | self.plus(ends, flag(SMBLW))
    }

    /// `virama_terminated_cluster_tail = consonant_modifiers (IS | RK)`
    fn virama_tail(&self, ends: Ends) -> Ends {
        self.one(self.consonant_modifiers(ends), flag(IS) | flag(RK))
    }

    /// `sakot_terminated_cluster_tail = complex_syllable_middle Sk`
    fn sakot_tail(&self, ends: Ends) -> Ends {
        self.one(self.middle(ends), flag(SK))
    }

    /// `tail = complex_syllable_tail | sakot_terminated_cluster_tail |
    /// symbol_cluster_tail | virama_terminated_cluster_tail`
    fn tail(&self, ends: Ends) -> Ends {
        self.complex_tail(ends)
            | self.sakot_tail(ends)
            | self.symbol_tail(ends)
            | self.virama_tail(ends)
    }

    /// `hieroglyph_cluster = SB* G HR? HM? SE* (J SB* (G HR? HM? SE*)?)*`
    fn hieroglyph(&self) -> Ends {
        let glyph = |ends| {
            let ends = self.opt(self.opt(self.one(ends, flag(G)), flag(HR)), flag(HM));
            self.star(ends, flag(SE))
        };
        let ends = glyph(self.star(HERE, flag(SB)));
        self.repeat(ends, |ends| {
            let joined = self.star(self.one(ends, flag(J)), flag(SB));
            joined | glyph(joined)
        })
    }

    /// The longest match from `at`, and its kind: each rule (but the
    /// lone `FMPst`) with an optional ZWNJ after it.
    fn longest(&self) -> (usize, u32) {
        // `complex_syllable_start = (R | CS)? (B | GB)`
        let start = self.one(self.opt(HERE, flag(R) | flag(CS)), flag(B) | flag(GB));
        let number = self.one(HERE, flag(N));
        let symbol = self.one(HERE, flag(O) | flag(GB) | flag(SB));
        let repha = self.opt(HERE, flag(R));
        let rules = [
            (self.virama_tail(start), VIRAMA_TERMINATED),
            (self.sakot_tail(start), SAKOT_TERMINATED),
            (self.complex_tail(start), STANDARD),
            (self.number_joiner_tail(number), NUMBER_JOINER_TERMINATED),
            (number | self.numeral_tail(number), NUMERAL),
            (symbol | self.tail(symbol), SYMBOL),
            (self.hieroglyph(), HIEROGLYPH),
            (self.one(HERE, flag(FMPST)), NON_CLUSTER),
            (
                self.tail(repha) | self.number_joiner_tail(repha) | self.numeral_tail(repha),
                BROKEN,
            ),
        ];
        let mut best = (0, NON_CLUSTER);
        for (ends, kind) in rules {
            let ends = match kind {
                NON_CLUSTER => ends,
                _ => self.opt(ends, flag(ZWNJ)),
            };
            let len = 64 - ends.leading_zeros() as usize;
            if len > best.0 + 1 {
                best = (len - 1, kind);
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
/// either.
fn topographical(cats: &[u8], cuts: &[(usize, u32)]) -> Vec<u32> {
    let mut masks = vec![0; cats.len()];
    let (mut last_start, mut last) = (0, None);
    let mut start = 0;
    for &(end, kind) in cuts {
        let base = start + usize::from(matches!(cats[start], R | CS));
        let alone = base < end && cats[base] == GB;
        if alone || matches!(kind, HIEROGLYPH | NON_CLUSTER | SYMBOL) {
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

/// The vowels (and vowel signs) that look like another vowel when a vowel
/// sign follows them, and the vowel signs that do it, in order: Sinhala's,
/// Brahmi's, Khojki's, Khudawadi's, Tirhuta's, Modi's and Takri's
/// (Microsoft's `IndicShapingInvalidCluster.txt`).
#[rustfmt::skip]
const LOOKALIKES: [(u32, u32); 41] = [
    (0x0D85, 0x0DCF), (0x0D85, 0x0DD0), (0x0D85, 0x0DD1), (0x0D8B, 0x0DDF),
    (0x0D8D, 0x0DD8), (0x0D8F, 0x0DDF), (0x0D91, 0x0DCA), (0x0D91, 0x0DD9),
    (0x0D91, 0x0DDA), (0x0D91, 0x0DDC), (0x0D91, 0x0DDD), (0x0D91, 0x0DDE),
    (0x0D94, 0x0DDF), (0x11005, 0x11038), (0x1100B, 0x1103E), (0x1100F, 0x11042),
    (0x11200, 0x1122C), (0x11200, 0x11231), (0x11200, 0x11233), (0x11206, 0x1122C),
    (0x1122C, 0x11230), (0x1122C, 0x11231), (0x11240, 0x1122E), (0x112B0, 0x112E0),
    (0x112B0, 0x112E5), (0x112B0, 0x112E6), (0x112B0, 0x112E7), (0x112B0, 0x112E8),
    (0x11481, 0x114B0), (0x1148B, 0x114BA), (0x1148D, 0x114BA), (0x114AA, 0x114B5),
    (0x114AA, 0x114B6), (0x11600, 0x11639), (0x11600, 0x1163A), (0x11601, 0x11639),
    (0x11601, 0x1163A), (0x11680, 0x116AD), (0x11680, 0x116B4), (0x11680, 0x116B5),
    (0x11686, 0x116B2),
];

/// A dotted circle put between a vowel and a vowel sign after it (past
/// the default ignorables between them) that would look like another
/// vowel together, as HarfBuzz puts one before it shapes the text
/// (`_hb_preprocess_text_vowel_constraints`): a vowel sign so put after a
/// vowel is shown on a dotted circle. The vowel sign is then not the
/// first of another pair.
pub(super) fn split_lookalikes(chars: &mut Vec<char>) {
    let ignorable = intl::unicode::is_default_ignorable;
    let mut i = 0;
    while i + 1 < chars.len() {
        let next = (i + 1..chars.len()).find(|&j| !ignorable(chars[j]));
        let pair = next.map(|j| (chars[i] as u32, chars[j] as u32));
        i += 1;
        while i < chars.len() && ignorable(chars[i]) {
            i += 1;
        }
        if pair.is_some_and(|pair| LOOKALIKES.binary_search(&pair).is_ok()) {
            chars.insert(i, DOTTED_CIRCLE);
            i += 2;
            while i < chars.len() && ignorable(chars[i]) {
                i += 1;
            }
        }
    }
}

/// A run of a USE script (normalized), shaped as HarfBuzz's Universal
/// Shaping Engine shapes it: each syllable drawn by the first face that
/// has its first character, a dotted circle put in a syllable that has no
/// base where that face has one. A face with `morx` and no `GSUB` is
/// shaped through its `morx`.
///
/// `None` where the face that draws the run's first letter lists the
/// script's substitutions under the default script or Latin, which
/// HarfBuzz shapes with its default shaper, as the caller does; and where
/// it has `morx` as well as `GSUB` (Apple's Sinhala MN), which HarfBuzz
/// shapes through its `morx`, with no shaper of the script, and stipple
/// through its `GSUB` (see [`super::FaceShaping::morx`]), as before.
pub(super) fn shape(
    chain: &FaceChain,
    piece: &str,
    script: Script,
    size_px: f32,
) -> Option<Vec<PositionedGlyph>> {
    let mut chars: Vec<char> = piece.chars().collect();
    split_lookalikes(&mut chars);
    let kind = RunKind::of(script, piece);
    let mut faces = Faces::new(chain);
    let letter = chars
        .iter()
        .copied()
        .find(|&c| intl::unicode::script::script(c) == script)
        .or(chars.first().copied())?;
    let (idx, _) = faces.first_with(letter)?;
    let info = faces.info(idx);
    let default = info.with_font(chain.face(idx), |font| {
        (info.marks.morx && info.morx.is_none())
            || Tables::of(font, kind)
                .gsub
                .is_some_and(|(tag, _)| matches!(&tag, b"DFLT" | b"latn"))
    })?;
    if default {
        return None;
    }
    let count = chars.len();
    let cats: Vec<u8> = chars.iter().map(|&c| category(c)).collect();
    let marks: Vec<bool> = chars.iter().map(|&c| intl::unicode::is_mark(c)).collect();
    let cuts = syllables(&cats, &marks);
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
    let mut start = 0;
    for (n, &(end, cut)) in cuts.iter().enumerate() {
        let syllable = (n as u32) << 4 | cut;
        // The face of the first character a face has (past a dotted
        // circle put between two vowels), else of the syllable before (a
        // ZWNJ on its own).
        let main = chars[start..end]
            .iter()
            .filter(|&&c| c != DOTTED_CIRCLE)
            .chain(&chars[start..end])
            .find_map(|&c| faces.first_with(c))
            .map_or(glyphs.last().map_or(idx, |g| g.0), |(idx, _)| idx);
        if cut == BROKEN
            && faces.info(main).morx.is_none()
            && let Some(gid) = faces.glyph(main, DOTTED_CIRCLE)
        {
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
            let tables = Tables::of(font, kind);
            let shaped = substitute_run(font, &tables, run, count);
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
    // A dotted circle goes after the repha of its syllable.
    for circle in circles {
        if let Some(mut at) = gl.iter().position(|g| g.syllable == circle.syllable) {
            while gl
                .get(at)
                .is_some_and(|g| g.syllable == circle.syllable && g.cat == R)
            {
                at += 1;
            }
            gl.insert(at, circle);
        }
    }
    for syllable in gl.chunk_by_mut(|a, b| a.syllable == b.syllable) {
        reorder(syllable);
    }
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
/// them for 0.
fn taken(mut shaped: Vec<(Glyph, bool)>, within: u32, cat: u8) -> Vec<Glyph> {
    for syllable in shaped.chunk_by_mut(|a, b| a.0.syllable == b.0.syllable) {
        if let Some((g, _)) = syllable
            .iter_mut()
            .take_while(|(g, _)| within == 0 || g.mask & within != 0)
            .find(|(_, substituted)| *substituted)
        {
            g.cat = cat;
        }
    }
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
