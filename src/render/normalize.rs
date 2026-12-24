//! Text normalized for the font that draws it, as HarfBuzz normalizes it
//! before shaping (`hb-ot-shape-normalize.cc`), in three rounds:
//!
//! 1. A letter followed by marks is decomposed as far as the font has the
//!    parts (`é` as `e` and U+0301), and so is every character in the
//!    scripts whose shapers split their vowel signs (the Indic scripts,
//!    Khmer, Myanmar and the Universal Shaping Engine's).
//! 2. The marks after a letter are put in the order of their combining
//!    classes, HarfBuzz's own for Hebrew, Arabic, Telugu, Thai, Lao and
//!    Tibetan (Hebrew's in the order the SBL Hebrew manual gives; Arabic's
//!    SHADDA first, then its modifier marks).
//! 3. A letter and the marks after it are composed where the font has the
//!    composed character (`e` U+0323 U+0302 as `ệ`); for Hebrew, in a font
//!    whose `GPOS` places no marks, into the presentation forms Unicode
//!    leaves out of composition (`שׁ` as U+FB2A). Not the vowel signs the
//!    first round split.
//!
//! The marks a letter's decomposition brings in are ordered and composed
//! too, in text that had none: `ờ` in a font without it nor `ơ` is `o`,
//! the horn and the grave, then `ò` and the horn, the grave composing past
//! the horn, whose class is lower (HarfBuzz 15.2; 8.3 left such a letter
//! decomposed, unless the text had a mark somewhere).
//!
//! Hangul goes through HarfBuzz's Hangul shaper first ([`prepare_hangul`]:
//! jamo composed into their syllable, a syllable the fonts lack decomposed,
//! tone marks put before their syllable or on a dotted circle), then the
//! first two rounds alone, a character kept wherever its font has it.
//!
//! HarfBuzz normalizes for one font; here each letter and its marks are
//! normalized for the font that draws the letter ([`Fonts::font_for`]), and
//! a letter with no mark after it is decomposed only where no font of the
//! chain has it (HarfBuzz decomposes one its font lacks): the next font of
//! the chain draws it whole. Text with no mark, no jamo and no such letter
//! is left as it is.
//!
//! Which shaper's normalization applies is decided per font, as HarfBuzz
//! decides it ([`Shaper::of`]): the Indic scripts and Myanmar in a font
//! that lists their substitutions under the default script or Latin, say,
//! are normalized as Latin is, and a font shaped with Apple's `morx` table
//! alone, whatever the script.

use intl::unicode::is_mark;
use intl::unicode::script::Script;

#[path = "normalize_tables.rs"]
mod tables;

/// What the text is normalized against: a chain of fonts.
pub(super) trait Fonts {
    /// The font that draws a letter `c` and the marks after it: the first
    /// that has it.
    fn font_for(&mut self, c: char) -> Option<u16>;
    /// Whether `font` has a glyph for `c`.
    fn has(&mut self, font: u16, c: char) -> bool;
    /// Whether `font`'s `GPOS` places Hebrew marks (has a `mark` feature
    /// for the script).
    fn places_hebrew_marks(&mut self, font: u16) -> bool;
    /// The shaper HarfBuzz shapes a run of `script` in `font` with: as its
    /// substitutions decide ([`Shaper::of`]), but the default one for a
    /// font shaped with Apple's `morx` table, whatever else it has (its
    /// `_hb_ot_shaper_dumber`, which normalizes as the default one does).
    fn shaper(&mut self, font: u16, script: Script) -> Shaper;
    /// Whether `font` has a glyph for `c` with no advance (HarfBuzz's
    /// `is_zero_width_char`).
    fn zero_width(&mut self, font: u16, c: char) -> bool;
}

/// Which of HarfBuzz's shapers a run goes through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shaper {
    Default,
    Arabic,
    Hebrew,
    /// Thai and Lao.
    Thai,
    /// The nine Indic scripts.
    Indic,
    Khmer,
    Myanmar,
    /// The Universal Shaping Engine (Sinhala, Tibetan, Balinese …).
    Use,
    Hangul,
}

impl Shaper {
    /// The shaper HarfBuzz shapes a horizontal run of `script` with, in a
    /// font whose substitutions it finds under the script tag `gsub`
    /// (`hb_ot_shaper_categorize`; `None` where the font's `GSUB` lists
    /// neither the script, nor the default script, nor Latin, or it has
    /// none):
    ///
    /// - an Indic script, Myanmar or a script of the Universal Shaping
    ///   Engine goes through the default shaper in a font that lists it
    ///   under the default script (`DFLT`) or Latin, as a font made for no
    ///   script in particular;
    /// - an Indic script goes through the Universal Shaping Engine in a
    ///   font that lists it under Microsoft's tag for it (`dev3`, `bng3` …);
    /// - Myanmar goes through the default shaper too in a font that lists
    ///   it under the tag from before Myanmar's shaping was specified
    ///   (`mymr`, not `mym2`);
    /// - Syriac goes through the default shaper in a font that lists it
    ///   under the default script; Arabic, Thai, Lao, Hebrew, Hangul and
    ///   Khmer each through their own, whatever the font lists.
    ///
    /// HarfBuzz 8.3 does the same, but for the scripts new in Unicode 16
    /// and 17, which it shapes with its default shaper (see
    /// [`super::universal::shapes`]).
    pub(super) fn of(script: Script, gsub: Option<[u8; 4]>) -> Shaper {
        let generic = matches!(gsub, Some(tag) if matches!(&tag, b"DFLT" | b"latn"));
        match script {
            Script::Arabic => Shaper::Arabic,
            Script::Syriac if gsub == Some(*b"DFLT") => Shaper::Default,
            Script::Syriac => Shaper::Arabic,
            Script::Thai | Script::Lao => Shaper::Thai,
            Script::Hebrew => Shaper::Hebrew,
            Script::Hangul => Shaper::Hangul,
            Script::Khmer => Shaper::Khmer,
            Script::Devanagari
            | Script::Bengali
            | Script::Gurmukhi
            | Script::Gujarati
            | Script::Oriya
            | Script::Tamil
            | Script::Telugu
            | Script::Kannada
            | Script::Malayalam => match gsub {
                _ if generic => Shaper::Default,
                Some([.., b'3']) => Shaper::Use,
                _ => Shaper::Indic,
            },
            Script::Myanmar if generic || gsub == Some(*b"mymr") => Shaper::Default,
            Script::Myanmar => Shaper::Myanmar,
            s if super::universal::shapes(s) && !generic => Shaper::Use,
            _ => Shaper::Default,
        }
    }

    /// Whether every character is decomposed where the font has its parts,
    /// not only those followed by marks (HarfBuzz's
    /// `COMPOSED_DIACRITICS_NO_SHORT_CIRCUIT`).
    fn splits_all(self) -> bool {
        matches!(
            self,
            Shaper::Indic | Shaper::Khmer | Shaper::Myanmar | Shaper::Use
        )
    }
}

