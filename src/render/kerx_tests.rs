//! `kerx` tables built by hand into the two-glyph test font of `cff_tests`
//! (glyph 1 and glyph 2, each 800 units wide of 1000), shaped in font
//! units; and Apple's fonts where this system has them, against the
//! advances Core Text gives them.

use super::*;
use crate::render::Font;
use crate::render::font::cff_tests::ttf_with;

fn words(ws: &[u16]) -> Vec<u8> {
    ws.iter().flat_map(|w| w.to_be_bytes()).collect()
}

fn longs(ls: &[u32]) -> Vec<u8> {
    ls.iter().flat_map(|l| l.to_be_bytes()).collect()
}

/// A `kerx` table (version 2) of `subtables`, each its coverage (with its
/// format), tuple count and body (what follows the 12-byte header).
fn kerx(subtables: &[(u32, u32, Vec<u8>)]) -> Vec<u8> {
    let mut t = words(&[2, 0]);
    t.extend(longs(&[subtables.len() as u32]));
    for (coverage, tuples, body) in subtables {
        t.extend(longs(&[12 + body.len() as u32, *coverage, *tuples]));
        t.extend(body);
    }
    t
}

/// The body of a format 0 subtable: `pairs` (left, right, value).
fn format0(pairs: &[(u16, u16, i16)]) -> Vec<u8> {
    let n = pairs.len() as u32;
    // The search fields, which nothing reads.
    let mut body = longs(&[n, 6, 0, 0]);
    for &(left, right, value) in pairs {
        body.extend(words(&[left, right, value as u16]));
    }
    body
}

/// An AAT lookup table of format 2: one segment per glyph of `values`.
fn segments(values: &[(u16, u16)]) -> Vec<u8> {
    let n = values.len() as u16;
    let mut t = words(&[2, 6, n, 6 * n, 0, 0]);
    for &(glyph, value) in values {
        t.extend(words(&[glyph, glyph, value]));
    }
    t
}

/// The body of a format 2 subtable: each glyph's row (`left`) and column
/// (`right`), and `rows` of values, as the font stores them: a row's
/// class is its offset in bytes into the array, a column's its offset
/// into the row.
fn format2(left: &[(u16, u16)], right: &[(u16, u16)], rows: &[&[i16]]) -> Vec<u8> {
    let width = 2 * rows[0].len() as u16;
    let left: Vec<(u16, u16)> = left.iter().map(|&(g, row)| (g, row * width)).collect();
    let right: Vec<(u16, u16)> = right.iter().map(|&(g, column)| (g, 2 * column)).collect();
    let (left, right) = (segments(&left), segments(&right));
    // Offsets from the subtable's start: its header, then these four.
    let left_at = 12 + 16;
    let right_at = left_at + left.len();
    let array_at = right_at + right.len();
    let mut body = longs(&[
        u32::from(width),
        left_at as u32,
        right_at as u32,
        array_at as u32,
    ]);
    body.extend(left);
    body.extend(right);
    for row in rows {
        body.extend(row.iter().flat_map(|v| v.to_be_bytes()));
    }
    body
}

/// A Microsoft `kern` table, one format 0 horizontal subtable of `pairs`.
fn kern(pairs: &[(u16, u16, i16)]) -> Vec<u8> {
    let n = pairs.len() as u16;
    let mut t = words(&[0, 1, 0, 14 + 6 * n, 0x0001, n, 6, 0, 0]);
    for &(left, right, value) in pairs {
        t.extend(words(&[left, right, value as u16]));
    }
    t
}

/// A `kern` table in Apple's format (version 1.0) of `subtables`, each its
/// coverage, format and body (what follows the 8-byte header).
fn apple_kern(subtables: &[(u8, u8, Vec<u8>)]) -> Vec<u8> {
    let mut t = longs(&[0x0001_0000, subtables.len() as u32]);
    for (coverage, format, body) in subtables {
        t.extend(longs(&[8 + body.len() as u32]));
        t.extend([*coverage, *format, 0, 0]);
        t.extend(body);
    }
    t
}

/// The body of a format 0 subtable of Apple's `kern`: `pairs`, after their
/// count and search fields of 16 bits.
fn apple_format0(pairs: &[(u16, u16, i16)]) -> Vec<u8> {
    let mut body = words(&[pairs.len() as u16, 6, 0, 0]);
    for &(left, right, value) in pairs {
        body.extend(words(&[left, right, value as u16]));
    }
    body
}

