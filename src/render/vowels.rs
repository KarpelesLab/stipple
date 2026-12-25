//! The dotted circles HarfBuzz puts in a vowel written with a vowel sign
//! that together look like another vowel (`_hb_preprocess_text_vowel_constraints`,
//! which its `gen-vowel-constraints.py` makes from Microsoft's
//! `IndicShapingInvalidCluster.txt`): Devanagari's A and its vowel sign AA
//! look like its AA, so the sign is drawn on a dotted circle of its own.
//!
//! HarfBuzz's Indic shaper and its Universal Shaping Engine do this before
//! they normalize the text, in the scripts they shape that have such
//! vowels; its Khmer and Myanmar shapers, its default one and a font
//! shaped with `morx` don't. The pairs are each script's own: a pair's
//! characters count in a run of their script alone. The default ignorables
//! between them (joiners, selectors) are skipped over, as HarfBuzz 15.2
//! skips them; 8.3 read the pair only with nothing between.

use intl::unicode::script::Script;

/// The character put between a vowel and its sign.
pub(super) const DOTTED_CIRCLE: char = '\u{25CC}';

/// A vowel (or vowel sign) and the vowel sign after it that together look
/// like another vowel, each pair `first << 8 | (second & 0xFF)` (the two
/// are in the same block of 256), in order.
static PAIRS: [u32; 99] = packed(&LIST);

const fn packed<const N: usize>(list: &[(u32, u32); N]) -> [u32; N] {
    let mut out = [0; N];
    let mut i = 0;
    while i < N {
        let (first, second) = list[i];
        assert!(first >> 8 == second >> 8, "a pair spans two blocks");
        out[i] = first << 8 | (second & 0xFF);
        assert!(i == 0 || out[i - 1] < out[i], "the pairs are out of order");
        i += 1;
    }
    out
}

#[rustfmt::skip]
const LIST: [(u32, u32); 99] = [
    // Devanagari
    (0x0905, 0x093A), (0x0905, 0x093B), (0x0905, 0x093E), (0x0905, 0x0945), (0x0905, 0x0946),
    (0x0905, 0x0949), (0x0905, 0x094A), (0x0905, 0x094B), (0x0905, 0x094C), (0x0905, 0x094F),
    (0x0905, 0x0956), (0x0905, 0x0957), (0x0906, 0x093A), (0x0906, 0x0945), (0x0906, 0x0946),
    (0x0906, 0x0947), (0x0906, 0x0948), (0x0909, 0x0941), (0x090F, 0x0945), (0x090F, 0x0946),
    (0x090F, 0x0947),
    // Bengali
    (0x0985, 0x09BE), (0x098B, 0x09C3), (0x098C, 0x09E2),
    // Gurmukhi
    (0x0A05, 0x0A3E), (0x0A05, 0x0A48), (0x0A05, 0x0A4C), (0x0A72, 0x0A3F), (0x0A72, 0x0A40),
    (0x0A72, 0x0A47), (0x0A73, 0x0A41), (0x0A73, 0x0A42), (0x0A73, 0x0A4B),
    // Gujarati
    (0x0A85, 0x0ABE), (0x0A85, 0x0AC5), (0x0A85, 0x0AC7), (0x0A85, 0x0AC8), (0x0A85, 0x0AC9),
    (0x0A85, 0x0ACB), (0x0A85, 0x0ACC), (0x0AC5, 0x0ABE),
    // Oriya
    (0x0B05, 0x0B3E), (0x0B0F, 0x0B57), (0x0B13, 0x0B57),
    // Tamil
    (0x0B85, 0x0BC2),
    // Telugu
    (0x0C12, 0x0C4C), (0x0C12, 0x0C55), (0x0C3F, 0x0C55), (0x0C46, 0x0C55), (0x0C4A, 0x0C55),
    // Kannada
    (0x0C89, 0x0CBE), (0x0C8B, 0x0CBE), (0x0C92, 0x0CCC),
    // Malayalam
    (0x0D07, 0x0D57), (0x0D09, 0x0D57), (0x0D0E, 0x0D46), (0x0D12, 0x0D3E), (0x0D12, 0x0D57),
    // Sinhala
    (0x0D85, 0x0DCF), (0x0D85, 0x0DD0), (0x0D85, 0x0DD1), (0x0D8B, 0x0DDF), (0x0D8D, 0x0DD8),
    (0x0D8F, 0x0DDF), (0x0D91, 0x0DCA), (0x0D91, 0x0DD9), (0x0D91, 0x0DDA), (0x0D91, 0x0DDC),
    (0x0D91, 0x0DDD), (0x0D91, 0x0DDE), (0x0D94, 0x0DDF),
    // Brahmi
    (0x11005, 0x11038), (0x1100B, 0x1103E), (0x1100F, 0x11042),
    // Khojki
    (0x11200, 0x1122C), (0x11200, 0x11231), (0x11200, 0x11233), (0x11206, 0x1122C),
    (0x1122C, 0x11230), (0x1122C, 0x11231), (0x11240, 0x1122E),
    // Khudawadi
    (0x112B0, 0x112E0), (0x112B0, 0x112E5), (0x112B0, 0x112E6), (0x112B0, 0x112E7),
    (0x112B0, 0x112E8),
    // Tirhuta
    (0x11481, 0x114B0), (0x1148B, 0x114BA), (0x1148D, 0x114BA), (0x114AA, 0x114B5),
    (0x114AA, 0x114B6),
    // Modi
    (0x11600, 0x11639), (0x11600, 0x1163A), (0x11601, 0x11639), (0x11601, 0x1163A),
    // Takri
    (0x11680, 0x116AD), (0x11680, 0x116B4), (0x11680, 0x116B5), (0x11686, 0x116B2),
];

