//! Myanmar's categories, syllables and reordering, checked against what
//! HarfBuzz gives.

use super::*;

fn cats(text: &str) -> Vec<u8> {
    text.chars().map(category).collect()
}

/// `text`'s syllables (see [`syllables`]).
fn cut(text: &str) -> Vec<(usize, u32)> {
    syllables(&cats(text))
}

#[test]
fn categories_are_harfbuzzs() {
    // မြန်မာ: MA, the medial RA, NA, ASAT, MA, AA.
    assert_eq!(cats("မြန်မာ"), [C, MR, C, AS, C, VPST]);
    // NGA and RA begin a kinzi; the vowel sign E is drawn first.
    assert_eq!(cats("\u{1004}\u{101B}\u{1031}"), [RA, RA, VPRE]);
    // The anusvara and the AI are like Indic cantillation marks, the dot
    // below a nukta; HarfBuzz's own medials, tones and selectors.
    assert_eq!(cats("\u{1036}\u{1032}\u{1037}"), [A, A, DB]);
    assert_eq!(cats("\u{103B}\u{103D}\u{103E}\u{1060}"), [MY, MW, MH, ML]);
    assert_eq!(cats("\u{1063}\u{1038}\u{FE00}"), [PT, SM, VS]);
    // Digits of any script, and a hyphen, are placeholders; the
    // superscript digits a visarga written after the consonant.
    assert_eq!(cats("၁1-\u{25CC}"), [GB, GB, GB, DOTTED_CIRCLE]);
    assert_eq!(cats("\u{00B2}\u{200C}\u{200D} "), [SMPST, ZWNJ, ZWJ, X]);
}

