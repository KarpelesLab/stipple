//! The Universal Shaping Engine's categories, syllables and reordering,
//! checked against what HarfBuzz gives.

use super::*;

/// `text`'s syllables (see [`syllables`]).
fn cut(text: &str) -> Vec<(usize, u32)> {
    let cats: Vec<u8> = text.chars().map(category).collect();
    let marks: Vec<bool> = text.chars().map(intl::unicode::is_mark).collect();
    syllables(&cats, &marks).0
}

#[test]
fn the_scripts_are_harfbuzzs() {
    for script in [
        Script::Balinese,
        Script::Javanese,
        Script::Tibetan,
        Script::Sinhala,
        Script::Nko,
        Script::Mongolian,
        Script::Kawi,
    ] {
        assert!(shapes(script), "{script:?}");
    }
    // Shaped by HarfBuzz's own shapers, or its default one.
    for script in [
        Script::Devanagari,
        Script::Khmer,
        Script::Myanmar,
        Script::Arabic,
        Script::Syriac,
        Script::Thai,
        Script::NewTaiLue,
        Script::Latin,
    ] {
        assert!(!shapes(script), "{script:?}");
    }
}

#[test]
fn categories_are_harfbuzzs() {
    // Balinese KA, TALING (drawn before), ULU, ADEG ADEG, SURANG.
    assert_eq!(category('\u{1B13}'), B);
    assert_eq!(category('\u{1B3E}'), VPRE);
    assert_eq!(category('\u{1B36}'), VABV);
    assert_eq!(category('\u{1B44}'), H);
    assert_eq!(category('\u{1B03}'), FABV);
    // Sinhala's AL-LAKUNA, Tai Tham's SAKOT, Batak's PANGOLAT, Chakma's
    // VIRAMA, Lepcha's NYIN-DO, Soyombo's initial RA.
    assert_eq!(category('\u{0DCA}'), HVM);
    assert_eq!(category('\u{1A60}'), SK);
    assert_eq!(category('\u{1BF2}'), RK);
    assert_eq!(category('\u{11133}'), IS);
    assert_eq!(category('\u{1C34}'), VMPRE);
    assert_eq!(category('\u{11A86}'), R);
    // Brahmi's numbers and their joiner; Egyptian hieroglyphs.
    assert_eq!(category('\u{11052}'), N);
    assert_eq!(category('\u{1107F}'), HN);
    assert_eq!(category('\u{13000}'), G);
    assert_eq!(category('\u{13430}'), J);
    // What any run may hold: spaces, joiners, selectors, digits, the
    // dotted circle, the no-break space.
    assert_eq!(category(' '), SP);
    assert_eq!(category('\u{200C}'), ZWNJ);
    assert_eq!(category('\u{200D}'), CGJ);
    assert_eq!(category('\u{FE00}'), CGJ);
    assert_eq!(category('\u{2060}'), WJ);
    assert_eq!(category('7'), B);
    assert_eq!(category('\u{25CC}'), B);
    assert_eq!(category('\u{A0}'), GB);
    assert_eq!(category('!'), O);
    assert!(table::RANGES.windows(2).all(|w| w[0] >> 8 < w[1] >> 8));
}

#[test]
fn syllables_are_cut_as_harfbuzz_cuts_them() {
    // KA TALING; TALING with nothing to sit on; KA ADEG ADEG, and ULU
    // after the virama, which ends the syllable.
    assert_eq!(cut("\u{1B13}\u{1B3E}"), [(2, STANDARD)]);
    assert_eq!(cut("\u{1B3E}\u{1B13}"), [(1, BROKEN), (2, STANDARD)]);
    assert_eq!(
        cut("\u{1B13}\u{1B44}\u{1B36}"),
        [(2, STANDARD), (3, BROKEN)]
    );
    // A consonant stacked under another through the virama.
    assert_eq!(cut("\u{1B13}\u{1B44}\u{1B31}\u{1B3E}"), [(4, STANDARD)]);
    // Chakma KA and VIRAMA: no vowel follows.
    assert_eq!(cut("\u{11107}\u{11133}"), [(2, VIRAMA_TERMINATED)]);
    // Brahmi's TWENTY, a joiner, ONE: a number; a number and a joiner.
    assert_eq!(cut("\u{1105C}\u{1107F}\u{11052}"), [(3, NUMERAL)]);
    assert_eq!(cut("\u{11052}\u{1107F}"), [(2, NUMBER_JOINER_TERMINATED)]);
    // A Tibetan TSHEG between syllables; hieroglyphs and their joiner.
    assert_eq!(
        cut("\u{0F40}\u{0F0B}\u{0F41}"),
        [(1, STANDARD), (2, SYMBOL), (3, STANDARD)]
    );
    assert_eq!(cut("\u{13000}\u{13430}\u{13001}"), [(3, HIEROGLYPH)]);
    // A space stands alone, and a vowel sign after it has no base.
    assert_eq!(
        cut("\u{1B13} \u{1B36}"),
        [(1, STANDARD), (2, NON_CLUSTER), (3, BROKEN)]
    );
}