/// A `GSUB` or `GPOS` table: the `DFLT` script's default language system
/// with `feature`, its one lookup of one subtable (`kind`, `subtable`).
fn layout(feature: &[u8; 4], kind: u16, subtable: Vec<u8>) -> Vec<u8> {
    // Header, then the script list, feature list and lookup list.
    let scripts = {
        let mut s = words(&[1]);
        s.extend_from_slice(b"DFLT");
        // The script at 8: its default language system at 4, no others; that
        // one with no required feature and feature 0.
        s.extend(words(&[8, 4, 0, 0, 0xFFFF, 1, 0]));
        s
    };
    let features = {
        let mut f = words(&[1]);
        f.extend_from_slice(feature);
        f.extend(words(&[8, 0, 1, 0]));
        f
    };
    let lookups = {
        let mut l = words(&[1, 4, kind, 0, 1, 8]);
        l.extend(subtable);
        l
    };
    let scripts_at = 10;
    let features_at = scripts_at + scripts.len();
    let lookups_at = features_at + features.len();
    let mut t = words(&[
        1,
        0,
        scripts_at as u16,
        features_at as u16,
        lookups_at as u16,
    ]);
    t.extend(scripts);
    t.extend(features);
    t.extend(lookups);
    t
}

/// A `GPOS` pair adjustment (format 1): the advance of `first` changed by
/// `value` before `second`, under `feature`.
fn gpos_pair(feature: &[u8; 4], first: u16, second: u16, value: i16) -> Vec<u8> {
    let mut pair = words(&[1, 0, 0x0004, 0, 1, 0]);
    // The pair set, then the coverage.
    pair[2..4].copy_from_slice(&(12u16 + 6).to_be_bytes());
    pair[10..12].copy_from_slice(&12u16.to_be_bytes());
    pair.extend(words(&[1, second, value as u16]));
    pair.extend(words(&[1, 1, first]));
    layout(feature, 2, pair)
}

/// A `GSUB` that changes nothing: glyph 2 for itself under `ccmp`.
fn gsub() -> Vec<u8> {
    layout(b"ccmp", 1, words(&[1, 6, 0, 1, 1, 2]))
}

/// A `GDEF` table that classes glyph 2 as a mark.
fn gdef() -> Vec<u8> {
    let mut t = words(&[1, 0, 12, 0, 0, 0]);
    t.extend(words(&[2, 1, 2, 2, 3]));
    t
}

/// A font with `kerx` and no other layout table.
const ALONE: Layout = Layout {
    gsub: false,
    gpos: false,
};

