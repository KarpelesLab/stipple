//! Shaping: which of a font's positioning and substitution features apply,
//! and where marks land. Fonts built by hand for what must hold everywhere,
//! the system's CJK and Thai fonts where there are any.

use super::*;
use crate::geometry::{Point, Rect, ScaleFactor, Size};
use crate::render::font::cff_tests::ttf_with;
use crate::render::{Color, Font, FontStyle, Scene, SoftwareRenderer, TextPaint};

fn words(v: &[u16]) -> Vec<u8> {
    v.iter().flat_map(|w| w.to_be_bytes()).collect()
}

/// A `GPOS` or `GSUB` table: `script`'s default language system with
/// `features` (in tag order), each a lookup of one subtable, given as its
/// type and flag.
pub(super) fn layout_table(
    script: &[u8; 4],
    features: &[(&[u8; 4], u16, u16, Vec<u8>)],
) -> Vec<u8> {
    let n = features.len() as u16;
    let mut scripts = words(&[1]);
    scripts.extend_from_slice(script);
    scripts.extend(words(&[8, 4, 0])); // the script, its default language
    scripts.extend(words(&[0, 0xFFFF, n])); // no required feature
    scripts.extend(words(&(0..n).collect::<Vec<_>>()));
    let mut list = words(&[n]);
    for (i, (tag, ..)) in features.iter().enumerate() {
        list.extend_from_slice(*tag);
        list.extend(words(&[2 + 6 * n + 6 * i as u16]));
    }
    for i in 0..n {
        list.extend(words(&[0, 1, i])); // feature i: lookup i
    }
    let mut lookups = words(&[n]);
    let mut tables = Vec::new();
    for (_, kind, flag, subtable) in features {
        lookups.extend(words(&[2 + 2 * n + tables.len() as u16]));
        tables.extend(words(&[*kind, *flag, 1, 8]));
        tables.extend_from_slice(subtable);
    }
    lookups.extend(tables);
    let at = 10 + scripts.len();
    let mut out = words(&[1, 0, 10, at as u16, (at + list.len()) as u16]);
    out.extend(scripts);
    out.extend(list);
    out.extend(lookups);
    out
}

/// Single adjustment: `glyph` moved and widened by so many font units.
fn single(glyph: u16, placement: i16, advance: i16) -> Vec<u8> {
    words(&[1, 10, 0x0005, placement as u16, advance as u16, 1, 1, glyph])
}

/// Pair adjustment: `first` before `second` widened by `advance`.
fn pair(first: u16, second: u16, advance: i16) -> Vec<u8> {
    let pairs = [1, second, advance as u16];
    words(&[&[1, 18, 0x0004, 0, 1, 12][..], &pairs, &[1, 1, first]].concat())
}

/// Mark-to-base attachment: `mark`'s anchor on `base`'s.
fn mark_to_base(base: u16, mark: u16, on_base: (i16, i16), on_mark: (i16, i16)) -> Vec<u8> {
    let coverage = [1, 1, mark, 1, 1, base];
    let marks = [1, 0, 6, 1, on_mark.0 as u16, on_mark.1 as u16];
    let bases = [1, 4, 1, on_base.0 as u16, on_base.1 as u16];
    words(&[&[1, 12, 18, 1, 24, 36][..], &coverage, &marks, &bases].concat())
}

/// `GDEF`: glyph 1 a base, glyph 2 a mark.
fn gdef() -> Vec<u8> {
    words(&[1, 0, 12, 0, 0, 0, 2, 2, 1, 1, 1, 2, 2, 3])
}

/// A font of two glyphs, each 800 of its 1000 units wide: `chars[0]`
/// glyph 1 and `chars[1]` glyph 2, with `tables` added.
pub(super) fn font(chars: [char; 2], mut tables: Vec<(&'static [u8; 4], Vec<u8>)>) -> Font {
    // Faces are cached by their size and leading bytes (their table
    // directory, and little of their `cmap`): a name of its own length for
    // each font, and a table of its own length that no other test's fonts
    // have, or one with the same name length elsewhere is taken for it.
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    tables.push((b"shpt", vec![0; n]));
    Font::from_bytes(ttf_with(
        &format!("Shaping {}", "x".repeat(n)),
        chars,
        tables,
    ))
    .unwrap()
}

/// What a CJK font does to its full-width punctuation: the alternate
/// widths are features an app asks for, the kerning is on by default.
#[test]
fn only_the_default_positioning_features_apply() {
    let gpos = layout_table(
        b"DFLT",
        &[
            (b"halt", 1, 0, single(1, -400, -400)),
            (b"kern", 2, 0, pair(1, 2, -100)),
            (b"palt", 1, 0, single(1, -150, -300)),
            (b"vkrn", 2, 0, pair(1, 2, -200)),
        ],
    );
    let font = font(['X', 'Y'], vec![(b"GPOS", gpos)]);
    // 100 px: a font unit is a tenth of a pixel.
    let alone = font.shaped("X", 100.0);
    assert_eq!((alone[0].x_advance, alone[0].x_offset), (80.0, 0.0));
    assert_eq!(font.measure("X", 100.0).width, 80.0);
    let kerned = font.shaped("XY", 100.0);
    let advances: Vec<f32> = kerned.iter().map(|g| g.x_advance).collect();
    assert_eq!(advances, [70.0, 80.0], "kern, and not vkrn");
    assert!(kerned.iter().all(|g| g.x_offset == 0.0), "{kerned:?}");
    assert_eq!(font.shaped("YX", 100.0)[1].x_advance, 80.0);
}

/// The mark's anchor lands on the base's: 300 units right of the base's
/// origin and 700 up, with the pen already past the base. (The base is
/// widened first: as wide as the mark's own glyph, a mark placed without
/// counting the base's advance would land in the same place.)
#[test]
fn a_mark_is_placed_on_the_base_before_it() {
    let gpos = layout_table(
        b"DFLT",
        &[
            (b"kern", 1, 0, single(1, 0, 200)),
            (b"mark", 4, 0, mark_to_base(1, 2, (400, 700), (100, 0))),
        ],
    );
    let font = font(['X', 'Y'], vec![(b"GDEF", gdef()), (b"GPOS", gpos)]);
    let run = font.shaped("XYY", 100.0);
    assert_eq!(run.len(), 3);
    assert_eq!((run[0].x_advance, run[0].x_offset), (100.0, 0.0));
    for mark in &run[1..] {
        assert_eq!(mark.x_advance, 0.0, "a mark takes no room");
        assert_eq!((mark.x_offset, mark.y_offset), (30.0 - 100.0, -70.0));
    }
    assert_eq!(font.measure("XY", 100.0).width, 100.0);
}

/// A right-to-left run comes back in logical order, for the caller to draw
/// reversed: the mark is drawn first, where the base is drawn after it.
#[test]
fn a_right_to_left_mark_is_placed_for_the_reversed_run() {
    let gpos = layout_table(
        b"DFLT",
        &[(b"mark", 4, 0, mark_to_base(1, 2, (400, 700), (100, 0)))],
    );
    // ALEF and the vowel point QAMATS.
    let font = font(
        ['\u{5D0}', '\u{5B8}'],
        vec![(b"GDEF", gdef()), (b"GPOS", gpos)],
    );
    let run = font.shaped("\u{5D0}\u{5B8}", 100.0);
    let ids: Vec<u16> = run.iter().map(|g| g.glyph_id).collect();
    assert_eq!(ids, [1, 2]);
    assert_eq!((run[0].x_advance, run[0].x_offset), (80.0, 0.0));
    assert_eq!((run[1].x_advance, run[1].x_offset), (0.0, 30.0));
    assert_eq!(run[1].y_offset, -70.0);
}

/// A font lists its features per script: what it has for Thai applies to
/// Thai text, and to no other.
#[test]
fn substitutions_are_the_runs_scripts() {
    // `ccmp`: glyph 1 becomes glyph 2.
    let gsub = || layout_table(b"thai", &[(b"ccmp", 1, 0, words(&[2, 8, 1, 2, 1, 1, 1]))]);
    let ids = |font: &Font, text: &str| -> Vec<u16> {
        let run = font.shaped(text, 16.0);
        run.iter().map(|g| g.glyph_id).collect()
    };
    let thai = font(['ก', 'ข'], vec![(b"GSUB", gsub())]);
    assert_eq!(ids(&thai, "กข"), [2, 2]);
    let latin = font(['X', 'Y'], vec![(b"GSUB", gsub())]);
    assert_eq!(ids(&latin, "XY"), [1, 2]);
}

/// SARA AM is its ring and SARA AA, the ring before the marks above the
/// consonant, which then stack on it.
#[test]
fn sara_am_is_split_and_its_ring_moved_before_the_tone_mark() {
    let whole = |_: char, _: [char; 2]| true;
    let split = |text: &str| split_sara_am(text, whole);
    assert_eq!(split("น้ำ").as_deref(), Some("น\u{E4D}\u{E49}\u{E32}"));
    assert_eq!(split("กำ").as_deref(), Some("ก\u{E4D}\u{E32}"));
    assert_eq!(
        split("ນ້ຳ").as_deref(),
        Some("ນ\u{ECD}\u{EC9}\u{EB2}"),
        "Lao"
    );
    assert_eq!(split("ที่"), None, "no SARA AM");
    // The parts asked for are the vowel's own, and it stays whole without.
    let asked = std::cell::Cell::new(None);
    let lacking = |am: char, parts: [char; 2]| {
        asked.set(Some((am, parts)));
        false
    };
    assert_eq!(split_sara_am("น้ำ", lacking).as_deref(), Some("น้ำ"));
    assert_eq!(asked.get(), Some(('\u{E33}', ['\u{E4D}', '\u{E32}'])));
}

/// What shaping keeps of a font is enough to shape with: the kept tables
/// give what the whole font does, and are less of it.
#[test]
fn the_kept_layout_tables_shape_as_the_whole_font_does() {
    let Some(font) = Font::system_default() else {
        eprintln!("skipping: no system font found");
        return;
    };
    let chain = font.chain();
    let face = chain.face(0);
    let info = face_shaping(face);
    let kept = info.font.as_ref().expect("the default font's tables");
    assert!(kept.data().len() < face.raw_bytes().len());
    let text = "AVATAR To. office fi x\u{301}";
    let gids: Vec<u16> = text
        .chars()
        .filter_map(|c| kept.font().glyph_index(c))
        .collect();
    let run = |font: &oxideav_ttf::Font<'_>| {
        let run = shape_run(font, &gids, 16.0, 0, &info, RunKind::LATIN);
        run.iter()
            .map(|g| (g.glyph_id, g.x_offset, g.y_offset, g.x_advance))
            .collect::<Vec<_>>()
    };
    assert_eq!(Some(run(kept.font())), face.with_font(run).ok());
}