/// The most marks after one letter that are put in order (HarfBuzz's
/// `HB_OT_SHAPE_MAX_COMBINING_MARKS`): a longer run is left as it is.
const MAX_COMBINING_MARKS: usize = 32;

/// HarfBuzz's combining class of `c`: Unicode's, but for the classes it
/// orders otherwise, and 0 for what isn't a mark
/// (`_hb_modified_combining_class`).
pub(super) fn combining_class(c: char) -> u8 {
    if !mark(c) {
        return 0;
    }
    match c {
        '\u{1A60}' | '\u{0FC6}' => return 254,
        '\u{0F39}' => return 127,
        _ => {}
    }
    match unicode_combining_class(c) {
        // Hebrew, in the SBL Hebrew manual's order: SHIN DOT and SIN DOT,
        // DAGESH, RAFE, HOLAM, the HATAF vowels, TSERE … QAMATS, SHEVA,
        // HIRIQ, QUBUTS, METEG, VARIKA.
        10 => 22,
        11 => 15,
        12 => 16,
        13 => 17,
        14 => 23,
        15 => 18,
        16 => 19,
        17 => 20,
        18 => 21,
        19 => 14,
        20 => 24,
        21 => 12,
        22 => 25,
        23 => 13,
        24 => 10,
        25 => 11,
        // Arabic: SHADDA before the vowels.
        27 => 28,
        28 => 29,
        29 => 30,
        30 => 31,
        31 => 32,
        32 => 33,
        33 => 27,
        // Telugu's length marks, which would otherwise go after the virama.
        84 => 4,
        91 => 5,
        // Thai SARA U and UU before PHINTHU.
        103 => 3,
        // Tibetan: the vowel sign U before I.
        130 => 132,
        132 => 131,
        class => class,
    }
}

/// Unicode's canonical combining class of `c`.
pub(super) fn unicode_combining_class(c: char) -> u8 {
    let u = c as u32;
    let i = tables::CLASSES.partition_point(|&(first, ..)| first <= u);
    match i.checked_sub(1).map(|i| tables::CLASSES[i]) {
        Some((first, n, class)) if u - first < u32::from(n) => class,
        _ => 0,
    }
}

/// `c` decomposed into its first part and the mark (or letter) after it,
/// as Unicode's canonical decomposition mapping gives them (`ǖ` as `ü` and
/// U+0304, `각` as `가` and U+11A8), or into the one character it stands
/// for (but a CJK compatibility ideograph): `None` for a character that
/// doesn't decompose.
fn unicode_decompose(c: char) -> Option<(char, Option<char>)> {
    let u = c as u32;
    let char = |u: u32| char::from_u32(u).unwrap_or(c);
    if (S_BASE..S_BASE + S_COUNT).contains(&u) {
        let s = u - S_BASE;
        let t = s % T_COUNT;
        return Some(if t == 0 {
            let l = L_BASE + s / (V_COUNT * T_COUNT);
            let v = V_BASE + s % (V_COUNT * T_COUNT) / T_COUNT;
            (char(l), Some(char(v)))
        } else {
            (char(u - t), Some(char(T_BASE + t)))
        });
    }
    if let Ok(i) = tables::PAIRS.binary_search_by_key(&u, |&p| tables::pair(p).0) {
        let (_, a, b) = tables::pair(tables::PAIRS[i]);
        return Some((char(a), Some(char(b))));
    }
    let i = tables::SINGLETONS.binary_search_by_key(&u, |p| p.0).ok()?;
    Some((char(tables::SINGLETONS[i].1), None))
}

/// The character `a` and `b` compose into, by Unicode's canonical
/// composition (and Hangul's): `None` where there is none, or it is left
/// out of composition.
fn unicode_compose(a: char, b: char) -> Option<char> {
    let (ua, ub) = (a as u32, b as u32);
    if (L_BASE..L_BASE + L_COUNT).contains(&ua) && (V_BASE..V_BASE + V_COUNT).contains(&ub) {
        let lv = S_BASE + ((ua - L_BASE) * V_COUNT + (ub - V_BASE)) * T_COUNT;
        return char::from_u32(lv);
    }
    if (S_BASE..S_BASE + S_COUNT).contains(&ua)
        && (ua - S_BASE).is_multiple_of(T_COUNT)
        && (T_BASE + 1..T_BASE + T_COUNT).contains(&ub)
    {
        return char::from_u32(ua + ub - T_BASE);
    }
    let pair = |&i: &u16| tables::pair(tables::PAIRS[usize::from(i)]);
    let parts = |i: &u16| {
        let (_, a, b) = pair(i);
        (a, b)
    };
    let i = tables::COMPOSITIONS
        .binary_search_by_key(&(ua, ub), parts)
        .ok()?;
    char::from_u32(pair(&tables::COMPOSITIONS[i]).0)
}

/// Hebrew letters with DAGESH, U+05D0 to U+05EA, as the presentation forms
/// HarfBuzz composes them into (0 for those that have none).
const DAGESH_FORMS: [u16; 27] = [
    0xFB30, 0xFB31, 0xFB32, 0xFB33, 0xFB34, 0xFB35, 0xFB36, 0, 0xFB38, 0xFB39, 0xFB3A, 0xFB3B,
    0xFB3C, 0, 0xFB3E, 0, 0xFB40, 0xFB41, 0, 0xFB43, 0xFB44, 0, 0xFB46, 0xFB47, 0xFB48, 0xFB49,
    0xFB4A,
];

/// The Hebrew presentation forms Unicode leaves out of composition, which
/// HarfBuzz composes a letter and a point into for a font that doesn't
/// place its marks (`compose_hebrew`).
fn hebrew_presentation_form(a: char, b: char) -> Option<char> {
    let form = match (b, a) {
        ('\u{05B4}', '\u{05D9}') => 0xFB1D,
        ('\u{05B7}', '\u{05F2}') => 0xFB1F,
        ('\u{05B7}', '\u{05D0}') => 0xFB2E,
        ('\u{05B8}', '\u{05D0}') => 0xFB2F,
        ('\u{05B9}', '\u{05D5}') => 0xFB4B,
        ('\u{05BC}', '\u{05D0}'..='\u{05EA}') => {
            Some(u32::from(DAGESH_FORMS[a as usize - 0x05D0])).filter(|&f| f != 0)?
        }
        ('\u{05BC}', '\u{FB2A}') => 0xFB2C,
        ('\u{05BC}', '\u{FB2B}') => 0xFB2D,
        ('\u{05BF}', '\u{05D1}') => 0xFB4C,
        ('\u{05BF}', '\u{05DB}') => 0xFB4D,
        ('\u{05BF}', '\u{05E4}') => 0xFB4E,
        ('\u{05C1}', '\u{05E9}') => 0xFB2A,
        ('\u{05C1}', '\u{FB49}') => 0xFB2C,
        ('\u{05C2}', '\u{05E9}') => 0xFB2B,
        ('\u{05C2}', '\u{FB49}') => 0xFB2D,
        _ => return None,
    };
    char::from_u32(form)
}