#[test]
fn syllables_are_cut_as_harfbuzz_cuts_them() {
    // မင်္ဂလာပါ: MA; the kinzi with GA; LA AA; PA AA.
    assert_eq!(cut("မင်္ဂလာပါ"), [(1, 0), (5, 0), (7, 0), (9, 0)]);
    // A stacked consonant stays in its syllable; a space and a digit are
    // their own.
    assert_eq!(
        cut("ကမ္ဘာ ၁"),
        [
            (1, CONSONANT_SYLLABLE),
            (5, CONSONANT_SYLLABLE),
            (6, NON_MYANMAR_CLUSTER),
            (7, CONSONANT_SYLLABLE)
        ]
    );
    // A vowel sign with no consonant, a kinzi with none after it.
    assert_eq!(cut("\u{102B}"), [(1, BROKEN_CLUSTER)]);
    assert_eq!(cut("င်္\u{102B}"), [(4, BROKEN_CLUSTER)]);
    // A kinzi with no consonant after it is a cluster with none, longer
    // than its NGA and ASAT as a syllable.
    assert_eq!(cut("င်္"), [(3, BROKEN_CLUSTER)]);
    // A joiner alone, or a visarga written after the consonant, is no
    // syllable; two such visargas are one with nothing to sit on.
    assert_eq!(cut("\u{200D}"), [(1, NON_MYANMAR_CLUSTER)]);
    assert_eq!(cut("\u{00B2}"), [(1, NON_MYANMAR_CLUSTER)]);
    assert_eq!(cut("\u{00B2}\u{00B2}"), [(2, BROKEN_CLUSTER)]);
    assert_eq!(cut("က\u{00B2}"), [(2, CONSONANT_SYLLABLE)]);
    // A visarga between Pwo tones (HarfBuzz 15.2; 8.3 cuts it after it).
    assert_eq!(cut("က\u{1063}\u{1038}\u{1063}"), [(4, CONSONANT_SYLLABLE)]);
    // The medials in their order, the vowel signs after them, a tone.
    assert_eq!(cut("ကျွှ\u{1060}ေါ်"), [(8, CONSONANT_SYLLABLE)]);
    // A medial RA before the medial YA is a syllable's end.
    assert_eq!(cut("ကြျ"), [(2, CONSONANT_SYLLABLE), (3, BROKEN_CLUSTER)]);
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

fn reordered(text: &str) -> Vec<u32> {
    let mut gl = syllable(text);
    reorder(&mut gl);
    gl.iter().map(|g| g.from).collect()
}

/// The vowel sign E and the medial RA go before their consonant, in that
/// order; a kinzi after the consonant it is written before.
#[test]
fn a_syllable_is_put_in_the_order_it_is_drawn() {
    // နေ, ပြော: E, then the medial RA, then PA, then AA.
    assert_eq!(reordered("နေ"), [1, 0]);
    assert_eq!(reordered("ပြော"), [2, 1, 0, 3]);
    // င်္ဂ: GA, then the kinzi.
    assert_eq!(reordered("င်္ဂ"), [3, 0, 1, 2]);
    // A stacked consonant stays after its VIRAMA.
    assert_eq!(reordered("မ္ဘာ"), [0, 1, 2, 3]);
}

/// The anusvara (or AI) after a vowel sign below goes before it, what
/// follows them after; two vowel signs drawn before the consonant go in
/// the reverse of their order, each keeping its selector after it.
#[test]
fn marks_go_where_microsofts_rules_put_them() {
    // ကုံ: KA, ANUSVARA, U.
    assert_eq!(reordered("ကုံ"), [0, 2, 1]);
    // ကုံး: the visarga stays last.
    assert_eq!(reordered("ကုံး"), [0, 2, 1, 3]);
    // KA, E, a selector, SHAN E: SHAN E, E and its selector, KA.
    assert_eq!(reordered("က\u{1031}\u{FE00}\u{1084}"), [3, 1, 2, 0]);
}

/// A dotted circle goes before a cluster with no consonant, once, where
/// its first character's glyph is; the cluster is then reordered on it.
#[test]
fn a_cluster_with_no_consonant_gets_a_dotted_circle() {
    let text = "က\u{1031}\u{102B}";
    let mut glyphs = syllable(text);
    for (g, (start, kind)) in glyphs.iter_mut().zip([(0, 0), (1, 1), (1, 1)]) {
        g.syllable = start << 8 | (start + 1) << 4 | kind;
    }
    let glyphs = with_dotted_circles(glyphs, 99);
    let ids: Vec<u16> = glyphs.iter().map(|g| g.gid).collect();
    assert_eq!(ids, [0, 99, 1, 2]);
    let mut broken = glyphs[1..].to_vec();
    reorder(&mut broken);
    let ids: Vec<u16> = broken.iter().map(|g| g.gid).collect();
    assert_eq!(ids, [1, 99, 2], "E before the dotted circle");
    // Not where a face of its own draws the cluster's first character.
    let later = syllable("\u{102B}\u{102B}")
        .into_iter()
        .map(|g| Glyph {
            syllable: 1 << 8 | 2 << 4 | BROKEN_CLUSTER,
            from: g.from + 2,
            ..g
        })
        .collect();
    assert_eq!(with_dotted_circles(later, 99).len(), 2);
}

/// A syllable of more than 64 characters is cut into pieces of 64, as
/// HarfBuzz 15.2 cuts it (8.3 doesn't): each piece of one with no
/// consonant gets a dotted circle (glyph 1), the vowel signs E (glyph 2)
/// drawn before it; a piece its circle made 65 long is reordered as two,
/// so the E left over stays after the circle. `pstf`, applied per
/// syllable, forms no ligature (glyph 1 too) of two AA across pieces.
#[test]
fn a_long_syllable_is_shaped_in_pieces_as_harfbuzz_15_2_shapes_it() {
    use crate::render::shaping::tests::{font, ids, layout_table, ligature};
    let mymr = font(['\u{25CC}', '\u{1031}'], Vec::new());
    let want = [vec![2; 63], vec![1, 2], vec![2; 6], vec![1]].concat();
    assert_eq!(ids(&mymr, &"\u{1031}".repeat(70)), want);
    // KA (missing, glyph 0), 70 AA: pieces of KA and 63, and of 7.
    let gsub = layout_table(b"mym2", &[(b"pstf", 4, 0, ligature(2, 2, 1))]);
    let pstf = font(['\u{25CC}', '\u{102B}'], vec![(b"GSUB", gsub)]);
    let want = [vec![0], vec![1; 31], vec![2], vec![1; 3], vec![2]].concat();
    assert_eq!(
        ids(&pstf, &format!("\u{1000}{}", "\u{102B}".repeat(70))),
        want
    );
}