/// Where `text` leaves ink when drawn at `size`: left, top, right and
/// bottom, in pixels from where it was drawn.
fn ink(font: &Font, text: &str, size: f64) -> Option<(f64, f64, f64, f64)> {
    let pad = (size * 2.0).ceil();
    let canvas = Size::new(
        (font.measure(text, size).width + 2.0 * pad).ceil(),
        size + 2.0 * pad,
    );
    let mut scene = Scene::new(canvas);
    scene.fill_rect(Rect::new(Point::ORIGIN, canvas), Color::WHITE);
    scene.fill_text(
        text,
        Point::new(pad, pad),
        &TextPaint::new(font, size, Color::BLACK),
    );
    let pm = SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY);
    let mut bounds: Option<(u32, u32, u32, u32)> = None;
    for y in 0..pm.size().height {
        for x in 0..pm.size().width {
            if pm.pixel(x, y).is_some_and(|[r, ..]| r < 128) {
                let (l, t, r, b) = bounds.unwrap_or((x, y, x, y));
                bounds = Some((l.min(x), t.min(y), r.max(x + 1), b.max(y + 1)));
            }
        }
    }
    bounds.map(|(l, t, r, b)| {
        (
            f64::from(l) - pad,
            f64::from(t) - pad,
            f64::from(r) - pad,
            f64::from(b) - pad,
        )
    })
}

/// Full-width punctuation takes its room next to kana and ideographs, and
/// an opening bracket is drawn in it (issue #108: each measured 0, and the
/// bracket was drawn an em to the left, with fonts that have the
/// half-width and proportional alternates).
#[test]
fn cjk_punctuation_keeps_its_width() {
    let Ok(cjk) = Font::from_family("cjk", FontStyle::NORMAL) else {
        eprintln!("skipping: no system CJK font");
        return;
    };
    if !cjk.has_glyph('日') {
        eprintln!("skipping: the system's CJK family has no CJK glyphs");
        return;
    }
    eprintln!("cjk family: {:?}", cjk.family_name());
    let width = |text: &str| cjk.measure(text, 16.0).width;
    let em = width("日");
    for mark in ["。", "、", "「", "」", "：", "（", "）"] {
        let w = width(mark);
        assert!(w > em * 0.75 && w < em + 0.5, "{mark} is {w} wide of {em}");
    }
    assert!(width("、、") > em * 1.5 && width("。。。") > em * 2.5);
    // The text of the issue: nothing narrower with punctuation after it.
    for (text, without) in [("す。", "す"), ("す。シ", "すシ"), ("時」と", "時と")] {
        let (w, shorter) = (width(text), width(without));
        assert!(w > shorter + em * 0.5, "{text} {w}, {without} {shorter}");
    }
    assert!(width("の「常") > em * 2.5);
    for text in ["「", "（", "の「常"] {
        let (left, ..) = ink(&cjk, text, 16.0).unwrap();
        assert!(left > -1.0, "{text} is drawn {left} left of its origin");
    }
}

/// An installed Thai font, or `None` (and a note) without one: the
/// families this was checked with, which are what Linux and Android have,
/// and the one Core Text falls back to on macOS and iOS (`.ThonburiUI`,
/// shaped as HarfBuzz shapes it). Windows' own (Leelawadee UI) is not among
/// them, not having been tried.
fn thai() -> Option<Font> {
    const FAMILIES: [&str; 7] = [
        ".ThonburiUI",
        "Noto Sans Thai",
        "Noto Serif Thai",
        "Noto Sans Thai Looped",
        "Loma",
        "Garuda",
        "Waree",
    ];
    let found = FAMILIES.iter().find_map(|family| {
        let font = Font::from_family(family, FontStyle::NORMAL).ok()?;
        // Its own glyph, not a fallback's.
        let own = font.shaped("ท", 16.0);
        (own.len() == 1 && own[0].face_idx == 0 && own[0].glyph_id != 0).then_some(font)
    });
    if found.is_none() {
        eprintln!("skipping: no system Thai font");
    }
    found
}

/// A Thai vowel and tone mark are drawn over their consonant, the tone
/// above the vowel, and take no room (issue #110: they were drawn after
/// it, over the next letter).
#[test]
fn thai_marks_sit_on_their_consonant() {
    let Some(font) = thai() else { return };
    eprintln!("thai family: {:?}", font.family_name());
    let size = 64.0;
    for (consonant, vowel, tone) in [("ท", "ที", "ที่"), ("ช", "ชื", "ชื่"), ("น", "นี", "นี่")]
    {
        let width = font.measure(consonant, size).width;
        for marked in [vowel, tone] {
            let w = font.measure(marked, size).width;
            assert!((w - width).abs() < 0.5, "{marked} is {w} wide, not {width}");
        }
        let (_, top, right, _) = ink(&font, consonant, size).unwrap();
        let (_, vowel_top, vowel_right, _) = ink(&font, vowel, size).unwrap();
        let (_, tone_top, tone_right, _) = ink(&font, tone, size).unwrap();
        for (marked, r) in [(vowel, vowel_right), (tone, tone_right)] {
            assert!(
                r < right + size * 0.15,
                "{marked} reaches {r}, past {right}"
            );
        }
        assert!(vowel_top < top - size * 0.1, "{vowel}: {vowel_top}, {top}");
        assert!(
            tone_top < vowel_top - size * 0.1,
            "{tone}: {tone_top}, not above {vowel_top}"
        );
    }
    // SARA AM's ring sits on the consonant, the tone mark above the ring:
    // nothing reaches left of the consonant, and the tone is on top.
    let (left, top, ..) = ink(&font, "นา", size).unwrap();
    let (am_left, am_top, ..) = ink(&font, "นำ", size).unwrap();
    let (tone_left, tone_top, ..) = ink(&font, "น้ำ", size).unwrap();
    assert!(am_left > left - 1.5 && tone_left > left - 1.5);
    assert!(am_top < top - size * 0.05, "ring {am_top}, letters {top}");
    assert!(tone_top < am_top - size * 0.05, "{tone_top} over {am_top}");
}