/// One character of the text being normalized, with the font that draws
/// the letter it goes with.
#[derive(Clone, Copy)]
struct Char {
    c: char,
    font: u16,
}

/// The normalization of one run of text in one script.
struct Normalizer<'a, F: Fonts> {
    /// The run's script.
    run: Script,
    /// The script's own shaper, the one it goes through in a font made for
    /// it.
    script: Shaper,
    fonts: &'a mut F,
    out: Vec<Char>,
}

impl<F: Fonts> Normalizer<'_, F> {
    /// The shaper text in `font` is normalized by (see
    /// [`Fonts::shaper`]): the default one for a font shaped with `morx`,
    /// as HarfBuzz's (Hebrew too: a pointed letter in Raanana, New Peninim,
    /// Corsiva Hebrew or Lucida Grande is the font's `morx` ligature, not a
    /// presentation form it is composed into).
    fn shaper(&mut self, font: u16) -> Shaper {
        if self.script == Shaper::Default {
            Shaper::Default
        } else {
            self.fonts.shaper(font, self.run)
        }
    }

    /// The shaper's decomposition of `c` (`decompose_indic`,
    /// `decompose_khmer`): Unicode's, but for some letters the Indic shaper
    /// keeps whole, and Khmer's vowel signs written in two parts, split
    /// into the part drawn before the consonant and the sign itself.
    fn decomposition(&mut self, c: char, font: u16) -> Option<(char, Option<char>)> {
        match (self.shaper(font), c) {
            (Shaper::Indic, '\u{0931}' | '\u{09DC}' | '\u{09DD}' | '\u{0B94}') => None,
            (Shaper::Khmer, '\u{17BE}' | '\u{17BF}' | '\u{17C0}' | '\u{17C4}' | '\u{17C5}') => {
                Some(('\u{17C1}', Some(c)))
            }
            _ => unicode_decompose(c),
        }
    }

    /// Whether `c` may decompose, for some font.
    fn may_decompose(&self, c: char) -> bool {
        unicode_decompose(c).is_some()
            || (self.script == Shaper::Khmer
                && matches!(c, '\u{17BE}'..='\u{17C0}' | '\u{17C4}' | '\u{17C5}'))
    }

    /// The shaper's composition of `a` and `b` in `font`
    /// (`compose_hebrew`, `compose_indic`, `compose_khmer`, `compose_use`):
    /// none for Hangul, whose shaper composes nothing but jamo
    /// (`HB_OT_SHAPE_NORMALIZATION_MODE_NONE`).
    fn composition(&mut self, a: char, b: char, font: u16) -> Option<char> {
        match self.shaper(font) {
            Shaper::Hangul => None,
            Shaper::Indic | Shaper::Khmer | Shaper::Use if is_mark(a) => None,
            Shaper::Indic if (a, b) == ('\u{09AF}', '\u{09BC}') => Some('\u{09DF}'),
            Shaper::Hebrew => unicode_compose(a, b).or_else(|| {
                let form = hebrew_presentation_form(a, b)?;
                (!self.fonts.places_hebrew_marks(font)).then_some(form)
            }),
            _ => unicode_compose(a, b),
        }
    }

    /// Push `c`'s parts for `font`, as deep as the font has them
    /// (`decompose`): `false`, pushing nothing, where it has none. With
    /// `shortest`, the first decomposition the font has all of.
    fn decompose(&mut self, c: char, font: u16, shortest: bool) -> bool {
        let Some((a, b)) = self.decomposition(c, font) else {
            return false;
        };
        if b.is_some_and(|b| !self.fonts.has(font, b)) {
            return false;
        }
        let has_a = self.fonts.has(font, a);
        let push = |out: &mut Vec<Char>, c: Option<char>| out.extend(c.map(|c| Char { c, font }));
        if shortest && has_a {
            push(&mut self.out, Some(a));
            push(&mut self.out, b);
            return true;
        }
        if self.decompose(a, font, shortest) {
            push(&mut self.out, b);
            return true;
        }
        if has_a {
            push(&mut self.out, Some(a));
            push(&mut self.out, b);
            return true;
        }
        false
    }

    /// Push `c`, decomposed where `font` lacks it, or (`shortest` off) as
    /// deep as the font has its parts (`decompose_current_character`).
    fn push(&mut self, c: char, font: u16, shortest: bool) {
        let kept = shortest && self.fonts.has(font, c);
        if kept || !self.decompose(c, font, shortest) {
            self.out.push(Char { c, font });
        }
    }

    /// The font that draws `c` and the marks after it: the first that has
    /// it, else the first that has its first part.
    fn font_for(&mut self, c: char) -> (u16, bool) {
        match self.fonts.font_for(c) {
            Some(font) => (font, true),
            None => {
                let first = unicode_decompose(c).map(|(a, _)| a);
                (
                    first.and_then(|a| self.fonts.font_for(a)).unwrap_or(0),
                    false,
                )
            }
        }
    }
}

/// `chars`, a run of one script, normalized for the fonts that draw it
/// (see the module's documentation), or `None` where that changes nothing.
pub(super) fn normalize<F: Fonts>(chars: &[char], run: Script, fonts: &mut F) -> Option<Vec<char>> {
    if Shaper::of(run, None) == Shaper::Hangul {
        // The Hangul shaper's jamo and tone marks first, then its
        // normalization, which composes nothing.
        let prepared = prepare_hangul(chars, fonts);
        let text = prepared.as_deref().unwrap_or(chars);
        return normalize_run(text, run, fonts).or(prepared);
    }
    normalize_run(chars, run, fonts)
}