#[test]
fn joiners_are_left_out_of_the_syllables() {
    // A ZWJ isn't read: TALING still follows KA.
    assert_eq!(cut("\u{1B13}\u{200D}\u{1B3E}"), [(3, STANDARD)]);
    // Nor a ZWNJ before a mark; one before a letter ends the syllable,
    // and one on its own is a syllable with no base.
    assert_eq!(cut("\u{1B13}\u{200C}\u{1B36}"), [(3, STANDARD)]);
    assert_eq!(
        cut("\u{1B13}\u{200C}\u{1B13}"),
        [(2, STANDARD), (3, STANDARD)]
    );
    assert_eq!(cut("\u{200C}\u{1B13}"), [(1, BROKEN), (2, STANDARD)]);
    // What comes before the first character read stands alone.
    assert_eq!(cut("\u{200D}\u{1B13}"), [(1, NON_CLUSTER), (2, STANDARD)]);
    assert_eq!(cut(""), []);
    // What comes before stands alone, and is no syllable to HarfBuzz.
    let cats: Vec<u8> = "\u{200D}\u{1B13}".chars().map(category).collect();
    assert!(syllables(&cats, &[false, false]).1);
    assert!(!syllables(&cats[1..], &[false]).1);
}

/// A syllable is as long as HarfBuzz's machine takes it, however long:
/// KA and its vowel signs above (a run of one category), Tibetan KA and
/// the consonants subjoined under it (a repeated group), as one syllable,
/// in time that grows as the syllable does.
#[test]
fn a_syllable_is_matched_whatever_its_length() {
    for n in [62, 63, 64, 65, 127, 128, 129, 1000, 20_000] {
        let ulu = format!("\u{1B13}{}", "\u{1B36}".repeat(n));
        assert_eq!(cut(&ulu), [(n + 1, STANDARD)], "{n}");
        let subjoined = format!("\u{0F40}{}", "\u{0F90}".repeat(n));
        assert_eq!(cut(&subjoined), [(n + 1, STANDARD)], "{n}");
        let broken = "\u{1B36}".repeat(n);
        assert_eq!(cut(&broken), [(n, BROKEN)], "{n}");
    }
    // Ended where the grammar ends it: Chakma KA and 98 vowel signs AA,
    // then a VIRAMA, which stacks the KA after it with no base.
    let ended = format!("\u{11107}{}\u{11133}\u{11107}", "\u{11127}".repeat(98));
    assert_eq!(cut(&ended), [(99, STANDARD), (101, BROKEN)]);
}

/// A syllable of more than 64 characters is shaped in pieces of 64, as
/// HarfBuzz 15.2 shapes it (8.3 doesn't): KA (missing, glyph 0) and 70
/// ULU (glyph 2) get no dotted circle (glyph 1), and 70 ULU alone get one
/// in each piece.
#[test]
fn a_long_syllable_is_shaped_in_pieces_as_harfbuzz_15_2_shapes_it() {
    use crate::render::shaping::tests::{font, ids};
    let bali = font(['\u{25CC}', '\u{1B36}'], Vec::new());
    let ulu = "\u{1B36}".repeat(70);
    assert_eq!(
        ids(&bali, &format!("\u{1B13}{ulu}")),
        [vec![0], vec![2; 70]].concat()
    );
    let want = [vec![1], vec![2; 64], vec![1], vec![2; 6]].concat();
    assert_eq!(ids(&bali, &ulu), want);
}