/// A mark stacks on the mark before it after the same base, and not on
/// the marks of the base before, though its mark-to-mark lookup skips
/// bases (`IgnoreBaseGlyphs`, as Noto Sans Thai's does): in ที่นี่ the
/// vowel of นี่ sat on the tone mark of ที่, over the ท.
#[test]
fn a_mark_stacks_on_the_marks_of_its_own_base_only() {
    let gpos = layout_table(
        b"DFLT",
        &[
            (b"mark", 4, 0, mark_to_base(1, 2, (400, 700), (100, 0))),
            // (A mark-to-mark subtable is laid out as a mark-to-base one.)
            (b"mkmk", 6, 0x0002, mark_to_base(2, 2, (100, 300), (100, 0))),
        ],
    );
    let font = font(['X', 'Y'], vec![(b"GDEF", gdef()), (b"GPOS", gpos)]);
    // On its base: 300 units right of its origin and 700 up, the pen past
    // the base's 800.
    let on_base = (30.0 - 80.0, -70.0);
    let run = font.shaped("XYXY", 100.0);
    let at = |g: &PositionedGlyph| (g.x_offset, g.y_offset);
    assert_eq!(at(&run[1]), on_base);
    assert_eq!(at(&run[3]), on_base, "{run:?}");
    // Two marks after one base: the second 300 units over the first.
    let stacked = font.shaped("XYY", 100.0);
    assert_eq!(at(&stacked[1]), on_base);
    assert_eq!(
        at(&stacked[2]),
        (on_base.0, on_base.1 - 30.0),
        "{stacked:?}"
    );
}

/// Every lookup of a default-on feature applies, whatever its type: Apple's
/// Khmer, Lao and Sinhala fonts pick a vowel sign's form on its consonant
/// with single and contextual lookups under `clig`. A discretionary
/// feature's don't.
#[test]
fn a_default_features_lookups_apply_whatever_their_type() {
    // A single substitution, glyph 1 → glyph 2, under `feature`.
    let font_with = |feature: &'static [u8; 4]| {
        let gsub = layout_table(b"DFLT", &[(feature, 1, 0, words(&[2, 8, 1, 2, 1, 1, 1]))]);
        font(['X', 'Y'], vec![(b"GSUB", gsub)])
    };
    let ids =
        |font: &Font| -> Vec<u16> { font.shaped("XY", 16.0).iter().map(|g| g.glyph_id).collect() };
    for feature in [b"clig", b"liga", b"rlig", b"calt", b"rclt", b"ccmp"] {
        assert_eq!(
            ids(&font_with(feature)),
            [2, 2],
            "{}",
            String::from_utf8_lossy(feature)
        );
    }
    for feature in [b"dlig", b"salt", b"ss01", b"palt"] {
        assert_eq!(
            ids(&font_with(feature)),
            [1, 2],
            "{}",
            String::from_utf8_lossy(feature)
        );
    }
}

/// An installed font file, or `None` (and a note) without it.
fn system_file(path: &str) -> Option<Font> {
    let found = Font::from_file(path).ok();
    if found.is_none() {
        eprintln!("skipping: no {path}");
    }
    found
}

/// The glyph `font` maps `c` to, before shaping.
fn nominal(font: &Font, c: char) -> u16 {
    let chain = font.chain();
    chain
        .face(0)
        .with_font(|f| f.glyph_index(c))
        .ok()
        .flatten()
        .unwrap_or(0)
}

/// Khmer and Lao vowel signs take their form on the consonant, with no room
/// of their own, in the fonts Core Text falls back to for them on macOS and
/// iOS: the glyph `cmap` maps them to is drawn on a dotted circle, for a
/// sign standing alone.
#[test]
fn apples_khmer_and_lao_signs_sit_on_their_consonant() {
    for (path, text, signs) in [
        (
            "/System/Library/Fonts/Supplemental/Khmer Sangam MN.ttf",
            "សួស្តី",
            &['\u{17BD}', '\u{17B8}'][..],
        ),
        (
            "/System/Library/Fonts/Supplemental/Lao Sangam MN.ttf",
            "ສະບາຍດີ",
            &['\u{0EB5}'][..],
        ),
    ] {
        let Some(font) = system_file(path) else {
            continue;
        };
        let glyphs = font.shaped(text, 32.0);
        for &sign in signs {
            let standalone = nominal(&font, sign);
            assert!(standalone != 0);
            assert!(
                glyphs.iter().all(|g| g.glyph_id != standalone),
                "{text}: {sign:?} drawn on its dotted circle: {glyphs:?}"
            );
        }
        let width = font.measure(text, 32.0).width;
        let bases: String = text.chars().filter(|c| !signs.contains(c)).collect();
        assert!(
            (width - font.measure(&bases, 32.0).width).abs() < 1.0,
            "{text}: the signs take room"
        );
    }
}

/// Sinhala's two-part vowel O is drawn in its parts, its KOMBUVA before the
/// consonant, not as one glyph on a dotted circle.
#[test]
fn apples_sinhala_vowel_o_is_drawn_around_its_consonant() {
    let path = "/System/Library/Fonts/Supplemental/Sinhala Sangam MN.ttc";
    let Some(font) = system_file(path) else {
        return;
    };
    let glyphs = font.shaped("බෝ", 32.0);
    let ids: Vec<u16> = glyphs.iter().map(|g| g.glyph_id).collect();
    assert_eq!(ids[0], nominal(&font, '\u{0DD9}'), "{ids:?}");
    assert_eq!(ids[1], nominal(&font, 'බ'), "{ids:?}");
    assert!(!ids.contains(&nominal(&font, '\u{0DDD}')));
}

/// A Myanmar kinzi is formed above the consonant after it, which isn't
/// stacked under the kinzi's NGA (Noto Sans Myanmar, Core Text's fallback
/// for Myanmar on macOS and iOS).
#[test]
fn a_myanmar_kinzi_is_drawn_over_its_consonant() {
    let Some(font) = system_file("/System/Library/Fonts/NotoSansMyanmar.ttc") else {
        return;
    };
    let glyphs = font.shaped("မင်္ဂလာပါ", 32.0);
    let ids: Vec<u16> = glyphs.iter().map(|g| g.glyph_id).collect();
    // MA, GA, the kinzi, LA, AA, PA, AA: no NGA, LA where it is written.
    assert_eq!(ids.len(), 7, "{ids:?}");
    assert_eq!(&ids[..2], [nominal(&font, 'မ'), nominal(&font, 'ဂ')]);
    assert!(!ids.contains(&nominal(&font, 'င')), "{ids:?}");
    assert_eq!(ids[3], nominal(&font, 'လ'), "{ids:?}");
    assert_eq!(glyphs[2].x_advance, 0.0, "the kinzi takes no room");
}

/// Single substitution: `from` becomes `to`.
pub(super) fn single_subst(from: u16, to: u16) -> Vec<u8> {
    words(&[2, 8, 1, to, 1, 1, from])
}

pub(super) fn ids(font: &Font, text: &str) -> Vec<u16> {
    font.shaped(text, 16.0).iter().map(|g| g.glyph_id).collect()
}

/// A Persian letter with no Presentation Forms-B character (FARSI YEH)
/// takes the forms the font's `init` and `fina` give, as every joining
/// letter does; a ZWNJ keeps two letters apart.
#[test]
fn letters_take_their_joining_forms_from_the_font() {
    // YEH: glyph 1, its initial form glyph 2. KEHEH: glyph 2, its final
    // form glyph 1.
    let gsub = layout_table(
        b"arab",
        &[
            (b"fina", 1, 0, single_subst(2, 1)),
            (b"init", 1, 0, single_subst(1, 2)),
        ],
    );
    let font = font(['\u{6CC}', '\u{6A9}'], vec![(b"GSUB", gsub)]);
    assert_eq!(ids(&font, "\u{6CC}\u{6A9}"), [2, 1], "joined");
    assert_eq!(ids(&font, "\u{6CC}"), [1], "isolated");
    let apart = font.shaped("\u{6CC}\u{200C}\u{6A9}", 16.0);
    let apart_ids: Vec<u16> = apart.iter().map(|g| g.glyph_id).collect();
    assert_eq!((apart_ids[0], apart_ids[2]), (1, 2), "ZWNJ: both isolated");
    assert_eq!(apart[1].x_advance, 0.0, "the ZWNJ takes no room");
}