/// [`normalize`] for a run of `run`.
fn normalize_run<F: Fonts>(chars: &[char], run: Script, fonts: &mut F) -> Option<Vec<char>> {
    let script = Shaper::of(run, None);
    let mut n = Normalizer {
        run,
        script,
        fonts,
        out: Vec::new(),
    };
    // Text with no mark is left alone, but in the scripts that split
    // everything, and but a character no font has that decomposes.
    let missing = |n: &mut Normalizer<'_, F>, c: char| {
        may_decompose(c) && n.may_decompose(c) && n.fonts.font_for(c).is_none()
    };
    if !script.splits_all()
        && !chars.iter().any(|&c| mark(c))
        && !chars.iter().any(|&c| missing(&mut n, c))
    {
        return None;
    }
    n.out.reserve(chars.len() + 4);
    // First round: decomposition. A letter and the marks after it are one
    // cluster, normalized for the font that draws the letter.
    let mut all_simple = true;
    let mut i = 0;
    while i < chars.len() {
        let mut end = i + 1;
        while end < chars.len() && mark(chars[end]) {
            end += 1;
        }
        let base = chars[i];
        if end == i + 1 {
            // A letter with no mark after it: kept as it is where a font
            // has it, but in the scripts that split everything.
            if may_decompose(base) && n.may_decompose(base) {
                let (font, has) = n.font_for(base);
                let split = n.shaper(font).splits_all();
                if split || !has {
                    n.push(base, font, !split);
                } else {
                    n.out.push(Char { c: base, font });
                }
            } else {
                n.out.push(Char { c: base, font: 0 });
            }
        } else {
            all_simple = false;
            let (font, _) = n.font_for(base);
            let cluster = &chars[i..end];
            if cluster.iter().any(|&c| is_variation_selector(c)) {
                // HarfBuzz leaves a cluster with a selector as it is.
                n.out.extend(cluster.iter().map(|&c| Char { c, font }));
            } else {
                // As deep as the font has the parts, but in Hangul (whose
                // shaper keeps what the font has).
                let shortest = n.shaper(font) == Shaper::Hangul;
                for &c in cluster {
                    n.push(c, font, shortest);
                }
            }
        }
        i = end;
    }
    // A letter decomposed in text with no mark brings marks in, which are
    // ordered and composed as any (HarfBuzz since 15.2; 8.3 left them as
    // they came, so that a letter's glyphs hung on marks elsewhere in the
    // text).
    if n.out.len() != chars.len() {
        all_simple = false;
    }
    if !all_simple {
        // Second round: the marks after each letter put in order.
        let mut i = 0;
        while i < n.out.len() {
            if combining_class(n.out[i].c) == 0 {
                i += 1;
                continue;
            }
            let mut end = i + 1;
            while end < n.out.len() && combining_class(n.out[end].c) != 0 {
                end += 1;
            }
            if end - i <= MAX_COMBINING_MARKS {
                let shaper = n.shaper(n.out[i].font);
                let marks = &mut n.out[i..end];
                // A stable insertion sort, as HarfBuzz's: a few marks.
                for k in 1..marks.len() {
                    let mut j = k;
                    while j > 0 && combining_class(marks[j - 1].c) > combining_class(marks[j].c) {
                        marks.swap(j - 1, j);
                        j -= 1;
                    }
                }
                match shaper {
                    Shaper::Hebrew => reorder_hebrew_marks(marks),
                    Shaper::Arabic => reorder_arabic_marks(marks),
                    _ => {}
                }
            }
            i = end;
        }
        // Third round: each mark composed with the letter before it, where
        // nothing between them is of its class or above it and the font has
        // the composed character.
        let decomposed = std::mem::take(&mut n.out);
        let mut out: Vec<Char> = Vec::with_capacity(decomposed.len());
        let mut last_class = 0;
        let mut starter = 0;
        for (k, ch) in decomposed.into_iter().enumerate() {
            let class = combining_class(ch.c);
            if k > 0 && mark(ch.c) && (starter + 1 == out.len() || last_class < class) {
                let font = out[starter].font;
                if let Some(ab) = n.composition(out[starter].c, ch.c, font)
                    && n.fonts.has(font, ab)
                {
                    out[starter].c = ab;
                    continue;
                }
            }
            out.push(ch);
            last_class = class;
            if class == 0 {
                starter = out.len() - 1;
            }
        }
        n.out = out;
    }
    let out = n.out;
    let changed = out.len() != chars.len() || out.iter().zip(chars).any(|(o, &c)| o.c != c);
    changed.then(|| out.into_iter().map(|o| o.c).collect())
}

/// Whether `c` decomposes, so that a font that lacks it may draw it by its
/// parts (see [`normalize`]).
pub(super) fn decomposes(c: char) -> bool {
    may_decompose(c) && unicode_decompose(c).is_some()
}

/// Whether `c` may have a decomposition, by a look at its code point: not
/// below U+00C0, not a CJK ideograph nor a Hangul syllable (which jamo
/// composition takes care of).
fn may_decompose(c: char) -> bool {
    c >= '\u{00C0}' && !matches!(c, '\u{3400}'..='\u{9FFF}' | '\u{AC00}'..='\u{D7A3}')
}

/// Whether `c` is a mark (Unicode's general category M): the characters
/// below U+0300, the CJK ideographs and the Hangul syllables answered
/// without looking.
fn mark(c: char) -> bool {
    !(c < '\u{0300}'
        || ('\u{3400}'..='\u{9FFF}').contains(&c)
        || ('\u{AC00}'..='\u{D7A3}').contains(&c))
        && is_mark(c)
}

