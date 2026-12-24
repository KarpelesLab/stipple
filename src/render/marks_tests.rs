//! The classes of glyphs a font doesn't class, and marks placed by
//! fallback, on tables built by hand.

use super::*;

fn words(v: &[u16]) -> Vec<u8> {
    v.iter().flat_map(|w| w.to_be_bytes()).collect()
}

/// A `cmap` of one format 4 subtable, a segment for each character.
fn cmap(map: &[(char, u16)]) -> Vec<u8> {
    let mut map: Vec<(u16, u16)> = map.iter().map(|&(c, g)| (c as u16, g)).collect();
    map.sort();
    map.push((0xFFFF, 0));
    let n = map.len() as u16;
    let mut sub = words(&[4, 0, 0, 2 * n, 0, 0, 0]);
    sub.extend(words(&map.iter().map(|m| m.0).collect::<Vec<_>>()));
    sub.extend(words(&[0]));
    sub.extend(words(&map.iter().map(|m| m.0).collect::<Vec<_>>()));
    let deltas: Vec<u16> = map.iter().map(|&(c, g)| g.wrapping_sub(c)).collect();
    sub.extend(words(&deltas));
    sub.extend(words(&vec![0; map.len()]));
    let len = sub.len() as u16;
    sub[2..4].copy_from_slice(&len.to_be_bytes());
    let mut out = words(&[0, 1, 3, 1, 0, 12]);
    out.extend(sub);
    out
}

/// A coverage table of `glyphs`, sorted.
fn coverage(glyphs: &[u16]) -> Vec<u8> {
    words(&[&[1, glyphs.len() as u16][..], glyphs].concat())
}

/// A `GSUB` of `lookups`, each its type and one subtable, under no script.
fn gsub(lookups: &[(u16, Vec<u8>)]) -> Vec<u8> {
    let n = lookups.len() as u16;
    let mut list = words(&[n]);
    let mut tables = Vec::new();
    for (kind, sub) in lookups {
        list.extend(words(&[2 + 2 * n + tables.len() as u16]));
        tables.extend(words(&[*kind, 0, 1, 8]));
        tables.extend(sub);
    }
    list.extend(tables);
    let mut out = words(&[1, 0, 0, 0, 10]);
    out.extend(list);
    out
}

/// Single substitution (format 2): each of `pairs` from its first glyph
/// to its second.
fn single(pairs: &[(u16, u16)]) -> Vec<u8> {
    let n = pairs.len() as u16;
    let mut out = words(&[2, 6 + 2 * n, n]);
    out.extend(words(&pairs.iter().map(|p| p.1).collect::<Vec<_>>()));
    out.extend(coverage(&pairs.iter().map(|p| p.0).collect::<Vec<_>>()));
    out
}

/// Multiple substitution: `from` to `to`.
fn multiple(from: u16, to: &[u16]) -> Vec<u8> {
    let seq = words(&[&[to.len() as u16][..], to].concat());
    let mut out = words(&[1, 8 + seq.len() as u16, 1, 8]);
    out.extend(seq);
    out.extend(coverage(&[from]));
    out
}

/// Ligature substitution: `parts` to `to`.
fn ligature(parts: &[u16], to: u16) -> Vec<u8> {
    let lig = words(&[&[to, parts.len() as u16][..], &parts[1..]].concat());
    let set = [words(&[1, 4]), lig].concat();
    let mut out = words(&[1, 8 + set.len() as u16, 1, 8]);
    out.extend(set);
    out.extend(coverage(&[parts[0]]));
    out
}

/// What a font's characters and substitutions make of its glyphs, as
/// HarfBuzz classes them where `GDEF` doesn't.
#[test]
fn glyphs_are_classed_by_their_characters_and_what_replaces_them() {
    let map = cmap(&[
        ('a', 1),
        ('\u{301}', 2),
        ('\u{34F}', 3), // COMBINING GRAPHEME JOINER: default-ignorable
        ('\u{B4}', 4),  // ACUTE ACCENT and U+0300 share a glyph
        ('\u{300}', 4),
        ('\u{903}', 11), // DEVANAGARI SIGN VISARGA: a spacing mark
    ]);
    let table = gsub(&[
        (1, single(&[(2, 5), (5, 10)])),
        (4, ligature(&[1, 1], 6)),
        (4, ligature(&[1, 2], 7)),
        (4, ligature(&[2, 2], 8)),
        (4, ligature(&[2, 1], 12)),
        (2, multiple(6, &[9])),
    ]);
    let glyphs = classify(&map, Some(&table), 13);
    let classes: Vec<u8> = (0..13).map(|g| glyphs.class(g)).collect();
    assert_eq!(
        classes,
        [
            BASE,     // .notdef
            BASE,     // a
            MARK,     // U+0301
            BASE,     // CGJ
            BASE,     // both an accent and a mark: the accent keeps its room
            MARK,     // U+0301's substitute
            LIGATURE, // a a
            BASE,     // a and its mark
            MARK,     // two marks
            BASE,     // a ligature's part
            MARK,     // reached in two steps
            BASE,     // a spacing mark
            LIGATURE, // a mark then a letter
        ]
    );
    let marks: Vec<(u16, u8)> = glyphs.marks.iter().map(|&(g, m)| (g, m.class)).collect();
    // The glyphs of marks, with the class they're placed by: a mark's
    // substitutes and ligatures of marks, not the shared accent, and not
    // a ligature a nonspacing mark begins.
    assert_eq!(
        marks,
        [(2, 230), (3, 0), (5, 230), (8, 230), (10, 230), (11, 0)]
    );
    assert!(glyphs.marks.iter().all(|(g, m)| m.nonspacing == (*g != 11)));
}