/// Syriac's ALAPH after another ALAPH takes its second final form
/// (`fin2`), which no Arabic letter has.
#[test]
fn syriac_alaph_takes_its_own_final_form() {
    let gsub = layout_table(b"syrc", &[(b"fin2", 1, 0, single_subst(1, 2))]);
    let font = font(['\u{710}', '\u{712}'], vec![(b"GSUB", gsub)]);
    assert_eq!(ids(&font, "\u{710}\u{710}"), [1, 2]);
    assert_eq!(
        ids(&font, "\u{712}\u{710}"),
        [2, 1],
        "after BETH: fina, not fin2"
    );
}

/// Telugu's vowel sign E and Kannada's I are written after their
/// consonant and drawn above it: they stay after it (the chain's Indic pass
/// moved them before it, as though drawn on its left).
#[test]
fn telugu_and_kannada_vowel_signs_stay_after_their_consonant() {
    for (chars, text) in [(['క', '\u{C46}'], "కె"), (['ಕ', '\u{CBF}'], "ಕಿ")] {
        let font = font(chars, Vec::new());
        assert_eq!(ids(&font, text), [1, 2], "{text}");
    }
}

/// Telugu and Kannada in the fonts Core Text falls back to for them on
/// macOS and iOS, as HarfBuzz shapes them: a vowel sign joined to its
/// consonant, a consonant stacked under the one before, a reph after the
/// consonant it is drawn over.
#[test]
fn apples_telugu_and_kannada_are_shaped_as_harfbuzz_shapes_them() {
    if let Some(font) = system_file("/System/Library/Fonts/NotoSansKannada.ttc") {
        let n = |c| nominal(&font, c);
        // ಕನ್ನಡ: KA, NA, the NA under it, DDA.
        let kannada = ids(&font, "ಕನ್ನಡ");
        assert_eq!(kannada.len(), 4, "{kannada:?}");
        assert_eq!(
            [kannada[0], kannada[1], kannada[3]],
            [n('ಕ'), n('ನ'), n('ಡ')]
        );
        assert!(![n('ನ'), n('\u{CCD}')].contains(&kannada[2]), "{kannada:?}");
        // ಧರ್ಮ: DHA, MA, then the reph.
        let dharma = ids(&font, "ಧರ್ಮ");
        assert_eq!(dharma.len(), 3, "{dharma:?}");
        assert_eq!(&dharma[..2], [n('ಧ'), n('ಮ')]);
        assert!(![n('ರ'), n('\u{CCD}')].contains(&dharma[2]));
        // ಕೆ: one glyph, KA with its vowel sign.
        let ke = ids(&font, "ಕೆ");
        assert!(ke.len() == 1 && ke[0] != n('ಕ'), "{ke:?}");
    }
    if let Some(font) = system_file("/System/Library/Fonts/KohinoorTelugu.ttc") {
        let n = |c| nominal(&font, c);
        // తెలుగు: TE, LU, GU, each one glyph.
        let telugu = ids(&font, "తెలుగు");
        assert_eq!(telugu.len(), 3, "{telugu:?}");
        assert!(![n('త'), n('\u{C46}')].contains(&telugu[0]), "{telugu:?}");
        // నమస్కారం: NA, MA, SA with AA, the KA under it, RA, ANUSVARA.
        let hello = ids(&font, "నమస్కారం");
        assert_eq!(hello.len(), 6, "{hello:?}");
        assert_eq!(&hello[..2], [n('న'), n('మ')]);
    }
}

/// Ligature substitution: `first` and `second` become `ligature`.
pub(super) fn ligature(first: u16, second: u16, ligature: u16) -> Vec<u8> {
    words(&[1, 18, 1, 8, 1, 4, ligature, 2, second, 1, 1, first])
}

/// Mark-to-ligature attachment: `mark`'s anchor on component 1 or 2 of
/// `ligature`.
fn mark_to_ligature(ligature: u16, mark: u16, components: [(i16, i16); 2]) -> Vec<u8> {
    let [(x1, y1), (x2, y2)] = components;
    #[rustfmt::skip]
    let table = [
        1, 12, 18, 1, 24, 36,
        1, 1, mark,
        1, 1, ligature,
        1, 0, 6, 1, 100, 0,
        1, 4,
        2, 6, 12, 1, x1 as u16, y1 as u16, 1, x2 as u16, y2 as u16,
    ];
    words(&table)
}

/// A mark between the two parts of a ligature goes on the first part, the
/// one it follows: the ligature (`liga`, which skips marks) is formed in
/// the same call to the lookup engine as the positioning, which then knows
/// what it stands for (the shadda of اللّه in Noto Naskh Arabic).
#[test]
fn a_mark_in_a_ligature_goes_on_the_part_it_follows() {
    let gsub = layout_table(b"DFLT", &[(b"liga", 4, 0x0008, ligature(1, 1, 1))]);
    let gpos = layout_table(
        b"DFLT",
        &[(
            b"mark",
            5,
            0,
            mark_to_ligature(1, 2, [(200, 700), (600, 700)]),
        )],
    );
    let font = font(
        ['X', '\u{301}'],
        vec![(b"GDEF", gdef()), (b"GSUB", gsub), (b"GPOS", gpos)],
    );
    let run = font.shaped("X\u{301}X", 100.0);
    let ids: Vec<u16> = run.iter().map(|g| g.glyph_id).collect();
    assert_eq!(ids, [1, 2], "the ligature, then the mark");
    // On the first part: 200 units right of the ligature's origin, the
    // mark's own anchor 100 in, the pen 800 past.
    assert_eq!((run[1].x_offset, run[1].y_offset), (10.0 - 80.0, -70.0));
}

/// The advance, offsets and glyphs of `text`'s last glyph in `font`, at an
/// em of 1000 pixels (one a font unit), and its glyphs.
fn last_mark(font: &Font, text: &str) -> (Vec<u16>, (f32, f32, f32)) {
    let run = font.shaped(text, 1000.0);
    let ids = run.iter().map(|g| g.glyph_id).collect();
    let g = run.last().expect("glyphs");
    (ids, (g.x_advance, g.x_offset, g.y_offset))
}

/// In a font with no `GPOS`, a mark after a ligature goes over the last of
/// its parts, and one the ligature stepped over goes over the part it
/// follows, as HarfBuzz places them by fallback, the ligature's advance cut
/// into as many parts. A ligature of a letter and a mark has no parts.
#[test]
fn a_mark_placed_by_fallback_goes_over_its_part_of_a_ligature() {
    let liga = |flag, parts: [u16; 2]| {
        let lookup = ligature(parts[0], parts[1], 1);
        let gsub = layout_table(b"DFLT", &[(b"liga", 4, flag, lookup)]);
        font(['X', '\u{301}'], vec![(b"GSUB", gsub)])
    };
    // The acute (600 wide, no left bearing) centered over the second half
    // of the 800 units of XX: 400 + (400 - 600) / 2 = 300 from the
    // ligature's origin, the pen 800 past it; a sixteenth of an em over
    // the ligature's top (700).
    let letters = liga(0x0008, [1, 1]);
    assert_eq!(
        last_mark(&letters, "XX\u{301}"),
        (vec![1, 2], (0.0, 300.0 - 800.0, -762.0))
    );
    // Stepped over (the lookup skips marks): over the first half.
    assert_eq!(
        last_mark(&letters, "X\u{301}X"),
        (vec![1, 2], (0.0, -100.0 - 800.0, -762.0))
    );
    // A letter and a mark make no parts: over the whole.
    let with_mark = liga(0, [1, 2]);
    assert_eq!(
        last_mark(&with_mark, "X\u{301}\u{301}"),
        (vec![1, 2], (0.0, 100.0 - 800.0, -762.0))
    );
}