/// One syllable of glyphs of `cats`, each glyph's id its index.
fn syllable(cats: &[u8], kind: u32) -> Vec<Glyph> {
    cats.iter()
        .enumerate()
        .map(|(i, &cat)| Glyph {
            gid: i as u16,
            from: i as u32,
            cat,
            syllable: kind,
            ..Glyph::default()
        })
        .collect()
}

fn order(glyphs: &[Glyph]) -> Vec<u32> {
    glyphs.iter().map(|g| g.from).collect()
}

/// A repha goes after the base, before the first glyph drawn after it (a
/// vowel sign, a virama), or to the end.
#[test]
fn a_repha_goes_after_the_base() {
    let mut gl = syllable(&[R, B], STANDARD);
    reorder(&mut gl);
    assert_eq!(order(&gl), [1, 0]);
    let mut gl = syllable(&[R, B, SUB, VABV, VMABV], STANDARD);
    reorder(&mut gl);
    assert_eq!(order(&gl), [1, 2, 0, 3, 4]);
    let mut gl = syllable(&[R, B, H, B], STANDARD);
    reorder(&mut gl);
    assert_eq!(order(&gl), [1, 0, 2, 3]);
    // Not in a number.
    let mut gl = syllable(&[R, B], NUMERAL);
    reorder(&mut gl);
    assert_eq!(order(&gl), [0, 1]);
}

/// A vowel sign or modifier drawn before the base goes to the start of
/// its syllable, or after a virama left visible; two of them end up in
/// the reverse order, as HarfBuzz leaves them; the repha moves first.
#[test]
fn what_is_drawn_before_the_base_goes_first() {
    let mut gl = syllable(&[B, VPRE], STANDARD);
    reorder(&mut gl);
    assert_eq!(order(&gl), [1, 0]);
    let mut gl = syllable(&[B, H, B, VPRE, VMPRE], STANDARD);
    reorder(&mut gl);
    assert_eq!(order(&gl), [0, 1, 4, 3, 2]);
    // The virama ligated with the consonant before it (a half form).
    let mut gl = syllable(&[B, H, B, VPRE], STANDARD);
    gl[1].ligated = true;
    reorder(&mut gl);
    assert_eq!(order(&gl), [3, 0, 1, 2]);
    // A vowel sign the font split: only its first part moves.
    let mut gl = syllable(&[B, VPRE, VPRE], STANDARD);
    gl[2].pos = 1;
    reorder(&mut gl);
    assert_eq!(order(&gl), [1, 0, 2]);
    let mut gl = syllable(&[R, B, VPRE], STANDARD);
    reorder(&mut gl);
    assert_eq!(order(&gl), [2, 1, 0]);
}

/// The glyph `rphf` substituted among the first is taken for a repha;
/// the one `pref` substituted for a vowel sign drawn before the base.
#[test]
fn what_rphf_and_pref_formed_is_taken_for_a_repha_and_a_pre_base_form() {
    let mut gl = syllable(&[B, H, B, VPST], STANDARD);
    gl[0].mask = RPHF;
    gl[1].mask = RPHF;
    let shaped: Vec<(Glyph, bool)> = vec![(gl[0], true), (gl[2], false), (gl[3], false)];
    let gl = taken(shaped, RPHF, R);
    assert_eq!(gl.iter().map(|g| g.cat).collect::<Vec<_>>(), [R, B, VPST]);
    // Past the first glyphs, nothing is a repha.
    let shaped = vec![(gl[1], false), (gl[2], true)];
    let mut not = taken(shaped.clone(), RPHF, R);
    assert_eq!(not[1].cat, VPST);
    not = taken(shaped, 0, VPRE);
    assert_eq!(not[1].cat, VPRE);
}

#[test]
fn syllables_join_as_harfbuzz_joins_them() {
    let (i, m, f) = (Form::Init.mask(), Form::Medi.mask(), Form::Fina.mask());
    let cats = [B, B, B, O, B];
    let cuts = [
        (1, STANDARD),
        (2, STANDARD),
        (3, STANDARD),
        (4, SYMBOL),
        (5, STANDARD),
    ];
    let isol = Form::Isol.mask();
    assert_eq!(topographical(&cats, &cuts), [i, m, f, 0, isol]);
    // A ZWNJ keeps a syllable from joining the next.
    let cats = [B, ZWNJ, B];
    assert_eq!(
        topographical(&cats, &[(2, STANDARD), (3, STANDARD)]),
        [isol, isol, isol]
    );
}