fn is_variation_selector(c: char) -> bool {
    matches!(c, '\u{180B}'..='\u{180D}' | '\u{180F}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
}

/// Hebrew: PATAH or QAMATS, then SHEVA or HIRIQ, then METEG or a mark
/// below, have the last two swapped (`reorder_marks_hebrew`).
fn reorder_hebrew_marks(marks: &mut [Char]) {
    for i in 2..marks.len() {
        let class = |k: usize| combining_class(marks[k].c);
        if matches!(class(i - 2), 20 | 21)
            && matches!(class(i - 1), 22 | 23)
            && matches!(class(i), 25 | 220)
        {
            marks.swap(i - 1, i);
            break;
        }
    }
}

/// Arabic's modifier combining marks (UAX #53's MCM), which go before the
/// other marks of their class.
fn is_modifier_mark(c: char) -> bool {
    matches!(
        c,
        '\u{0654}'
            | '\u{0655}'
            | '\u{0658}'
            | '\u{06DC}'
            | '\u{06E3}'
            | '\u{06E7}'
            | '\u{06E8}'
            | '\u{08CA}'
            | '\u{08CB}'
            | '\u{08CD}'
            | '\u{08CE}'
            | '\u{08CF}'
            | '\u{08D3}'
            | '\u{08F3}'
    )
}

/// Arabic: the modifier marks of class 220, then those of 230, moved to the
/// start of the marks (`reorder_marks_arabic`).
fn reorder_arabic_marks(marks: &mut [Char]) {
    let mut start = 0;
    let mut i = 0;
    for class in [220, 230] {
        while i < marks.len() && combining_class(marks[i].c) < class {
            i += 1;
        }
        if i == marks.len() {
            break;
        }
        if combining_class(marks[i].c) > class {
            continue;
        }
        let mut j = i;
        while j < marks.len()
            && combining_class(marks[j].c) == class
            && is_modifier_mark(marks[j].c)
        {
            j += 1;
        }
        if i == j {
            continue;
        }
        marks[start..j].rotate_right(j - i);
        start += j - i;
        i = j;
    }
}

// Conjoining jamo (UAX #15's Hangul composition).
const S_BASE: u32 = 0xAC00;
const L_BASE: u32 = 0x1100;
const V_BASE: u32 = 0x1161;
const T_BASE: u32 = 0x11A7;
const L_COUNT: u32 = 19;
const V_COUNT: u32 = 21;
const T_COUNT: u32 = 28;
const S_COUNT: u32 = L_COUNT * V_COUNT * T_COUNT;

fn is_l(c: char) -> bool {
    matches!(c, '\u{1100}'..='\u{115F}' | '\u{A960}'..='\u{A97C}')
}

fn is_v(c: char) -> bool {
    matches!(c, '\u{1160}'..='\u{11A7}' | '\u{D7B0}'..='\u{D7C6}')
}

fn is_t(c: char) -> bool {
    matches!(c, '\u{11A8}'..='\u{11FF}' | '\u{D7CB}'..='\u{D7FB}')
}

/// HarfBuzz's Hangul tone marks, U+302E and U+302F.
fn is_tone(c: char) -> bool {
    matches!(c, '\u{302E}' | '\u{302F}')
}

/// What a tone mark with no syllable before it is drawn on.
const DOTTED_CIRCLE: char = '\u{25CC}';

/// Hangul as HarfBuzz's Hangul shaper prepares it (`preprocess_text_hangul`),
/// each syllable for the font that draws it:
///
/// - Conjoining jamo are composed into the syllable they spell where the
///   font that draws the leading consonant has it: a leading consonant and
///   a vowel, with a trailing consonant if one follows, and a syllable of a
///   consonant and a vowel with a trailing consonant after it. Jamo that
///   can't be composed whole are left as they are, for the font's `ljmo`,
///   `vjmo` and `tjmo`.
/// - A syllable no font has is decomposed into its jamo where the font of
///   its leading consonant has them all, and so is one followed by a
///   trailing consonant it doesn't compose with (Old Hangul), which then
///   goes with it.
/// - A tone mark after a syllable (or a dotted circle) is put before it,
///   where it is drawn, unless its glyph has no advance (it is drawn over
///   the syllable then). A tone mark after anything else is drawn on a
///   dotted circle, where its font has one: after it, or before it for a
///   glyph with no advance.
///
/// Whether HarfBuzz shapes Hangul in `font` with its Hangul shaper (not in
/// a font shaped with `morx`).
fn by_hangul(fonts: &mut impl Fonts, font: u16) -> bool {
    fonts.shaper(font, Script::Hangul) == Shaper::Hangul
}

/// Not in a font shaped with `morx` alone, which HarfBuzz doesn't shape as
/// Hangul. `None` where nothing changes.
fn prepare_hangul(chars: &[char], fonts: &mut impl Fonts) -> Option<Vec<char>> {
    let hangul = |c: char| is_l(c) || is_v(c) || is_t(c) || is_tone(c) || is_syllable(c);
    if !chars.iter().any(|&c| hangul(c)) {
        return None;
    }
    let combining = |c: char, base: u32, count: u32| (base..base + count).contains(&(c as u32));
    let combining_t = |c: char| combining(c, T_BASE + 1, T_COUNT - 1);
    let jamo = |u: u32| char::from_u32(u).unwrap_or(DOTTED_CIRCLE);
    let mut out = Vec::with_capacity(chars.len() + 1);
    let mut changed = false;
    // The syllable last put out, `out[start..end]` (none where `start` isn't
    // below `end`), and the font that draws it.
    let (mut start, mut end, mut drawn_by) = (0, 0, 0);
    let mut i = 0;
    while i < chars.len() {
        let u = chars[i];
        let next = chars.get(i + 1).copied();
        if is_tone(u) {
            if start < end && end == out.len() {
                let font = match fonts.has(drawn_by, u) {
                    true => drawn_by,
                    false => fonts.font_for(u).unwrap_or(drawn_by),
                };
                if by_hangul(fonts, drawn_by) && !fonts.zero_width(font, u) {
                    out.insert(start, u);
                    changed = true;
                } else {
                    out.push(u);
                }
            } else {
                let font = fonts.font_for(u).unwrap_or(0);
                if by_hangul(fonts, font) && fonts.has(font, DOTTED_CIRCLE) {
                    match fonts.zero_width(font, u) {
                        true => out.extend([DOTTED_CIRCLE, u]),
                        false => out.extend([u, DOTTED_CIRCLE]),
                    }
                    changed = true;
                } else {
                    out.push(u);
                }
            }
            (start, end) = (out.len(), out.len());
            i += 1;
            continue;
        }
        start = out.len();
        if is_l(u)
            && let Some(v) = next.filter(|&v| is_v(v))
        {
            let t = chars.get(i + 2).copied().filter(|&t| is_t(t));
            let len = if t.is_some() { 3 } else { 2 };
            let font = fonts.font_for(u);
            drawn_by = font.unwrap_or(0);
            let morx = !by_hangul(fonts, drawn_by);
            if combining(u, L_BASE, L_COUNT)
                && combining(v, V_BASE, V_COUNT)
                && t.is_none_or(combining_t)
            {
                let index = t.map_or(0, |t| t as u32 - T_BASE);
                let s = S_BASE
                    + ((u as u32 - L_BASE) * V_COUNT + (v as u32 - V_BASE)) * T_COUNT
                    + index;
                if let (Some(s), Some(font)) = (char::from_u32(s), font)
                    && !morx
                    && fonts.has(font, s)
                {
                    out.push(s);
                    changed = true;
                    end = start + 1;
                    i += len;
                    continue;
                }
            }
            out.extend_from_slice(&chars[i..i + len]);
            end = start + len;
            i += len;
            continue;
        }
        if is_syllable(u) {
            let s = u as u32 - S_BASE;
            let (l, v, t) = (
                s / (V_COUNT * T_COUNT),
                s % (V_COUNT * T_COUNT) / T_COUNT,
                s % T_COUNT,
            );
            let font = fonts.font_for(u);
            if font.is_some_and(|font| !by_hangul(fonts, font)) {
                out.push(u);
                i += 1;
                continue;
            }
            if t == 0
                && let Some(trailing) = next.filter(|&c| combining_t(c))
                && let Some(lvt) = char::from_u32(u as u32 + (trailing as u32 - T_BASE))
                && let Some(by) = font.or_else(|| fonts.font_for(lvt))
                && fonts.has(by, lvt)
            {
                out.push(lvt);
                changed = true;
                (end, drawn_by) = (start + 1, by);
                i += 2;
                continue;
            }
            let old_trailing = t == 0 && next.is_some_and(is_t);
            if font.is_none() || old_trailing {
                let parts = [jamo(L_BASE + l), jamo(V_BASE + v), jamo(T_BASE + t)];
                let parts = &parts[..if t == 0 { 2 } else { 3 }];
                let by = font.or_else(|| fonts.font_for(parts[0])).unwrap_or(0);
                if by_hangul(fonts, by) && parts.iter().all(|&c| fonts.has(by, c)) {
                    out.extend_from_slice(parts);
                    changed = true;
                    i += 1;
                    if font.is_some() && old_trailing {
                        // The trailing consonant goes with the syllable.
                        out.extend(next);
                        i += 1;
                    }
                    (end, drawn_by) = (out.len(), by);
                    continue;
                }
            }
            if let Some(font) = font {
                (end, drawn_by) = (start + 1, font);
            }
        } else if u == DOTTED_CIRCLE {
            // A tone mark's base already (HarfBuzz since 15.2).
            (end, drawn_by) = (start + 1, fonts.font_for(u).unwrap_or(0));
        }
        out.push(u);
        i += 1;
    }
    changed.then_some(out)
}

fn is_syllable(c: char) -> bool {
    (S_BASE..S_BASE + S_COUNT).contains(&(c as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fonts of the characters given, each a string of what it has and
    /// whether it places Hebrew marks; whether they are shaped by `morx`.
    struct Have(Vec<(&'static str, bool)>, bool);

    impl Fonts for Have {
        fn font_for(&mut self, c: char) -> Option<u16> {
            self.0
                .iter()
                .position(|(s, _)| s.contains(c))
                .map(|i| i as u16)
        }
        fn has(&mut self, font: u16, c: char) -> bool {
            self.0[usize::from(font)].0.contains(c)
        }
        fn places_hebrew_marks(&mut self, font: u16) -> bool {
            self.0[usize::from(font)].1
        }
        fn shaper(&mut self, _: u16, script: Script) -> Shaper {
            if self.1 {
                Shaper::Default
            } else {
                Shaper::of(script, None)
            }
        }
        /// The combining marks of a font that has them have no advance
        /// (U+302F's, say), the rest have one (U+302E's).
        fn zero_width(&mut self, font: u16, c: char) -> bool {
            self.has(font, c) && c != '\u{302E}' && intl::unicode::is_mark(c)
        }
    }

    fn norm(text: &str, script: Script, fonts: Vec<(&'static str, bool)>) -> String {
        normalized(text, script, Have(fonts, false))
    }

    fn normalized(text: &str, script: Script, mut fonts: Have) -> String {
        let chars: Vec<char> = text.chars().collect();
        match normalize(&chars, script, &mut fonts) {
            Some(out) => out.into_iter().collect(),
            None => text.to_string(),
        }
    }

    /// A letter no font has is drawn as its parts where one has them, as
    /// HarfBuzz draws a letter its font lacks; one a font has stays whole.
    #[test]
    fn a_letter_no_font_has_is_decomposed() {
        let greek = vec![("\u{395}\u{313}", false)];
        assert_eq!(norm("\u{1F18}", Script::Greek, greek), "\u{395}\u{313}");
        let both = vec![("\u{395}\u{313}", false), ("\u{1F18}", false)];
        assert_eq!(norm("\u{1F18}", Script::Greek, both), "\u{1F18}");
    }

    /// A font shaped by `morx` is normalized as Latin is: no jamo composed,
    /// no vowel sign split, no Hebrew presentation form (its `morx`
    /// ligature draws the pointed letter).
    #[test]
    fn a_morx_font_is_normalized_as_harfbuzz_normalizes_it() {
        let morx = |s| Have(vec![(s, false)], true);
        let shin = "\u{5E9}\u{5C1}";
        let forms = morx("\u{5E9}\u{5C1}\u{FB2A}");
        assert_eq!(normalized(shin, Script::Hebrew, forms), shin);
        let o = "\u{995}\u{9CB}";
        let bengali = morx("\u{995}\u{9C7}\u{9BE}\u{9CB}");
        assert_eq!(normalized(o, Script::Bengali, bengali), o);
        let lvt = "\u{1100}\u{1161}\u{11A8}";
        assert_eq!(normalized(lvt, Script::Hangul, morx("\u{1100}각")), lvt);
        assert_eq!(normalized("e\u{301}", Script::Latin, morx("eé")), "é");
    }

    #[test]
    fn pairs_decompose_and_compose_as_unicode_maps_them() {
        assert_eq!(unicode_decompose('ǖ'), Some(('ü', Some('\u{304}'))));
        assert_eq!(unicode_decompose('ệ'), Some(('ẹ', Some('\u{302}'))));
        assert_eq!(unicode_decompose('각'), Some(('가', Some('\u{11A8}'))));
        assert_eq!(
            unicode_decompose('가'),
            Some(('\u{1100}', Some('\u{1161}')))
        );
        assert_eq!(unicode_decompose('\u{2126}'), Some(('Ω', None)));
        assert_eq!(
            unicode_decompose('\u{FB2C}'),
            Some(('\u{FB49}', Some('\u{5C1}')))
        );
        assert_eq!(unicode_decompose('e'), None);
        assert_eq!(unicode_compose('e', '\u{301}'), Some('é'));
        assert_eq!(unicode_compose('ẹ', '\u{302}'), Some('ệ'));
        assert_eq!(unicode_compose('가', '\u{11A8}'), Some('각'));
        // ệ is ẹ and a circumflex, not ê and a dot.
        assert_eq!(unicode_compose('ê', '\u{323}'), None);
        // Nor what Unicode leaves out of composition.
        assert_eq!(unicode_compose('\u{5E9}', '\u{5C1}'), None);
        assert_eq!(unicode_compose('\u{915}', '\u{93C}'), None);
    }

    /// The tables are Unicode's mappings and classes as `intl` has them:
    /// each character's decomposition is its NFD, the characters that
    /// compose are those NFC composes, no other decomposes (but the CJK
    /// compatibility ideographs, which are left out), and each character's
    /// class is `intl`'s. Where they differ, the tables `intl`'s data gives
    /// are printed, to paste in.
    #[test]
    fn the_tables_are_unicodes() {
        use intl::unicode::{is_nfd, nfc, nfd};
        let full = |c: char| match is_nfd(std::iter::once(c)) {
            true => vec![c],
            false => nfd(std::iter::once(c)).collect::<Vec<char>>(),
        };
        let cjk = |u: u32| (0xF900..=0xFAFF).contains(&u) || (0x2F800..=0x2FA1F).contains(&u);
        let hangul = |u: u32| (S_BASE..S_BASE + S_COUNT).contains(&u);
        let mut decomposes: std::collections::HashMap<Vec<char>, char> = Default::default();
        let chars = || (0..0x11_0000u32).filter_map(char::from_u32);
        for c in chars().filter(|&c| !cjk(c as u32) && !hangul(c as u32)) {
            let d = full(c);
            if d != [c] {
                decomposes.entry(d).or_insert(c);
            }
        }
        // Each mapping as Unicode has it: the last part of the full
        // decomposition, after the character the rest stands for.
        let (mut pairs, mut singletons, mut compositions) = (Vec::new(), Vec::new(), Vec::new());
        for c in chars().filter(|&c| !cjk(c as u32) && !hangul(c as u32)) {
            let d = full(c);
            // A character that stands for another (Å ANGSTROM SIGN for Å)
            // composes into it.
            let mut nfc_c = nfc(std::iter::once(c));
            let stands_for = match (nfc_c.next(), nfc_c.next()) {
                (Some(other), None) if other != c => Some(other),
                _ => None,
            };
            match (d.len(), stands_for) {
                (1, None) => {}
                (_, Some(other)) => singletons.push((c as u32, other as u32)),
                (n, None) => {
                    let rest = &d[..n - 1];
                    let mut composed = nfc(rest.iter().copied());
                    let first = match (rest, composed.next(), composed.next()) {
                        ([one], ..) => *one,
                        (_, Some(one), None) => one,
                        _ => decomposes[rest],
                    };
                    let pair = (c as u32, first as u32, d[n - 1] as u32);
                    if nfc([first, d[n - 1]].into_iter()).eq(std::iter::once(c)) {
                        compositions.push(pair);
                    }
                    pairs.push(pair);
                }
            }
        }
        compositions.sort_by_key(|&(_, a, b)| (a, b));
        let indices: Vec<u16> = compositions
            .iter()
            .map(|p| pairs.iter().position(|q| q == p).unwrap() as u16)
            .collect();
        // The runs of one combining class.
        let mut classes: Vec<(u32, u8, u8)> = Vec::new();
        for c in chars() {
            let class = intl::unicode::canonical_combining_class(c);
            assert_eq!(unicode_combining_class(c), class, "{c:?}");
            match classes.last_mut() {
                Some((first, n, k)) if *k == class && *first + u32::from(*n) == c as u32 => *n += 1,
                _ if class != 0 => classes.push((c as u32, 1, class)),
                _ => {}
            }
        }
        let same = tables::PAIRS.map(tables::pair) == pairs[..]
            && singletons == tables::SINGLETONS
            && indices == tables::COMPOSITIONS
            && classes == tables::CLASSES;
        if !same {
            eprintln!("PAIRS ({}): {pairs:04X?}", pairs.len());
            eprintln!("COMPOSITIONS ({}): {indices:?}", indices.len());
            eprintln!("SINGLETONS ({}): {singletons:04X?}", singletons.len());
            eprintln!("CLASSES ({}): {classes:04X?}", classes.len());
        }
        assert!(same, "the tables aren't intl's (see above)");
    }

    /// A letter and its accent, written apart, as the font's one glyph for
    /// both, where it has it: through the accents' order (the dot below
    /// first), and not where the font lacks the composed letter.
    #[test]
    fn a_letter_and_its_accents_compose_where_the_font_has_both() {
        let latin = |s| vec![(s, false)];
        assert_eq!(
            norm("Ame\u{301}lie", Script::Latin, latin("Amelieé\u{301}")),
            "Amélie"
        );
        assert_eq!(
            norm("e\u{302}\u{323}", Script::Latin, latin("eẹệ\u{302}\u{323}")),
            "ệ"
        );
        assert_eq!(
            norm("e\u{301}", Script::Latin, latin("e\u{301}")),
            "e\u{301}"
        );
        // é decomposed, its parts reordered with the dot, and composed again.
        assert_eq!(
            norm("é\u{323}", Script::Latin, latin("eéẹ\u{301}\u{323}")),
            "ẹ\u{301}"
        );
        // For the font that draws the letter.
        let two = vec![("e\u{301}", false), ("eé", false)];
        assert_eq!(norm("e\u{301}", Script::Latin, two), "e\u{301}");
        assert_eq!(norm("Amelie", Script::Latin, latin("")), "Amelie");
    }

    /// Hebrew points in HarfBuzz's order (SHIN DOT before QAMATS, DAGESH
    /// before SHEVA), and composed into presentation forms only for a font
    /// that doesn't place its marks.
    #[test]
    fn hebrew_points_are_ordered_and_composed_as_harfbuzz_does() {
        let shin_qamats_dot = "\u{5E9}\u{5B8}\u{5C1}";
        let font = "\u{5E9}\u{5B8}\u{5C1}\u{FB2A}";
        assert_eq!(
            norm(shin_qamats_dot, Script::Hebrew, vec![(font, true)]),
            "\u{5E9}\u{5C1}\u{5B8}"
        );
        assert_eq!(
            norm(shin_qamats_dot, Script::Hebrew, vec![(font, false)]),
            "\u{FB2A}\u{5B8}"
        );
        // BET, SHEVA, DAGESH: DAGESH first, then BET with DAGESH.
        assert_eq!(
            norm(
                "\u{5D1}\u{5B0}\u{5BC}",
                Script::Hebrew,
                vec![("\u{5D1}\u{5B0}\u{5BC}", true)]
            ),
            "\u{5D1}\u{5BC}\u{5B0}"
        );
        assert_eq!(
            norm(
                "\u{5D1}\u{5B0}\u{5BC}",
                Script::Hebrew,
                vec![("\u{5D1}\u{5B0}\u{5BC}\u{FB31}", false)]
            ),
            "\u{FB31}\u{5B0}"
        );
        // PATAH, HIRIQ, METEG: METEG before HIRIQ.
        assert_eq!(
            norm(
                "\u{5D1}\u{5B7}\u{5B4}\u{5BD}",
                Script::Hebrew,
                vec![("", true)]
            ),
            "\u{5D1}\u{5B7}\u{5BD}\u{5B4}"
        );
    }

    #[test]
    fn arabic_shadda_goes_before_the_vowels() {
        assert_eq!(
            norm("\u{644}\u{650}\u{651}", Script::Arabic, vec![("", false)]),
            "\u{644}\u{651}\u{650}"
        );
        // HAMZA ABOVE, a modifier, before the other marks above.
        assert_eq!(
            norm(
                "\u{627}\u{64E}\u{654}",
                Script::Arabic,
                vec![("\u{627}", false)]
            ),
            "\u{627}\u{654}\u{64E}"
        );
    }

    /// The Indic scripts' vowel signs in two parts are split where the font
    /// has the parts, and not joined again; a letter with a nukta Unicode
    /// leaves out of composition is split too.
    #[test]
    fn indic_vowel_signs_split_and_stay_split() {
        let font = vec![("\u{995}\u{9C7}\u{9BE}\u{9CB}", false)];
        assert_eq!(
            norm("\u{995}\u{9CB}", Script::Bengali, font),
            "\u{995}\u{9C7}\u{9BE}"
        );
        assert_eq!(
            norm(
                "\u{958}",
                Script::Devanagari,
                vec![("\u{915}\u{93C}\u{958}", false)]
            ),
            "\u{915}\u{93C}"
        );
        // Khmer's OE: the part before the consonant, then the sign.
        assert_eq!(
            norm(
                "\u{1780}\u{17BE}",
                Script::Khmer,
                vec![("\u{1780}\u{17C1}\u{17BE}", false)]
            ),
            "\u{1780}\u{17C1}\u{17BE}"
        );
        // Bengali YYA, which HarfBuzz composes though Unicode doesn't.
        assert_eq!(
            norm(
                "\u{9AF}\u{9BC}",
                Script::Bengali,
                vec![("\u{9AF}\u{9BC}\u{9DF}", false)]
            ),
            "\u{9DF}"
        );
    }

    #[test]
    fn jamo_compose_into_their_syllable_where_the_font_has_it() {
        let lvt = "\u{1100}\u{1161}\u{11A8}";
        assert_eq!(norm(lvt, Script::Hangul, vec![("\u{1100}각", false)]), "각");
        assert_eq!(norm(lvt, Script::Hangul, vec![("\u{1100}가", false)]), lvt);
        assert_eq!(
            norm("가\u{11A8}", Script::Hangul, vec![("가각", false)]),
            "각"
        );
        assert_eq!(
            norm(
                "\u{1100}\u{1161}",
                Script::Hangul,
                vec![("\u{1100}가", false)]
            ),
            "가"
        );
    }

    /// A syllable no font has is drawn as its jamo where a font has them,
    /// as HarfBuzz's Hangul shaper draws it; and a syllable followed by a
    /// trailing consonant it doesn't compose with (Old Hangul's U+11F0) is
    /// split for the three to be shaped together.
    #[test]
    fn a_syllable_no_font_has_is_drawn_as_its_jamo() {
        let jamo = vec![("\u{1100}\u{1161}\u{11A8}", false)];
        assert_eq!(norm("각", Script::Hangul, jamo), "\u{1100}\u{1161}\u{11A8}");
        let both = vec![("\u{1100}\u{1161}\u{11A8}", false), ("각", false)];
        assert_eq!(norm("각", Script::Hangul, both), "각");
        let old = vec![("가\u{1100}\u{1161}\u{11F0}", false)];
        assert_eq!(
            norm("가\u{11F0}", Script::Hangul, old),
            "\u{1100}\u{1161}\u{11F0}"
        );
    }

    /// A tone mark goes before the syllable it follows, unless its glyph
    /// has no advance (U+302F in these fonts); after anything else, it is
    /// drawn on a dotted circle, as HarfBuzz's Hangul shaper draws it.
    #[test]
    fn a_tone_mark_goes_before_its_syllable_or_on_a_dotted_circle() {
        let korean = || vec![("가각\u{1100}\u{302E}\u{302F}\u{25CC}", false)];
        assert_eq!(norm("가\u{302E}", Script::Hangul, korean()), "\u{302E}가");
        assert_eq!(norm("가\u{302F}", Script::Hangul, korean()), "가\u{302F}");
        // A syllable composed from its jamo, then the tone mark before it.
        assert_eq!(
            norm("\u{1100}\u{1161}\u{11A8}\u{302E}", Script::Hangul, korean()),
            "\u{302E}각"
        );
        // A dotted circle where no syllable comes before: after the tone
        // mark, or under it for one with no advance.
        assert_eq!(
            norm("\u{302E}", Script::Hangul, korean()),
            "\u{302E}\u{25CC}"
        );
        assert_eq!(
            norm("\u{302F}", Script::Hangul, korean()),
            "\u{25CC}\u{302F}"
        );
        assert_eq!(
            norm("\u{1100}\u{302E}", Script::Hangul, korean()),
            "\u{1100}\u{302E}\u{25CC}"
        );
        assert_eq!(
            norm("가\u{302E}\u{302E}", Script::Hangul, korean()),
            "\u{302E}가\u{302E}\u{25CC}"
        );
        // A dotted circle is a syllable already.
        assert_eq!(
            norm("\u{25CC}\u{302E}", Script::Hangul, korean()),
            "\u{302E}\u{25CC}"
        );
        // No dotted circle in the font: left as it is.
        let bare = vec![("가\u{302E}", false)];
        assert_eq!(norm("\u{302E}", Script::Hangul, bare), "\u{302E}");
        // Not in a font shaped by `morx`.
        let morx = Have(vec![("가\u{302E}\u{25CC}", false)], true);
        assert_eq!(normalized("가\u{302E}", Script::Hangul, morx), "가\u{302E}");
    }

    /// Marks after a syllable are put in order of their classes and kept
    /// as they are where the font has them: HarfBuzz's Hangul shaper
    /// decomposes only what the font lacks and composes nothing.
    #[test]
    fn hangul_marks_are_ordered_but_not_composed() {
        let font = || vec![("가e\u{301}\u{323}é", false)];
        assert_eq!(
            norm("가\u{301}\u{323}", Script::Hangul, font()),
            "가\u{323}\u{301}"
        );
        // A tone mark after a syllable with a mark has no syllable before
        // it, and its class (224) puts it before the acute.
        let tone = vec![("가\u{301}\u{302E}\u{25CC}", false)];
        assert_eq!(
            norm("가\u{301}\u{302E}", Script::Hangul, tone),
            "가\u{302E}\u{301}\u{25CC}"
        );
    }

    /// A letter decomposed for a font that lacks it, in text with no mark,
    /// is composed again as far as the font has the parts, as HarfBuzz 15.2
    /// does: `ờ` is `ò` and the horn, the grave composing past the horn.
    #[test]
    fn a_letter_decomposed_in_text_without_marks_is_composed_again() {
        let latin = || vec![("Mio\u{31B}\u{300}ò", false)];
        assert_eq!(norm("Mờ", Script::Latin, latin()), "Mò\u{31B}");
        assert_eq!(norm("Mời", Script::Latin, latin()), "Mò\u{31B}i");
        // And ordered: SHIN with DAGESH and SHIN DOT, the dot first.
        let hebrew = vec![("\u{5E9}\u{5BC}\u{5C1}", true)];
        assert_eq!(
            norm("\u{FB2C}", Script::Hebrew, hebrew),
            "\u{5E9}\u{5C1}\u{5BC}"
        );
        // NNNA, split by the Indic shaper, composed again where the font
        // has it.
        let nnna = vec![("\u{928}\u{93C}\u{929}", false)];
        assert_eq!(norm("\u{929}", Script::Devanagari, nnna), "\u{929}");
    }
}