/// A font with CFF outlines and no `GPOS` has its marks placed by
/// fallback against the boxes its outlines give, a mark's from its box's
/// left (where in a font with `glyf` it is from its left bearing), as
/// HarfBuzz reads them.
#[test]
fn a_cff_fonts_marks_are_placed_by_fallback() {
    use crate::render::font::cff_tests::otf;
    let cff = Font::from_bytes(otf("Fallback in CFF", ['X', '\u{301}'], false)).unwrap();
    // The arch from 100 to 700, centered over the square's advance: 0 from
    // the base's origin; a sixteenth of an em over its top.
    assert_eq!(
        last_mark(&cff, "X\u{301}"),
        (vec![1, 2], (0.0, -800.0, -762.0))
    );
    let glyf = font(['X', '\u{301}'], Vec::new());
    assert_eq!(
        last_mark(&glyf, "X\u{301}"),
        (vec![1, 2], (0.0, 100.0 - 800.0, -762.0))
    );
}

/// A mark after a Hangul syllable is placed by fallback too, as HarfBuzz's
/// Hangul shaper places it since 12.2 (8.3 left it its room).
#[test]
fn a_hangul_syllables_mark_is_placed_by_fallback() {
    let font = font(['가', '\u{301}'], Vec::new());
    assert_eq!(
        last_mark(&font, "가\u{301}"),
        (vec![1, 2], (0.0, 100.0 - 800.0, -762.0))
    );
}

/// A `trak` table, horizontal, with `tracks` (each its value and its
/// tracking at each of `sizes`, in font units).
fn trak(sizes: &[i32], tracks: &[(i32, &[i16])]) -> Vec<u8> {
    let n = tracks.len();
    let size_table = 12 + 8 + 8 * n;
    let mut out = 0x0001_0000u32.to_be_bytes().to_vec();
    out.extend(words(&[0, 12, 0, 0]));
    out.extend(words(&[n as u16, sizes.len() as u16]));
    out.extend((size_table as u32).to_be_bytes());
    let values = size_table + 4 * sizes.len();
    for (k, (track, _)) in tracks.iter().enumerate() {
        out.extend((track << 16).to_be_bytes());
        out.extend(words(&[256, (values + 2 * sizes.len() * k) as u16]));
    }
    for size in sizes {
        out.extend((size << 16).to_be_bytes());
    }
    for (_, at) in tracks {
        out.extend(at.iter().flat_map(|v| v.to_be_bytes()));
    }
    out
}

/// The tracking at a size is the normal track's (0), interpolated between
/// the sizes the table lists, as HarfBuzz reads it; between two tracks
/// either side of 0 where none is 0; the one track a table has.
#[test]
fn tracking_is_read_at_the_normal_track_and_the_texts_size() {
    let table = trak(
        &[12, 24],
        &[(-1, &[50, 40]), (0, &[100, -100]), (1, &[150, 0])],
    );
    let at = Tracking::parse(&table).unwrap();
    for (size, expected) in [(12.0, 100.0), (18.0, 0.0), (6.0, 100.0), (30.0, -100.0)] {
        assert_eq!(at.at(size), expected, "at {size}");
    }
    let between = Tracking::parse(&trak(&[12], &[(-1, &[50]), (1, &[150])])).unwrap();
    assert_eq!(between.at(12.0), 100.0);
    let one = Tracking::parse(&trak(&[12], &[(-1, &[46])])).unwrap();
    assert_eq!(one.at(17.0), 46.0);
}

/// A font with `trak` and `STAT` (Apple's SF fonts) widens each letter by
/// its tracking at the text's size, but not a mark on it; one without
/// `STAT` doesn't, as HarfBuzz doesn't.
#[test]
fn tracking_widens_each_grapheme_in_a_modern_font() {
    let stat = words(&[1, 1, 8, 0, 0, 0, 0, 0]);
    let tracked = |with_stat: bool| {
        let mut tables = vec![
            (b"GDEF", gdef()),
            (b"trak", trak(&[10, 20], &[(0, &[100, 100])])),
        ];
        if with_stat {
            tables.push((b"STAT", stat.clone()));
        }
        font(['X', '\u{301}'], tables)
    };
    // At 100 px a font unit is a tenth of a pixel: 80 px a letter, and 10
    // px of tracking.
    let modern = tracked(true);
    assert_eq!(modern.measure("XX", 100.0).width, 180.0);
    assert_eq!(
        modern.measure("X\u{301}", 100.0).width,
        90.0,
        "one grapheme"
    );
    assert_eq!(tracked(false).measure("XX", 100.0).width, 160.0);
}

/// A Telugu vowel sign with no consonant before it is drawn on a dotted
/// circle, as HarfBuzz draws it, the circle from the font that draws the
/// sign (a fallback's here, not the primary font's), and not where that
/// font has none.
#[test]
fn a_vowel_sign_alone_is_drawn_on_the_dotted_circle_of_its_font() {
    let telugu = font(['\u{25CC}', '\u{C3F}'], Vec::new());
    assert_eq!(ids(&telugu, "\u{C3F}"), [1, 2]);
    let latin = font(['\u{25CC}', 'X'], Vec::new());
    let run = latin.with_fallback(&telugu).shaped("\u{C3F}", 16.0);
    let faces: Vec<(u16, u16)> = run.iter().map(|g| (g.face_idx, g.glyph_id)).collect();
    assert_eq!(faces, [(1, 1), (1, 2)], "both from the fallback");
    let without = font(['క', '\u{C3F}'], Vec::new());
    assert_eq!(ids(&without, "\u{C3F}"), [2]);
}

/// A letter and its accent written apart are drawn with the font's glyph
/// for both, as HarfBuzz draws them (macOS gives file names so, and some
/// input methods type so); a font without that glyph draws the two.
#[test]
fn a_letter_and_its_accent_are_composed_where_the_font_has_both() {
    let composed = font(['e', 'é'], Vec::new());
    assert_eq!(ids(&composed, "e\u{301}"), [2]);
    assert_eq!(ids(&composed, "é"), [2]);
    let apart = font(['e', '\u{301}'], Vec::new());
    assert_eq!(ids(&apart, "e\u{301}"), [1, 2]);
    // Two accents typed in either order: the dot below first, composed
    // with the letter (ệ is ẹ and a circumflex, and the font lacks it).
    let dotted = font(['e', 'ẹ'], Vec::new());
    assert_eq!(ids(&dotted, "e\u{323}\u{302}"), [2, 0]);
    assert_eq!(ids(&dotted, "e\u{302}\u{323}"), [2, 0]);
}

/// Hebrew points in HarfBuzz's order, SHIN DOT before QAMATS whichever is
/// typed first; composed into the presentation form for the letter and the
/// dot (U+FB2A) in a font that doesn't place its marks, and not in one
/// that does.
#[test]
fn hebrew_points_are_ordered_and_composed_as_harfbuzz_does() {
    let points = font(['\u{5B8}', '\u{5C1}'], Vec::new());
    assert_eq!(ids(&points, "\u{5E9}\u{5B8}\u{5C1}"), [0, 2, 1]);
    assert_eq!(ids(&points, "\u{5E9}\u{5C1}\u{5B8}"), [0, 2, 1]);
    let forms = font(['\u{5E9}', '\u{FB2A}'], Vec::new());
    assert_eq!(ids(&forms, "\u{5E9}\u{5C1}"), [2]);
    let gpos = layout_table(
        b"hebr",
        &[(b"mark", 4, 0, mark_to_base(1, 2, (400, 700), (100, 0)))],
    );
    let placed = font(['\u{5E9}', '\u{FB2A}'], vec![(b"GPOS", gpos)]);
    assert_eq!(ids(&placed, "\u{5E9}\u{5C1}"), [1, 0]);
}

/// Conjoining jamo are drawn as the syllable they spell where the font has
/// it (ᄀ ᅡ ᆨ as 각), as HarfBuzz composes them.
#[test]
fn conjoining_jamo_are_composed_into_their_syllable() {
    let syllable = font(['\u{1100}', '각'], Vec::new());
    assert_eq!(ids(&syllable, "\u{1100}\u{1161}\u{11A8}"), [2]);
    let jamo = font(['\u{1100}', '\u{1161}'], Vec::new());
    assert_eq!(ids(&jamo, "\u{1100}\u{1161}"), [1, 2]);
}