fn font(chars: [char; 2], tables: Vec<(&'static [u8; 4], Vec<u8>)>) -> Font {
    // Faces are cached by their size and leading bytes: a name of its own
    // length for each font.
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = format!("Kerx {}", "x".repeat(n));
    Font::from_bytes(ttf_with(&name, chars, tables)).unwrap()
}

/// Each glyph's id and advance, in font units, in the text's order.
fn advances(font: &Font, text: &str) -> Vec<(u16, f32)> {
    font.shaped_in_font_units(text)
        .iter()
        .map(|g| (g.1, g.2))
        .collect()
}

/// Format 0: a pair's value goes to the advance of the first glyph; a
/// pair the table doesn't list isn't kerned.
#[test]
fn pairs_are_kerned() {
    let table = kerx(&[(0, 0, format0(&[(1, 2, -100), (2, 1, 50)]))]);
    let f = font(['X', 'Y'], vec![(b"kerx", table)]);
    assert_eq!(
        advances(&f, "XYXX"),
        [(1, 700.0), (2, 850.0), (1, 800.0), (1, 800.0)]
    );
}

/// Format 2: each glyph's class looked up, the value found at the sum of
/// the two offsets; a glyph the class table leaves out isn't kerned. Two
/// subtables' kerning adds up.
#[test]
fn classes_are_kerned_and_subtables_add_up() {
    let classes = format2(&[(1, 1), (2, 0)], &[(2, 1)], &[&[0, 0], &[0, -120]]);
    let table = kerx(&[(2, 0, classes), (0, 0, format0(&[(1, 2, -10)]))]);
    let f = font(['X', 'Y'], vec![(b"kerx", table)]);
    assert_eq!(
        advances(&f, "XYYX"),
        [(1, 670.0), (2, 800.0), (2, 800.0), (1, 800.0)]
    );
    let parsed = Kerx::parse(
        &kerx(&[(2, 0, format2(&[(1, 1)], &[(2, 1)], &[&[0, 0], &[0, -40]]))]),
        3,
        ALONE,
        None,
    )
    .unwrap();
    assert_eq!(parsed.kerning(1, 2), -40);
    assert_eq!(parsed.kerning(1, 1), 0, "glyph 1 has no column");
    assert_eq!(parsed.kerning(2, 2), 0, "glyph 2 has no row");
}

/// Vertical and variation subtables, a pair subtable marked to run
/// backwards or across the line, and subtables whose offsets lead nowhere
/// aren't read: a table of only those is none, and the font keeps the
/// kerning of its `kern` table.
#[test]
fn subtables_not_read_leave_the_kern_table() {
    let pair = || format0(&[(1, 2, -100)]);
    let table = kerx(&[
        (0x8000_0000, 0, pair()),
        (0x4000_0000, 0, pair()),
        (0x1000_0000, 0, pair()),
        (0x2000_0000, 1, pair()),
        (1, 0, vec![0; 20]),
        (2, 0, vec![0; 20]),
        (4, 0, vec![0; 20]),
        (6, 0, vec![0; 24]),
    ]);
    assert!(Kerx::parse(&table, 3, ALONE, None).is_none());
    let f = font(
        ['X', 'Y'],
        vec![(b"kerx", table), (b"kern", kern(&[(1, 2, -300)]))],
    );
    assert_eq!(advances(&f, "XY"), [(1, 500.0), (2, 800.0)]);
    // A table cut short is none either.
    let whole = kerx(&[(0, 0, pair())]);
    assert!(Kerx::parse(&whole[..whole.len() - 1], 3, ALONE, None).is_none());
}

/// `kerx` is read instead of the `kern` table, as HarfBuzz and Core Text
/// read it: Helvetica Neue's `kern` tables have pairs its `kerx` doesn't.
#[test]
fn kerx_is_read_instead_of_kern() {
    let f = font(
        ['X', 'Y'],
        vec![
            (b"kerx", kerx(&[(0, 0, format0(&[(1, 2, -100)]))])),
            (b"kern", kern(&[(1, 2, -300), (2, 1, -300)])),
        ],
    );
    assert_eq!(advances(&f, "XYX"), [(1, 700.0), (2, 800.0), (1, 800.0)]);
}

/// In a font with `GSUB` and `GPOS`, `GPOS` kerns where it has a `kern`
/// feature, and `kerx` kerns alongside its other features where it hasn't;
/// in a font with `GPOS` but no `GSUB`, `kerx` kerns in its place; and in
/// one with `GSUB` and `morx` too, which is shaped with `morx` and not
/// `GSUB`.
#[test]
fn kerx_and_gpos_as_harfbuzz_picks() {
    let kerx = || (b"kerx", kerx(&[(0, 0, format0(&[(1, 2, -100)]))]));
    let gpos_kern = font(
        ['X', 'Y'],
        vec![
            kerx(),
            (b"GSUB", gsub()),
            (b"GPOS", gpos_pair(b"kern", 1, 2, -200)),
        ],
    );
    assert_eq!(advances(&gpos_kern, "XY"), [(1, 600.0), (2, 800.0)]);
    // `dist` is one of the positioning features applied; its pair (2, 1)
    // still is, with the kerning of `kerx`.
    let gpos_dist = font(
        ['X', 'Y'],
        vec![
            kerx(),
            (b"GSUB", gsub()),
            (b"GPOS", gpos_pair(b"dist", 2, 1, 30)),
        ],
    );
    assert_eq!(
        advances(&gpos_dist, "XYX"),
        [(1, 700.0), (2, 830.0), (1, 800.0)]
    );
    let no_gsub = font(
        ['X', 'Y'],
        vec![kerx(), (b"GPOS", gpos_pair(b"dist", 2, 1, 30))],
    );
    assert_eq!(
        advances(&no_gsub, "XYX"),
        [(1, 700.0), (2, 800.0), (1, 800.0)]
    );
    // A `morx` table of no chains: version 2, unused, a count of 0.
    let morx = (b"morx", words(&[2, 0, 0, 0]));
    let with_morx = font(
        ['X', 'Y'],
        vec![
            kerx(),
            (b"GSUB", gsub()),
            (b"GPOS", gpos_pair(b"kern", 1, 2, -200)),
            morx,
        ],
    );
    assert_eq!(advances(&with_morx, "XY"), [(1, 700.0), (2, 800.0)]);
}

/// Pairs are looked up in the order the glyphs are drawn: in Hebrew, the
/// second letter on the left of the first.
#[test]
fn right_to_left_pairs_are_kerned_as_drawn() {
    let f = font(
        ['א', 'ב'],
        vec![(b"kerx", kerx(&[(0, 0, format0(&[(2, 1, -100)]))]))],
    );
    // In the text's order, positioned for being drawn last to first: the
    // ב, drawn first, takes the kerning.
    assert_eq!(advances(&f, "אב"), [(1, 800.0), (2, 700.0)]);
    assert_eq!(advances(&f, "בא"), [(2, 800.0), (1, 800.0)]);
    assert_eq!(f.measure("אב", 1000.0).width, 1500.0);
}

/// A mark the font's `GDEF` classes is skipped: its base is kerned with
/// the letter after it, which moves while the mark stays on its base. It
/// keeps its advance, as HarfBuzz leaves marks theirs where `kerx` kerns.
#[test]
fn marks_are_skipped() {
    let f = font(
        ['X', '\u{301}'],
        vec![
            (b"GDEF", gdef()),
            (
                b"kerx",
                kerx(&[(0, 0, format0(&[(1, 1, -100), (1, 2, -50)]))]),
            ),
        ],
    );
    let shaped = f.shaped_in_font_units("X\u{301}X");
    let ids: Vec<u16> = shaped.iter().map(|g| g.1).collect();
    assert_eq!(ids, [1, 2, 1]);
    // The kerning goes to the advance before the second X, the mark's.
    assert_eq!(shaped[0].2, 800.0);
    assert_eq!((shaped[1].2, shaped[1].3), (700.0, 0.0));
    assert_eq!(f.measure("X\u{301}X", 1000.0).width, 2300.0);
}

/// A default-ignorable character between two letters is in no pair: the
/// letters either side of it are kerned, as HarfBuzz kerns them, and it
/// is drawn as the font's space with no advance.
#[test]
fn ignorable_characters_are_stepped_over() {
    let f = font(
        ['X', ' '],
        vec![(b"kerx", kerx(&[(0, 0, format0(&[(1, 1, -100)]))]))],
    );
    for c in ['\u{200D}', '\u{200B}', '\u{2060}'] {
        assert_eq!(
            advances(&f, &format!("X{c}X")),
            [(1, 700.0), (2, 0.0), (1, 800.0)],
            "{c:?}"
        );
    }
}

/// Apple's `kern` table (Helvetica, Times) is read as `kerx` is: its
/// format 0 subtables, horizontal and in-stream, not a variation's. It
/// kerns where `GPOS` has no `kern` feature, and a `kerx` table comes
/// first. One in Microsoft's format is left to `oxideav-ttf`.
#[test]
fn apples_kern_table_is_read() {
    let pairs = || apple_format0(&[(1, 2, -100), (2, 1, 50)]);
    let table = apple_kern(&[(0, 0, pairs())]);
    let f = font(['X', 'Y'], vec![(b"kern", table.clone())]);
    assert_eq!(
        advances(&f, "XYXX"),
        [(1, 700.0), (2, 850.0), (1, 800.0), (1, 800.0)]
    );
    // Vertical, cross-stream, variation subtables and other formats, and
    // subtables whose offsets lead nowhere.
    let other = apple_kern(&[
        (0x80, 0, pairs()),
        (0x40, 0, pairs()),
        (0x20, 0, pairs()),
        (0, 2, vec![0; 8]),
        (0, 1, vec![0; 10]),
        (0, 4, vec![0; 10]),
    ]);
    assert!(Kerx::parse_apple_kern(&other, 3, false).is_none());
    assert!(Kerx::parse_apple_kern(&kern(&[(1, 2, -100)]), 3, false).is_none());
    assert!(Kerx::parse_apple_kern(&table[..table.len() - 1], 3, false).is_none());
    // `GPOS` kerning comes first, `kerx` too.
    let gpos = font(
        ['X', 'Y'],
        vec![
            (b"kern", table.clone()),
            (b"GSUB", gsub()),
            (b"GPOS", gpos_pair(b"kern", 1, 2, -200)),
        ],
    );
    assert_eq!(advances(&gpos, "XY"), [(1, 600.0), (2, 800.0)]);
    let with_kerx = font(
        ['X', 'Y'],
        vec![
            (b"kern", table),
            (b"kerx", kerx(&[(0, 0, format0(&[(1, 2, -10)]))])),
        ],
    );
    assert_eq!(advances(&with_kerx, "XY"), [(1, 790.0), (2, 800.0)]);
}

/// Each glyph's id, advance and offsets (y up), in font units, in the
/// text's order.
fn placed(font: &Font, text: &str) -> Vec<(u16, f32, f32, f32)> {
    font.shaped_in_font_units(text)
        .iter()
        .map(|g| (g.1, g.2, g.3, g.4))
        .collect()
}

/// The class lookup of the state machines below (format 2): X class 4, Y
/// class 5.
fn classes() -> Vec<u8> {
    let mut t = words(&[2, 6, 2, 12, 1, 0]);
    t.extend(words(&[1, 1, 4, 2, 2, 5]));
    t
}

/// The body of a format 1 subtable of Apple's `kern` (after its 8-byte
/// header): a state machine that pushes each X and Y, and on a Y kerns
/// what it pushed with `values`, the last pushed first, the last value's
/// low bit set.
fn apple_format1(values: &[i16]) -> Vec<u8> {
    // Its header (with the value table's offset), the classes (a trimmed
    // array of bytes), two rows of six classes and three entries.
    let (class_at, states_at) = (10u16, 16u16);
    let entries_at = states_at + 12;
    let values_at = entries_at + 12;
    let mut b = words(&[6, class_at, states_at, entries_at, values_at]);
    b.extend(words(&[1, 2]));
    b.extend([4, 5]);
    for _ in 0..2 {
        b.extend([0, 0, 0, 0, 1, 2]);
    }
    b.extend(words(&[
        states_at,
        0,
        states_at,
        0x8000,
        states_at,
        0x8000 | values_at,
    ]));
    b.extend(values.iter().flat_map(|v| v.to_be_bytes()));
    b
}

/// The body of a `kerx` format 1 subtable (after its 12-byte header): the
/// same machine, its values a list that 0xFFFF ends.
fn kerx_format1(values: &[i16]) -> Vec<u8> {
    let class_at = 20u32;
    let states_at = class_at + classes().len() as u32;
    let entries_at = states_at + 24;
    let actions_at = entries_at + 18;
    let mut b = longs(&[6, class_at, states_at, entries_at, actions_at]);
    b.extend(classes());
    for _ in 0..2 {
        b.extend(words(&[0, 0, 0, 0, 1, 2]));
    }
    b.extend(words(&[0, 0, 0xFFFF, 0, 0x8000, 0xFFFF, 0, 0x8000, 0]));
    b.extend(values.iter().flat_map(|v| v.to_be_bytes()));
    b.extend(words(&[0xFFFF]));
    b
}

/// Apple's `kern` format 1: a pushed glyph kerned moves with the glyphs
/// after it, on the advance before it (the first glyph by its own offset);
/// across the line, each shift is carried on to the glyphs after it until
/// a value of 0x8000 puts one back on the baseline.
#[test]
fn apples_state_machine_kerns_what_it_pushed() {
    let along = apple_kern(&[(0, 1, apple_format1(&[-100, 1]))]);
    let f = font(['X', 'Y'], vec![(b"kern", along)]);
    assert_eq!(advances(&f, "XY"), [(1, 700.0), (2, 800.0)]);
    assert_eq!(advances(&f, "XYY"), [(1, 700.0), (2, 700.0), (2, 800.0)]);
    assert_eq!(
        placed(&f, "YX"),
        [(2, 700.0, -100.0, 0.0), (1, 800.0, 0.0, 0.0)]
    );
    let across = apple_kern(&[(0x40, 1, apple_format1(&[200, 1]))]);
    let f = font(['X', 'Y'], vec![(b"kern", across.clone())]);
    let ys = |f: &Font, text| -> Vec<f32> { placed(f, text).iter().map(|g| g.3).collect() };
    assert_eq!(ys(&f, "XYXYX"), [0.0, 200.0, 200.0, 400.0, 400.0]);
    assert_eq!(advances(&f, "XY"), [(1, 800.0), (2, 800.0)]);
    // A second subtable puts each Y back on the baseline.
    let reset = apple_format1(&[(0x8000u16 | 1) as i16]);
    let both = apple_kern(&[(0x40, 1, apple_format1(&[200, 1])), (0x40, 1, reset)]);
    let f = font(['X', 'Y'], vec![(b"kern", both)]);
    assert_eq!(ys(&f, "XYXYX"), [0.0, 0.0, 0.0, 0.0, 0.0]);
    // Alongside `GPOS`, the state machine isn't read.
    let gpos = font(
        ['X', 'Y'],
        vec![
            (b"kern", apple_kern(&[(0, 1, apple_format1(&[-100, 1]))])),
            (b"GSUB", gsub()),
            (b"GPOS", gpos_pair(b"dist", 2, 1, 30)),
        ],
    );
    assert_eq!(advances(&gpos, "XY"), [(1, 800.0), (2, 800.0)]);
}

/// `kerx` format 1: the glyphs pushed are walked back through for each list
/// of values, which 0xFFFF ends.
#[test]
fn kerx_state_machine_kerns_what_it_pushed() {
    let table = kerx(&[(1, 0, kerx_format1(&[-100]))]);
    let f = font(['X', 'Y'], vec![(b"kerx", table)]);
    assert_eq!(advances(&f, "XY"), [(1, 700.0), (2, 800.0)]);
    assert_eq!(advances(&f, "XYY"), [(1, 700.0), (2, 700.0), (2, 800.0)]);
    // Two values: the Y, then the X before it.
    let table = kerx(&[(1, 0, kerx_format1(&[-100, -50]))]);
    let f = font(['X', 'Y'], vec![(b"kerx", table)]);
    assert_eq!(
        placed(&f, "XY"),
        [(1, 650.0, -50.0, 0.0), (2, 800.0, 0.0, 0.0)]
    );
}

/// `kerx` format 4: an X is marked, and a Y after it attached to it where
/// their anchor points (from `ankr`) meet; neither loses its advance.
#[test]
fn anchors_attach_a_glyph_to_the_marked_one() {
    // The machine: X marks (entry 1), Y takes action 0 (entry 2).
    let class_at = 20u32;
    let states_at = class_at + classes().len() as u32;
    let entries_at = states_at + 24;
    let data_at = entries_at + 18;
    let mut body = longs(&[6, class_at, states_at, entries_at, 1 << 30 | data_at]);
    body.extend(classes());
    for _ in 0..2 {
        body.extend(words(&[0, 0, 0, 0, 1, 2]));
    }
    body.extend(words(&[0, 0, 0xFFFF, 0, 0x8000, 0xFFFF, 0, 0, 0]));
    // Action 0: the marked glyph's anchor 0 meets the current one's 1.
    body.extend(words(&[0, 1]));
    // `ankr`: X's anchors at 0 of its data, Y's at 8.
    let mut ankr = words(&[0, 0]);
    let lookup = segments(&[(1, 0), (2, 8)]);
    ankr.extend(longs(&[12, 12 + lookup.len() as u32]));
    ankr.extend(lookup);
    ankr.extend(longs(&[1]));
    ankr.extend(words(&[300, 600]));
    ankr.extend(longs(&[2]));
    ankr.extend(words(&[0, 0, 100, 50]));
    let f = font(
        ['X', 'Y'],
        vec![(b"kerx", kerx(&[(4, 0, body)])), (b"ankr", ankr)],
    );
    // Y's anchor 1 (100, 50) on X's anchor 0 (300, 600): Y's origin at
    // (200, 550) from X's, which is 800 before Y's pen.
    assert_eq!(
        placed(&f, "XY"),
        [(1, 800.0, 0.0, 0.0), (2, 800.0, -600.0, 550.0)]
    );
    assert_eq!(
        placed(&f, "YX"),
        [(2, 800.0, 0.0, 0.0), (1, 800.0, 0.0, 0.0)]
    );
}

/// Apple's `kern` format 2 (each glyph's row and column in a 16-bit trimmed
/// array, adding up to the value's offset from the subtable's start) and
/// format 3 (classes by glyph, the value by an index for each pair of
/// classes); `kerx` format 6 (row and column indices from lookup tables).
#[test]
fn class_formats_are_kerned() {
    // Format 2: rows 0 and 1, X in row 1, Y in row 0; X in column 0, Y in
    // column 1. The array starts at 32.
    let mut f2 = words(&[4, 16, 24, 32]);
    f2.extend(words(&[1, 2, 32 + 4, 32]));
    f2.extend(words(&[1, 2, 0, 2]));
    f2.extend(words(&[0, 0, 0, (-120i16) as u16]));
    // Format 3: three glyphs, two values, two classes each side.
    let mut f3 = words(&[3]);
    f3.extend([2, 2, 2, 0]);
    f3.extend(words(&[0, (-150i16) as u16]));
    f3.extend([0, 1, 0, 0, 0, 1, 0, 0, 0, 1]);
    for (format, body, kerning) in [(2, f2, 680.0), (3, f3, 650.0)] {
        let f = font(
            ['X', 'Y'],
            vec![(b"kern", apple_kern(&[(0, format, body)]))],
        );
        assert_eq!(
            advances(&f, "XYX"),
            [(1, kerning), (2, 800.0), (1, 800.0)],
            "format {format}"
        );
    }
    // `kerx` format 6, short values: X's row index 2, Y's 0 (two columns
    // each); X's column 0, Y's 1.
    let rows = segments(&[(1, 2), (2, 0)]);
    let columns = segments(&[(1, 0), (2, 1)]);
    let rows_at = 12 + 24;
    let columns_at = rows_at + rows.len() as u32;
    let array_at = columns_at + columns.len() as u32;
    let mut f6 = longs(&[0]);
    f6.extend(words(&[2, 2]));
    f6.extend(longs(&[rows_at, columns_at, array_at, 0]));
    f6.extend(rows);
    f6.extend(columns);
    f6.extend(words(&[0, 0, 0, (-80i16) as u16]));
    let f = font(['X', 'Y'], vec![(b"kerx", kerx(&[(6, 0, f6)]))]);
    assert_eq!(advances(&f, "XYX"), [(1, 720.0), (2, 800.0), (1, 800.0)]);
}

/// A face of a font collection on this system, if it is installed.
fn system_face(path: &str, face: u32) -> Option<Font> {
    let bytes = std::fs::read(path).ok()?;
    let be32 = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let be16 = |at: usize| Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
    if bytes.get(0..4)? != b"ttcf" {
        return (face == 0)
            .then(|| Font::from_bytes(bytes.clone()).ok())
            .flatten();
    }
    if face >= be32(8)? {
        return None;
    }
    // The face's table directory, then each of its tables, copied.
    let start = be32(12 + 4 * face as usize)? as usize;
    let tables = be16(start + 4)? as usize;
    let directory = 12 + 16 * tables;
    let mut out = bytes.get(start..start + 12)?.to_vec();
    let mut data = Vec::new();
    for t in 0..tables {
        let record = start + 12 + 16 * t;
        let (offset, len) = (be32(record + 8)? as usize, be32(record + 12)? as usize);
        out.extend_from_slice(bytes.get(record..record + 8)?);
        out.extend_from_slice(&((directory + data.len()) as u32).to_be_bytes());
        out.extend_from_slice(&(len as u32).to_be_bytes());
        data.extend_from_slice(bytes.get(offset..offset + len)?);
        data.resize(data.len().next_multiple_of(4), 0);
    }
    out.extend(data);
    Font::from_bytes(out).ok()
}

/// Helvetica Neue and Helvetica Light (`morx` and `kerx`, no `GPOS`), and
/// Helvetica and Times (`morx` and Apple's `kern`), are kerned as Core Text
/// kerns them: each glyph's advance as `CTRunGetAdvances` gives it at the
/// font's units per em (macOS 26). Skipped where the fonts aren't
/// installed.
#[test]
fn apple_fonts_are_kerned_as_core_text_kerns_them() {
    let cases: &[(&str, u32, &str, &[f32])] = &[
        // Helvetica Neue Bold, AVATAR and To.
        (
            "/System/Library/Fonts/HelveticaNeue.ttc",
            1,
            "AVATAR",
            &[639.0, 584.0, 593.0, 519.0, 685.0, 722.0],
        ),
        (
            "/System/Library/Fonts/HelveticaNeue.ttc",
            1,
            "To",
            &[500.0, 611.0],
        ),
        // Helvetica Neue Light: its `kern` table kerns `.?`, its `kerx`
        // doesn't.
        (
            "/System/Library/Fonts/HelveticaNeue.ttc",
            7,
            ".?",
            &[278.0, 537.0],
        ),
        // Helvetica Light, whose kerning is in `kerx` alone.
        (
            "/System/Library/Fonts/Helvetica.ttc",
            4,
            "AVATAR",
            &[593.0, 537.0, 575.0, 464.0, 667.0, 667.0],
        ),
        (
            "/System/Library/Fonts/Helvetica.ttc",
            4,
            "To",
            &[445.0, 556.0],
        ),
        // Helvetica and Times Roman, whose kerning is in Apple's `kern`.
        (
            "/System/Library/Fonts/Helvetica.ttc",
            0,
            "AVATAR",
            &[1215.0, 1215.0, 1215.0, 1100.0, 1366.0, 1479.0],
        ),
        (
            "/System/Library/Fonts/Helvetica.ttc",
            0,
            "To",
            &[1024.0, 1139.0],
        ),
        (
            "/System/Library/Fonts/Times.ttc",
            0,
            "AVATAR",
            &[1215.0, 1215.0, 1252.0, 1088.0, 1479.0, 1366.0],
        ),
        (
            "/System/Library/Fonts/Times.ttc",
            0,
            "To",
            &[1108.0, 1024.0],
        ),
    ];
    for &(path, face, text, expected) in cases {
        let Some(font) = system_face(path, face) else {
            eprintln!("skipping: no face {face} of {path}");
            continue;
        };
        let got: Vec<f32> = advances(&font, text).iter().map(|g| g.1).collect();
        assert_eq!(got, expected, "{path} face {face}: {text}");
    }
}

/// Apple's fonts shaped with `morx` and kerned with `kerx` or Apple's
/// `kern`, as Core Text shapes them (macOS 26): each glyph's id and advance
/// in the text's order, at the font's units per em. Geeza Pro's letters
/// join through its `morx` and its `kern` state machine kerns them; Kannada
/// MN, which has `GSUB` too, puts in a glyph with its insertion subtable;
/// Raanana forms a lamed with its holam; Thonburi draws น้ำ as one glyph;
/// Apple Chancery's classes are in a `kern` table of format 2. Skipped
/// where the fonts aren't installed.
#[test]
fn apple_fonts_are_shaped_as_core_text_shapes_them() {
    /// A font file, its face, a text and each glyph's id and advance.
    type Case = (&'static str, u32, &'static str, &'static [(u16, f32)]);
    let cases: &[Case] = &[
        (
            "/System/Library/Fonts/GeezaPro.ttc",
            0,
            "مرحبا",
            &[
                (345, 971.0),
                (273, 902.0),
                (261, 1157.0),
                (244, 656.0),
                (241, 647.0),
            ],
        ),
        (
            "/System/Library/Fonts/Supplemental/Kannada MN.ttc",
            0,
            "ಕೊ",
            &[(359, 1030.0), (561, 0.0), (176, 1375.0)],
        ),
        (
            "/System/Library/Fonts/Supplemental/Raanana.ttc",
            0,
            "אֱלֹהִים",
            &[
                (127, 1126.0),
                (122, 0.0),
                (104, 856.0),
                (131, 1069.0),
                (114, 0.0),
                (136, 588.0),
                (140, 1178.0),
            ],
        ),
        (
            "/System/Library/Fonts/Supplemental/Thonburi.ttc",
            0,
            "น้ำ",
            &[(1092, 2914.0)],
        ),
        (
            "/System/Library/Fonts/Supplemental/Apple Chancery.ttf",
            0,
            "AVA ro",
            &[
                (36, 1394.0),
                (57, 1444.0),
                (36, 1469.0),
                (3, 569.0),
                (85, 823.0),
                (82, 878.0),
            ],
        ),
    ];
    for &(path, face, text, expected) in cases {
        let Some(font) = system_face(path, face) else {
            eprintln!("skipping: no face {face} of {path}");
            continue;
        };
        assert_eq!(
            advances(&font, text),
            expected,
            "{path} face {face}: {text}"
        );
    }
}