/// The script of the pairs whose first character is in the block of 128
/// that `first` is in: each script's pairs are in a block of its own.
fn script_of(first: u32) -> Option<Script> {
    use Script::*;
    Some(match first >> 7 {
        0x12 => Devanagari,
        0x13 => Bengali,
        0x14 => Gurmukhi,
        0x15 => Gujarati,
        0x16 => Oriya,
        0x17 => Tamil,
        0x18 => Telugu,
        0x19 => Kannada,
        0x1A => Malayalam,
        0x1B => Sinhala,
        0x220 => Brahmi,
        0x224 => Khojki,
        0x225 => Khudawadi,
        0x229 => Tirhuta,
        0x22C => Modi,
        0x22D => Takri,
        _ => return None,
    })
}

/// Whether `script` has pairs.
fn has_pairs(script: Script) -> bool {
    use Script::*;
    matches!(
        script,
        Devanagari
            | Bengali
            | Gurmukhi
            | Gujarati
            | Oriya
            | Tamil
            | Telugu
            | Kannada
            | Malayalam
            | Sinhala
            | Brahmi
            | Khojki
            | Khudawadi
            | Tirhuta
            | Modi
            | Takri
    )
}

/// `chars`, a run of `script`, with a dotted circle put before each vowel
/// sign that follows a vowel it would look like another vowel with (past
/// the default ignorables between them, the circle after those), as
/// HarfBuzz puts one: the sign is then drawn on the circle, and isn't the
/// first of another pair. Devanagari's RA, VIRAMA and its vowel I, which
/// look like a vowel with a reph, take one before the I.
pub(super) fn constrain(chars: &mut Vec<char>, run: Script) {
    if !has_pairs(run) {
        return;
    }
    // The next character after `at` but default ignorables.
    let next = |chars: &[char], at: usize| {
        let mut at = at + 1;
        while chars
            .get(at)
            .is_some_and(|&c| intl::unicode::is_default_ignorable(c))
        {
            at += 1;
        }
        at
    };
    let mut i = 0;
    while i + 1 < chars.len() {
        let first = chars[i] as u32;
        let then = next(chars, i);
        let Some(&second) = chars.get(then) else {
            break;
        };
        let circle = if first == 0x0930 && second == '\u{094D}' {
            let after = next(chars, then);
            (run == Script::Devanagari && chars.get(after) == Some(&'\u{0907}')).then_some(after)
        } else {
            let pair = first << 8 | (second as u32 & 0xFF);
            (second as u32 >> 8 == first >> 8
                && PAIRS.binary_search(&pair).is_ok()
                && script_of(first) == Some(run))
            .then_some(then)
        };
        i = match circle {
            Some(at) => {
                chars.insert(at, DOTTED_CIRCLE);
                next(chars, at + 1)
            }
            None => then,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn constrained(text: &str, run: Script) -> String {
        let mut chars: Vec<char> = text.chars().collect();
        constrain(&mut chars, run);
        chars.into_iter().collect()
    }

    /// Each of HarfBuzz's pairs, in its script: a circle between, none in
    /// a run of another script.
    #[test]
    fn every_pair_takes_a_circle_in_its_script() {
        use intl::unicode::script::script;
        for &(first, second) in &LIST {
            let (a, b) = (
                char::from_u32(first).unwrap(),
                char::from_u32(second).unwrap(),
            );
            let text: String = [a, b].into_iter().collect();
            assert_eq!(
                constrained(&text, script(a)),
                [a, DOTTED_CIRCLE, b].into_iter().collect::<String>(),
                "{first:04X} {second:04X}"
            );
            assert_eq!(constrained(&text, Script::Latin), text);
            assert_eq!(script_of(first), Some(script(a)));
            assert!(has_pairs(script(a)));
        }
    }

    #[test]
    fn a_circle_goes_past_the_ignorables_between() {
        // Khudawadi's A, ZWJ, its vowel sign AA.
        assert_eq!(
            constrained("\u{112B0}\u{200D}\u{112E0}\u{112C4}", Script::Khudawadi),
            "\u{112B0}\u{200D}\u{25CC}\u{112E0}\u{112C4}"
        );
        // Devanagari's A, CGJ, ZWNJ, AA.
        assert_eq!(
            constrained("\u{0905}\u{034F}\u{200C}\u{093E}", Script::Devanagari),
            "\u{0905}\u{034F}\u{200C}\u{25CC}\u{093E}"
        );
        // A sign before none, and one with a letter between.
        assert_eq!(
            constrained("\u{0905}\u{200D}", Script::Devanagari),
            "\u{0905}\u{200D}"
        );
        assert_eq!(
            constrained("\u{0905}\u{0915}\u{093E}", Script::Devanagari),
            "\u{0905}\u{0915}\u{093E}"
        );
    }

    #[test]
    fn a_sign_given_a_circle_starts_no_pair() {
        // Khojki's AA after A takes one; the E after that AA, then, doesn't.
        assert_eq!(
            constrained("\u{11200}\u{1122C}\u{11230}", Script::Khojki),
            "\u{11200}\u{25CC}\u{1122C}\u{11230}"
        );
        // Its AA after a consonant is no vowel: the E takes one.
        assert_eq!(
            constrained("\u{11208}\u{1122C}\u{11230}", Script::Khojki),
            "\u{11208}\u{1122C}\u{25CC}\u{11230}"
        );
        // Gujarati's A, CANDRA E, AA: the CANDRA E takes one, the AA not.
        assert_eq!(
            constrained("\u{0A85}\u{0AC5}\u{0ABE}", Script::Gujarati),
            "\u{0A85}\u{25CC}\u{0AC5}\u{0ABE}"
        );
    }

    #[test]
    fn devanagari_ra_virama_i_takes_a_circle_before_the_i() {
        assert_eq!(
            constrained("\u{0930}\u{094D}\u{0907}", Script::Devanagari),
            "\u{0930}\u{094D}\u{25CC}\u{0907}"
        );
        assert_eq!(
            constrained(
                "\u{0930}\u{200D}\u{094D}\u{200C}\u{0907}",
                Script::Devanagari
            ),
            "\u{0930}\u{200D}\u{094D}\u{200C}\u{25CC}\u{0907}"
        );
        // RA, VIRAMA and a consonant; RA and I.
        assert_eq!(
            constrained("\u{0930}\u{094D}\u{0915}", Script::Devanagari),
            "\u{0930}\u{094D}\u{0915}"
        );
        assert_eq!(
            constrained("\u{0930}\u{0907}", Script::Devanagari),
            "\u{0930}\u{0907}"
        );
    }

    #[test]
    fn scripts_without_pairs_are_left() {
        assert_eq!(
            constrained("\u{1780}\u{17B6}", Script::Khmer),
            "\u{1780}\u{17B6}"
        );
        assert!(!has_pairs(Script::Myanmar));
    }
}