/// A Bengali vowel sign drawn before its consonant goes before it, and
/// takes the font's `init` form at the start of a word only.
#[test]
fn a_bengali_vowel_sign_first_in_a_word_takes_its_initial_form() {
    // KA glyph 1, E glyph 2; `init` makes E glyph 0.
    let gsub = layout_table(b"bng2", &[(b"init", 1, 0, single_subst(2, 0))]);
    let font = font(['\u{995}', '\u{9C7}'], vec![(b"GSUB", gsub)]);
    assert_eq!(ids(&font, "\u{995}\u{9C7}"), [0, 1]);
    assert_eq!(ids(&font, "\u{995}\u{995}\u{9C7}"), [1, 2, 1]);
}

/// Khmer's COENG RO goes before its consonant, as `pref` alone acts on it
/// there, and not on a RO that begins a syllable.
#[test]
fn a_khmer_subscript_ro_goes_before_its_consonant() {
    // COENG glyph 1, RO glyph 2; `pref` makes RO glyph 1. KA is missing.
    let gsub = layout_table(b"khmr", &[(b"pref", 1, 0, single_subst(2, 1))]);
    let font = font(['\u{17D2}', '\u{179A}'], vec![(b"GSUB", gsub)]);
    assert_eq!(ids(&font, "\u{1780}\u{17D2}\u{179A}"), [1, 1, 0]);
    assert_eq!(ids(&font, "\u{179A}"), [2]);
}

/// Devanagari's reph in the font Core Text falls back to on macOS, as
/// HarfBuzz shapes it: after the consonant it is drawn over (धर्म: DHA, MA,
/// the reph).
#[test]
fn apples_devanagari_reph_follows_its_consonant() {
    let Some(font) = system_file("/System/Library/Fonts/Kohinoor.ttc") else {
        return;
    };
    let n = |c| nominal(&font, c);
    let dharma = ids(&font, "धर्म");
    assert_eq!(dharma.len(), 3, "{dharma:?}");
    assert_eq!(&dharma[..2], [n('ध'), n('म')]);
    assert!(![n('र'), n('\u{94D}')].contains(&dharma[2]), "{dharma:?}");
}

/// Each glyph of `font`'s shaping of `text` at 1000 px, one pixel per font
/// unit: its id, offsets (y up) and advance.
fn units(font: &Font, text: &str) -> Vec<(u16, f32, f32, f32)> {
    let run = font.shaped(text, 1000.0);
    run.iter()
        .map(|g| (g.glyph_id, g.x_offset, -g.y_offset, g.x_advance))
        .collect()
}

/// A `GDEF` of version 1.0 that classes no glyph.
fn gdef_without_classes() -> Vec<u8> {
    words(&[1, 0, 0, 0, 0, 0])
}

/// A font that doesn't class its glyphs has them classed by their
/// characters, as HarfBuzz classes them: a kerning lookup that skips marks
/// kerns the letters either side of one, and a mark takes no room. A font
/// that classes them keeps its classes.
#[test]
fn glyphs_a_font_doesnt_class_are_classed_by_their_characters() {
    let kern = || layout_table(b"DFLT", &[(b"kern", 2, 0x0008, pair(1, 1, -100))]);
    let none = font(['A', '\u{301}'], vec![(b"GPOS", kern())]);
    let unclassed = font(
        ['A', '\u{301}'],
        vec![(b"GDEF", gdef_without_classes()), (b"GPOS", kern())],
    );
    for font in [&none, &unclassed] {
        assert_eq!(
            units(font, "A\u{301}A"),
            [
                (1, 0.0, 0.0, 700.0),
                (2, 0.0, 0.0, 0.0),
                (1, 0.0, 0.0, 800.0)
            ]
        );
    }
    // `GDEF` says the accent is a base: it isn't skipped, and keeps its room.
    let bases = words(&[1, 0, 12, 0, 0, 0, 2, 1, 1, 2, 1]);
    let classed = font(['A', '\u{301}'], vec![(b"GDEF", bases), (b"GPOS", kern())]);
    let unchanged = [
        (1, 0.0, 0.0, 800.0),
        (2, 0.0, 0.0, 800.0),
        (1, 0.0, 0.0, 800.0),
    ];
    assert_eq!(units(&classed, "A\u{301}A"), unchanged);
    // So is a font with `morx` and `GSUB`, which is shaped with `morx` (of
    // no chains here), as HarfBuzz and Core Text shape it.
    let gsub = layout_table(b"DFLT", &[(b"ccmp", 1, 0, single_subst(2, 2))]);
    let both = font(
        ['A', '\u{301}'],
        vec![
            (b"GPOS", kern()),
            (b"GSUB", gsub),
            (b"morx", words(&[2, 0, 0, 0])),
        ],
    );
    assert_eq!(
        units(&both, "A\u{301}A"),
        [
            (1, 0.0, 0.0, 700.0),
            (2, 0.0, 0.0, 0.0),
            (1, 0.0, 0.0, 800.0)
        ]
    );
}

/// In a font with no `GPOS`, marks are placed as HarfBuzz places them
/// there: centered over the base's advance a sixteenth of an em above its
/// box, the next of the same class above that, one below under the box;
/// not in right-to-left text.
#[test]
fn marks_a_font_doesnt_place_are_placed_by_their_class() {
    // Glyphs 1 and 2 are 800 units wide, their boxes 600 by 700 from 100
    // across (but a left bearing of 0).
    let above = font(['x', '\u{301}'], Vec::new());
    assert_eq!(
        units(&above, "x\u{301}\u{301}"),
        [
            (1, 0.0, 0.0, 800.0),
            (2, -700.0, 762.0, 0.0),
            (2, -700.0, 1524.0, 0.0)
        ]
    );
    let below = font(['x', '\u{323}'], Vec::new());
    assert_eq!(
        units(&below, "x\u{323}"),
        [(1, 0.0, 0.0, 800.0), (2, -700.0, -762.0, 0.0)]
    );
    // ALEF and QAMATS: right to left, the point stays where it is drawn,
    // as Core Text leaves it (HarfBuzz places it under the letter).
    let hebrew = font(['\u{5D0}', '\u{5B8}'], Vec::new());
    assert_eq!(
        units(&hebrew, "\u{5D0}\u{5B8}"),
        [(1, 0.0, 0.0, 800.0), (2, 0.0, 0.0, 0.0)]
    );
    // A font whose `GPOS` places nothing leaves its marks where they are,
    // as HarfBuzz does.
    let positioned = font(
        ['x', '\u{301}'],
        vec![(b"GPOS", layout_table(b"DFLT", &[]))],
    );
    assert_eq!(
        units(&positioned, "x\u{301}"),
        [(1, 0.0, 0.0, 800.0), (2, 0.0, 0.0, 0.0)]
    );
}

/// A mark stacks on a mark, not on a glyph `GDEF` calls a base that the
/// mark-to-mark lookup has an anchor for (Liberation Sans's accents).
#[test]
fn a_mark_stacks_on_a_mark_alone() {
    let gpos = || {
        layout_table(
            b"DFLT",
            &[
                (b"mark", 4, 0, mark_to_base(1, 2, (400, 700), (100, 0))),
                (b"mkmk", 6, 0, mark_to_base(2, 2, (100, 900), (100, 0))),
            ],
        )
    };
    let marks = font(['x', '\u{301}'], vec![(b"GDEF", gdef()), (b"GPOS", gpos())]);
    assert_eq!(
        units(&marks, "x\u{301}\u{301}"),
        [
            (1, 0.0, 0.0, 800.0),
            (2, -500.0, 700.0, 0.0),
            (2, -500.0, 1600.0, 0.0)
        ]
    );
    let bases = words(&[1, 0, 12, 0, 0, 0, 2, 1, 1, 2, 1]);
    let accents = font(['x', '\u{301}'], vec![(b"GDEF", bases), (b"GPOS", gpos())]);
    assert_eq!(
        units(&accents, "x\u{301}\u{301}"),
        [
            (1, 0.0, 0.0, 800.0),
            (2, -500.0, 700.0, 800.0),
            (2, 0.0, 0.0, 800.0)
        ]
    );
}