/// The classes go into a `GDEF`, made for a font that has none, or into
/// the font's own, whose other tables stay where its offsets now say.
#[test]
fn the_classes_go_into_a_gdef() {
    let classes = [BASE, BASE, MARK, MARK, LIGATURE, BASE];
    let made = with_glyph_classes(None, &classes).unwrap();
    assert!(has_glyph_classes(&made));
    let got: Vec<u16> = (0..6).map(|g| gdef_class(&made, g)).collect();
    assert_eq!(got, [1, 1, 3, 3, 2, 1]);
    // Version 1.3: an empty class table, a mark attachment class table,
    // and a variation store (32-bit offset), each four bytes.
    let mut own = words(&[1, 3, 18, 0, 0, 22, 0]);
    own.extend(32u32.to_be_bytes());
    own.extend(words(&[2, 0])); // the empty class table, at 18
    own.extend(words(&[2, 1, 5, 6, 1])); // the mark attachment classes, at 22
    own.extend([0xAB, 0xCD, 0xEF, 0x01]); // the variation store, at 32
    assert!(!has_glyph_classes(&own));
    let rewritten = with_glyph_classes(Some(&own), &classes).unwrap();
    assert!(has_glyph_classes(&rewritten));
    let got: Vec<u16> = (0..6).map(|g| gdef_class(&rewritten, g)).collect();
    assert_eq!(got, [1, 1, 3, 3, 2, 1]);
    let at16 = |at: usize| usize::from(u16::from_be_bytes([rewritten[at], rewritten[at + 1]]));
    let at32 = |at: usize| u32::from_be_bytes(rewritten[at..at + 4].try_into().unwrap()) as usize;
    assert_eq!(
        &rewritten[at16(10)..at16(10) + 10],
        &words(&[2, 1, 5, 6, 1])[..]
    );
    assert_eq!(
        &rewritten[at32(14)..at32(14) + 4],
        &[0xAB, 0xCD, 0xEF, 0x01]
    );
    assert_eq!((at16(6), at16(8), at16(12)), (0, 0, 0), "no offset made up");
}

/// A mark is placed by the class that says where it goes: Hebrew's and
/// Arabic's classes say which point it is, and are taken for its place.
#[test]
fn marks_are_placed_by_where_their_class_puts_them() {
    for (c, class) in [
        ('a', 0),
        ('\u{301}', 230), // acute: above
        ('\u{323}', 220), // dot below
        ('\u{361}', 234), // double inverted breve
        ('\u{338}', 1),   // long solidus overlay
        ('\u{5B0}', 220), // SHEVA: below
        ('\u{5C1}', 232), // SHIN DOT: above right
        ('\u{5C2}', 228), // SIN DOT: above left
        ('\u{5B9}', 228), // HOLAM: above left
        ('\u{5BF}', 214), // RAFE: attached above
        ('\u{5BC}', 12),  // DAGESH: HarfBuzz's own class, no place
        ('\u{64E}', 230), // FATHA: above
        ('\u{650}', 220), // KASRA: below
        ('\u{E38}', 222), // Thai SARA U: below right
        ('\u{F72}', 230), // Tibetan SIGN I: above
        ('\u{20DD}', 0),  // enclosing circle: class 0
    ] {
        assert_eq!(placement_class(c), class, "U+{:04X}", c as u32);
    }
}

/// A mark-to-mark lookup keeps the anchors of the marks it stacks on, and
/// loses those of the glyphs that aren't marks.
#[test]
fn marks_stack_on_marks_alone() {
    // MarkMarkPosFormat1: mark 5 on glyphs 2 and 3, one class.
    let mut sub = words(&[1, 12, 18, 1, 26, 38]);
    sub.extend(coverage(&[5]));
    sub.extend(coverage(&[2, 3]));
    sub.extend(words(&[1, 0, 6, 1, 0, 0])); // the mark's anchor
    sub.extend(words(&[2, 6, 12, 1, 10, 20, 1, 30, 40])); // two anchors
    // A `GPOS` of that one lookup (type 6).
    let mut gpos = words(&[1, 0, 0, 0, 10, 1, 4, 6, 0, 1, 8]);
    gpos.extend(&sub);
    let before = gpos.clone();
    mark_to_mark_on_marks_only(&mut gpos, |g| g == 2);
    let array = 22 + 38;
    let anchors = |t: &[u8]| {
        (
            t[array + 2..array + 4].to_vec(),
            t[array + 4..array + 6].to_vec(),
        )
    };
    assert_eq!(
        anchors(&gpos).0,
        anchors(&before).0,
        "glyph 2's anchor stays"
    );
    assert_eq!(anchors(&gpos).1, [0, 0], "glyph 3's is gone");
    assert_eq!(gpos.len(), before.len());
}