/// HarfBuzz leaves marks their advance where `kerx` kerns, and where a
/// `kern` table with a state machine does; and places them by fallback only
/// where nothing positions them.
#[test]
fn marks_lose_their_room_and_are_placed_where_harfbuzz_does_it() {
    let plan = |f: fn(&mut MarkPlan)| {
        let mut plan = MarkPlan::default();
        f(&mut plan);
        plan
    };
    let gpos_kern = || true;
    let no_gpos_kern = || false;
    assert!(plan(|_| {}).zeroes_marks(no_gpos_kern));
    assert!(plan(|_| {}).places_no_marks());
    let kerx = plan(|p| p.kerx = true);
    assert!(!kerx.zeroes_marks(no_gpos_kern) && !kerx.places_no_marks());
    // `kerx` beside `GSUB` and `GPOS` kerns where `GPOS` doesn't.
    let beside = plan(|p| (p.kerx, p.gsub, p.gpos) = (true, true, true));
    assert!(beside.zeroes_marks(gpos_kern));
    assert!(!beside.zeroes_marks(no_gpos_kern));
    let machine = plan(|p| (p.kern, p.kern_machine) = (true, true));
    assert!(!machine.zeroes_marks(no_gpos_kern) && machine.places_no_marks());
    let with_gpos = plan(|p| (p.kern, p.kern_machine, p.gpos) = (true, true, true));
    assert!(with_gpos.zeroes_marks(gpos_kern) && !with_gpos.places_no_marks());
    let cross = plan(|p| (p.kern, p.kern_cross) = (true, true));
    assert!(cross.zeroes_marks(no_gpos_kern) && !cross.places_no_marks());
    // The tables' bits: Microsoft's cross-stream bit, Apple's and its
    // state machine.
    let ms = words(&[0, 1, 0, 6, 0x0005]);
    assert_eq!(kern_kind(&ms), (true, true, false));
    let apple = [
        0x0001_0000u32.to_be_bytes(),
        1u32.to_be_bytes(),
        8u32.to_be_bytes(),
    ]
    .concat();
    let apple = [apple, vec![0x00, 0x01, 0, 0]].concat();
    assert_eq!(kern_kind(&apple), (true, false, true));
    assert_eq!(kern_kind(&words(&[0, 0])), (false, false, false));
}

/// A default-ignorable character between a mark and its letter, or
/// between two letters, is stepped over by positioning, as HarfBuzz steps
/// over it: the mark goes on the letter, the letters are kerned, and it
/// is left out where the font has no space to draw it as. `mark`'s lookups
/// see a ZWJ (HarfBuzz's `F_MANUAL_ZWJ`), the other features' don't.
#[test]
fn positioning_steps_over_default_ignorable_characters() {
    let to_base = || mark_to_base(1, 2, (400, 700), (100, 0));
    let abvm = font(
        ['X', '\u{301}'],
        vec![
            (b"GDEF", gdef()),
            (
                b"GPOS",
                layout_table(
                    b"DFLT",
                    &[
                        (b"abvm", 4, 0, to_base()),
                        (b"kern", 2, 0, pair(1, 1, -100)),
                    ],
                ),
            ),
        ],
    );
    // The font has no space: its missing glyph stands for the joiner, with
    // no advance.
    let hidden = (0, 0.0, 0.0, 0.0);
    let attached = [(1, 0.0, 0.0, 800.0), hidden, (2, -500.0, 700.0, 0.0)];
    let kerned = [(1, 0.0, 0.0, 700.0), hidden, (1, 0.0, 0.0, 800.0)];
    for c in ['\u{200C}', '\u{200D}', '\u{2060}', '\u{FE00}', '\u{34F}'] {
        assert_eq!(units(&abvm, &format!("X{c}\u{301}")), attached, "{c:?}");
        assert_eq!(units(&abvm, &format!("X{c}X")), kerned, "{c:?}");
    }
    let mark = font(
        ['X', '\u{301}'],
        vec![
            (b"GDEF", gdef()),
            (
                b"GPOS",
                layout_table(
                    b"DFLT",
                    &[
                        (b"kern", 2, 0, pair(1, 1, -100)),
                        (b"mark", 4, 0, to_base()),
                    ],
                ),
            ),
        ],
    );
    assert_eq!(units(&mark, "X\u{200C}\u{301}"), attached);
    assert_eq!(units(&mark, "X\u{200D}X"), kerned);
    assert_eq!(
        units(&mark, "X\u{200D}\u{301}\u{301}"),
        [
            (1, 0.0, 0.0, 800.0),
            hidden,
            (2, 0.0, 0.0, 0.0),
            (2, 0.0, 0.0, 0.0)
        ]
    );
    assert_eq!(
        units(&mark, "X\u{301}\u{200D}"),
        [attached[0], attached[2], hidden]
    );
}

/// A default-ignorable character no lookup changed is drawn as the font's
/// space with no advance, whatever the font has for it, as HarfBuzz draws
/// it (`hb_ot_hide_default_ignorables`): a joiner, a zero-width space, a
/// word joiner, a direction mark. A soft hyphen too, but the letters
/// either side of it aren't kerned: the layout draws its hyphen. A mark
/// placed by fallback goes on past one.
#[test]
fn a_default_ignorable_character_is_drawn_as_a_space_with_no_advance() {
    let gpos = layout_table(b"DFLT", &[(b"kern", 2, 0, pair(1, 1, -100))]);
    let spaced = font(['X', ' '], vec![(b"GPOS", gpos)]);
    for c in ['\u{200D}', '\u{200B}', '\u{2060}', '\u{FEFF}', '\u{200E}'] {
        assert_eq!(
            units(&spaced, &format!("X{c}X")),
            [
                (1, 0.0, 0.0, 700.0),
                (2, 0.0, 0.0, 0.0),
                (1, 0.0, 0.0, 800.0)
            ],
            "{c:?}"
        );
    }
    assert_eq!(
        units(&spaced, "X\u{AD}X"),
        [
            (1, 0.0, 0.0, 800.0),
            (2, 0.0, 0.0, 0.0),
            (1, 0.0, 0.0, 800.0)
        ]
    );
    let above = font(['x', '\u{301}'], Vec::new());
    assert_eq!(
        units(&above, "x\u{200C}\u{301}"),
        [
            (1, 0.0, 0.0, 800.0),
            (0, 0.0, 0.0, 0.0),
            (2, -700.0, 762.0, 0.0)
        ]
    );
}

/// The Universal Shaping Engine's and Myanmar's marks lose their advance
/// before positioning, as HarfBuzz takes it
/// (`HB_OT_SHAPE_ZERO_WIDTH_MARKS_BY_GDEF_EARLY`): a lookup can give a mark
/// one back. Elsewhere a mark has none after positioning, whatever a lookup
/// gives it (`…_LATE`).
#[test]
fn a_lookup_gives_a_mark_of_the_universal_engine_an_advance() {
    let gpos = |script| layout_table(script, &[(b"dist", 1, 0, single(2, 50, 200))]);
    // Balinese KA and its vowel sign ULU.
    let balinese = font(
        ['\u{1B13}', '\u{1B36}'],
        vec![(b"GDEF", gdef()), (b"GPOS", gpos(b"bali"))],
    );
    assert_eq!(
        units(&balinese, "\u{1B13}\u{1B36}"),
        [(1, 0.0, 0.0, 800.0), (2, 50.0, 0.0, 200.0)]
    );
    let latin = font(
        ['x', '\u{301}'],
        vec![(b"GDEF", gdef()), (b"GPOS", gpos(b"DFLT"))],
    );
    assert_eq!(
        units(&latin, "x\u{301}"),
        [(1, 0.0, 0.0, 800.0), (2, 50.0, 0.0, 0.0)]
    );
}

/// A ligature of a letter and the marks after it is a letter to HarfBuzz,
/// with no parts, and one of marks keeps none: positioning is then told
/// nothing of their parts (see [`letters_and_marks_only`]). Not one of two
/// letters, which has.
#[test]
fn a_ligature_of_a_letter_and_marks_has_no_parts() {
    let shape = |parts: [u16; 2], glyphs: &[u16]| {
        let liga = ligature(parts[0], parts[1], 1);
        let gsub = layout_table(b"DFLT", &[(b"liga", 4, 0, liga)]);
        let bytes = ttf_with(
            "Ligatures",
            ['X', '\u{301}'],
            vec![(b"GDEF", gdef()), (b"GSUB", gsub)],
        );
        let font = oxideav_ttf::Font::from_bytes(&bytes).unwrap();
        let run: Vec<RunGlyph> = glyphs
            .iter()
            .enumerate()
            .map(|(i, &g)| RunGlyph::new(g, i as u32))
            .collect();
        let options = ShapeOptions::new(*b"DFLT").with_feature(*b"liga");
        letters_and_marks_only(&font, &run, &font.shape_glyphs(&run, &options))
    };
    assert!(shape([1, 2], &[1, 2, 2]), "X and its accent");
    assert!(shape([2, 2], &[1, 2, 2]), "two accents");
    assert!(!shape([1, 1], &[1, 1, 2]), "two letters");
    assert!(!shape([1, 2], &[2, 1]), "no ligature");
}

/// Which shaper a run goes through is its font's to decide, from the
/// script tags its `GSUB` lists, as HarfBuzz decides it: a font for no
/// script in particular (its features under the default script or Latin)
/// gets the default shaper, which puts nothing in another order; one that
/// lists an Indic script under `dev3` the Universal Shaping Engine, which
/// takes a mark's advance away where the Indic shaper keeps it; Myanmar
/// under `mymr` the default shaper too; Khmer its own whatever it lists.
#[test]
fn the_fonts_script_tags_pick_the_shaper() {
    let shaped = |chars: [char; 2], script: &[u8; 4]| {
        let tables = vec![(b"GDEF", gdef()), (b"GSUB", layout_table(script, &[]))];
        let run = font(chars, tables).shaped(&chars.iter().collect::<String>(), 100.0);
        let ids: Vec<u16> = run.iter().map(|g| g.glyph_id).collect();
        let advances: Vec<f32> = run.iter().map(|g| g.x_advance).collect();
        (ids, advances)
    };
    // Devanagari KA and its vowel sign I (classed as a mark), which the
    // Indic shaper and the Universal Shaping Engine draw first.
    let ki = ['\u{915}', '\u{93F}'];
    for tag in [b"dev2", b"deva", b"dflt"] {
        assert_eq!(shaped(ki, tag), (vec![2, 1], vec![80.0, 80.0]), "{tag:?}");
    }
    assert_eq!(shaped(ki, b"dev3"), (vec![2, 1], vec![0.0, 80.0]));
    assert_eq!(shaped(ki, b"DFLT").0, [1, 2]);
    assert_eq!(shaped(ki, b"latn").0, [1, 2]);
    // Myanmar KA and its vowel sign E, drawn first by its shaper.
    let ke = ['\u{1000}', '\u{1031}'];
    assert_eq!(shaped(ke, b"mym2").0, [2, 1]);
    assert_eq!(shaped(ke, b"mymr").0, [1, 2]);
    assert_eq!(shaped(ke, b"DFLT").0, [1, 2]);
    // Khmer KA and its vowel sign E.
    let khmer = ['\u{1780}', '\u{17C1}'];
    assert_eq!(shaped(khmer, b"khmr").0, [2, 1]);
    assert_eq!(shaped(khmer, b"DFLT").0, [2, 1]);
    // Sinhala KA and its vowel sign KOMBUVA, by the Universal Shaping
    // Engine but in a font for no script.
    let ke = ['\u{D9A}', '\u{DD9}'];
    assert_eq!(shaped(ke, b"sinh").0, [2, 1]);
    assert_eq!(shaped(ke, b"latn").0, [1, 2]);
}

/// The script tags a `GSUB` lists are read from its script list, and
/// HarfBuzz's picks the run's own first (an Indic script's `dev3` before
/// its `dev2`), then the default script, then Latin.
#[test]
fn the_script_tag_is_picked_as_harfbuzz_picks_it() {
    let gsub = layout_table(b"dev2", &[]);
    assert_eq!(script_list_tags(&gsub), [*b"dev2"]);
    assert_eq!(script_list_tags(&[]), Vec::<[u8; 4]>::new());
    let face = |tags: &[&[u8; 4]]| FaceShaping {
        gsub_scripts: tags.iter().map(|&&t| t).collect(),
        ..FaceShaping::default()
    };
    let deva = script_tags(Script::Devanagari);
    assert_eq!(
        face(&[b"DFLT", b"dev2", b"dev3"]).gsub_script(deva),
        Some(*b"dev3")
    );
    assert_eq!(face(&[b"DFLT", b"deva"]).gsub_script(deva), Some(*b"deva"));
    assert_eq!(face(&[b"latn", b"cyrl"]).gsub_script(deva), Some(*b"latn"));
    assert_eq!(face(&[b"cyrl"]).gsub_script(deva), None);
    assert_eq!(face(&[b"cyrl"]).shaper(Script::Devanagari), Shaper::Indic);
    assert_eq!(face(&[b"DFLT"]).shaper(Script::Devanagari), Shaper::Default);
    assert_eq!(face(&[b"knd3"]).shaper(Script::Kannada), Shaper::Use);
    assert_eq!(face(&[b"mymr"]).shaper(Script::Myanmar), Shaper::Default);
    assert_eq!(
        face(&[b"mym2", b"mymr"]).shaper(Script::Myanmar),
        Shaper::Myanmar
    );
    assert_eq!(face(&[b"DFLT"]).shaper(Script::Khmer), Shaper::Khmer);
    assert_eq!(face(&[b"DFLT"]).shaper(Script::Syriac), Shaper::Default);
    assert_eq!(face(&[b"latn"]).shaper(Script::Syriac), Shaper::Arabic);
    assert_eq!(face(&[b"DFLT"]).shaper(Script::Arabic), Shaper::Arabic);
    assert_eq!(face(&[b"DFLT"]).shaper(Script::Balinese), Shaper::Default);
    assert_eq!(face(&[]).shaper(Script::Balinese), Shaper::Use);
}

/// HarfBuzz 15.2 cuts a syllable of more than 64 characters into pieces
/// of 64 and one of the rest, each a syllable of the same kind numbered
/// apart from its neighbours: all but the last with the two lowest
/// numbers that are neither the syllable's nor the one's before, in turn,
/// the last with the syllable's own. Its machines number the syllables 1
/// to 15 and round again.
#[test]
fn a_long_syllable_is_cut_into_pieces_numbered_as_harfbuzz_numbers_them() {
    let cuts = [(1, 2), (1 + 64 * 2 + 3, 5), (1 + 64 * 2 + 4, 1)];
    assert_eq!(
        pieces(&cuts, false),
        [
            (1, 1 << 4 | 2),
            (65, 3 << 4 | 5),
            (129, 4 << 4 | 5),
            (132, 2 << 4 | 5),
            (133, 3 << 4 | 1)
        ]
    );
    // 64 characters are one piece; the first syllable has none before it.
    assert_eq!(pieces(&[(64, 1)], false), [(64, 1 << 4 | 1)]);
    assert_eq!(
        pieces(&[(65, 1)], false),
        [(64, 2 << 4 | 1), (65, 1 << 4 | 1)]
    );
    // The 16th syllable is numbered 1; what comes before the first
    // syllable (`lead`) is numbered 0, and not counted.
    let ones: Vec<(usize, u32)> = (1..=16).map(|end| (end, 0)).collect();
    assert_eq!(pieces(&ones, false)[15], (16, 1 << 4));
    assert_eq!(pieces(&ones, true)[..2], [(1, 0), (2, 1 << 4)]);
    // A syllable longer still, cut again where glyphs were put in: a piece
    // of 65 glyphs after one numbered 1 and its own numbered 2.
    let glyph = |syllable| Glyph {
        syllable,
        ..Glyph::default()
    };
    let mut glyphs = vec![glyph(1 << 4 | 4)];
    glyphs.extend(std::iter::repeat_n(glyph(1 << 8 | 2 << 4 | 4), 65));
    cut_syllables(&mut glyphs);
    let numbers: Vec<u32> = glyphs.iter().map(|g| g.syllable).collect();
    assert_eq!(numbers[1..65], [1 << 8 | 3 << 4 | 4; 64]);
    assert_eq!(numbers[65], 1 << 8 | 2 << 4 | 4);
    // Walked 64 glyphs at a time.
    let mut lengths = Vec::new();
    let mut same = vec![glyph(0); 130];
    for_each_syllable(&mut same, |s| lengths.push(s.len()));
    assert_eq!(lengths, [64, 64, 2]);
}
