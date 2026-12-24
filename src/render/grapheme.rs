//! Grapheme clusters: what a reader takes for one character, and so what the
//! caret steps over, a selection ends at, Delete removes and an ellipsis
//! cuts at (UAX #29's extended grapheme clusters).
//!
//! A letter with its combining marks (a spacing vowel sign too, and the AM
//! of Thai and Lao), a Hangul syllable written as jamo, a conjunct of the
//! scripts whose virama stacks consonants (Devanagari, Bengali, Gujarati,
//! Oriya, Telugu and Malayalam; Myanmar, Khmer, Balinese, Javanese and the
//! others Unicode 17 lists), a prepended mark with the letter it precedes,
//! `\r\n`, and every emoji sequence: a pictograph with its selector, skin
//! tone and tag characters, pictographs joined by zero-width joiners (a
//! family, a profession, the rainbow flag), a pair of regional indicators
//! (a flag), a keycap.
//!
//! The clusters are the `intl` crate's (`intl::unicode::segment::graphemes`),
//! found from Unicode's own tables (`GraphemeBreakProperty.txt`, the emoji
//! data, the Indic conjunct property), the ones line breaking links in
//! already. They are the standard's, with nothing taken out or added: its
//! test file's cases are among the tests below. What this module adds is
//! the way in from a byte offset (the boundary before, after, at or around
//! one, found from the nearest place a cluster surely starts and not from
//! the start of the text), and plain ASCII answered without the tables.
//!
//! One thing here is a convention of editing and not the standard's:
//! [`backspace_start`]. Backspace takes an emoji sequence whole and, from
//! any other cluster, its last character alone.

use super::emoji_seq::{is_pictographic, is_regional_indicator};
use intl::unicode::segment::graphemes;

/// The end of the cluster starting at byte `start` of `text` (a cluster
/// boundary); `text.len()` at the end.
fn cluster_end(text: &str, start: usize) -> usize {
    let rest = &text[start..];
    // Most text: an ASCII character followed by another is a cluster
    // (all but `\r\n`), with no table to read.
    if let [a, b, ..] = rest.as_bytes()
        && *a < 0x80
        && *b < 0x80
        && *a != b'\r'
    {
        return start + 1;
    }
    start + graphemes(rest).next().map_or(0, str::len)
}

/// Whether `intl` ends a cluster between `a` and `b`, taken as a text of
/// their own.
fn parts(a: char, b: char) -> bool {
    let mut pair = [0u8; 8];
    let first = a.encode_utf8(&mut pair).len();
    let len = first + b.encode_utf8(&mut pair[first..]).len();
    std::str::from_utf8(&pair[..len])
        .is_ok_and(|pair| graphemes(pair).next().is_some_and(|c| c.len() == first))
}

/// Whether a cluster surely ends between `a` and `b`, two characters that
/// follow each other, whatever comes before them.
///
/// What comes before `a` matters to three of the standard's rules: two
/// regional indicators pair up from the start of their run, a joiner joins
/// two pictographs only after a pictograph, and a virama links two
/// consonants only after a consonant. In each of them the character before
/// the boundary is a regional indicator or one that goes with what is
/// before it (a mark, a joiner, a virama). When `a` is neither, the two
/// characters decide by themselves.
fn surely_ends(a: char, b: char) -> bool {
    !is_regional_indicator(a) && parts('x', a) && parts(a, b)
}

/// A byte index at or before `i` where a cluster surely starts whatever
/// comes before: the start of the text or of a line, between two ASCII
/// characters (other than `\r\n`), or between any two characters that
/// [`surely_ends`] says so of (two ideographs, two letters, two emoji).
/// Segmenting from there finds the boundaries around `i` without reading
/// the whole text: in a long line of Japanese, the characters next to `i`.
fn safe_start(text: &str, i: usize) -> usize {
    let bytes = text.as_bytes();
    let mut s = i.min(bytes.len());
    while s > 0 {
        if bytes[s - 1] == b'\n' {
            break;
        }
        if s < bytes.len() {
            if bytes[s] < 0x80 && bytes[s - 1] < 0x80 {
                if !(bytes[s - 1] == b'\r' && bytes[s] == b'\n') {
                    break;
                }
            } else if text.is_char_boundary(s)
                && let (Some(a), Some(b)) =
                    (text[..s].chars().next_back(), text[s..].chars().next())
                && surely_ends(a, b)
            {
                break;
            }
        }
        s -= 1;
    }
    s
}

/// The cluster boundaries nearest byte `i`: the last one before it (0 at
/// the start), and the first one at or after it.
fn around(text: &str, i: usize) -> (usize, usize) {
    let i = i.min(text.len());
    let mut at = safe_start(text, i.saturating_sub(1));
    let mut before = at;
    loop {
        if at >= i {
            return (before.min(at), at);
        }
        before = at;
        at = cluster_end(text, at);
    }
}

/// Every cluster boundary of `text`, from 0 to its length.
pub(crate) fn boundaries(text: &str) -> Vec<usize> {
    if text.is_ascii() && !text.contains('\r') {
        return (0..=text.len()).collect();
    }
    let mut out = Vec::with_capacity(text.len() / 2 + 1);
    let mut at = 0;
    out.push(0);
    while at < text.len() {
        at = cluster_end(text, at);
        out.push(at);
    }
    out
}

/// Whether byte `i` of `text` is a cluster boundary (its start and its end
/// are).
pub(crate) fn is_boundary(text: &str, i: usize) -> bool {
    i == 0 || i == text.len() || (i < text.len() && around(text, i).1 == i)
}

/// The cluster boundary strictly before byte `i`; 0 at the start.
pub(crate) fn prev_boundary(text: &str, i: usize) -> usize {
    around(text, i).0
}

/// The cluster boundary strictly after byte `i`; the text's length at the
/// end.
pub(crate) fn next_boundary(text: &str, i: usize) -> usize {
    let i = i.min(text.len());
    if i == text.len() {
        return i;
    }
    let (_, at) = around(text, i);
    if at > i { at } else { cluster_end(text, at) }
}

/// The cluster boundary at or before byte `i`.
pub(crate) fn floor_boundary(text: &str, i: usize) -> usize {
    let i = i.min(text.len());
    let (before, at) = around(text, i);
    if at == i { i } else { before }
}

/// The cluster boundary at or after byte `i`.
pub(crate) fn ceil_boundary(text: &str, i: usize) -> usize {
    let i = i.min(text.len());
    if is_boundary(text, i) {
        i
    } else {
        next_boundary(text, i)
    }
}

/// Every cluster boundary of `text` as an offset in code points (what
/// AT-SPI and the UIA bridge count in), from 0 to its length in them.
pub(crate) fn char_boundaries(text: &str) -> Vec<usize> {
    let bytes = boundaries(text);
    if bytes.len() == text.len() + 1 {
        // A byte each: the offsets are the same.
        return bytes;
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut edges = bytes.into_iter().peekable();
    let mut chars = 0;
    for (i, _) in text.char_indices() {
        if edges.next_if_eq(&i).is_some() {
            out.push(chars);
        }
        chars += 1;
    }
    out.push(chars);
    out
}

/// How many clusters `text` has: what a reader counts as its characters.
pub(crate) fn count(text: &str) -> usize {
    if text.is_ascii() && !text.contains('\r') {
        return text.len();
    }
    let (mut n, mut at) = (0, 0);
    while at < text.len() {
        at = cluster_end(text, at);
        n += 1;
    }
    n
}

/// Where Backspace at byte `i` deletes from. An emoji sequence (and
/// `\r\n`) goes whole, since its parts mean nothing to the reader; from
/// any other cluster only the last character goes, so the accent or the
/// vowel sign just typed can be retyped without its letter.
pub(crate) fn backspace_start(text: &str, i: usize) -> usize {
    let i = floor_char(text, i);
    let start = prev_boundary(text, i);
    let cluster = &text[start..i];
    let whole = cluster == "\r\n"
        || cluster
            .chars()
            .any(|c| is_pictographic(c) || is_regional_indicator(c) || c == '\u{20E3}');
    if whole {
        start
    } else {
        cluster
            .char_indices()
            .next_back()
            .map_or(start, |(k, _)| start + k)
    }
}

/// `i` moved back to a character boundary of `text`.
fn floor_char(text: &str, i: usize) -> usize {
    let mut i = i.min(text.len());
    while !text.is_char_boundary(i) {
        i -= 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clusters(s: &str) -> Vec<&str> {
        boundaries(s).windows(2).map(|w| &s[w[0]..w[1]]).collect()
    }

    const FAMILY: &str = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";
    const TECHNOLOGIST: &str = "\u{1F469}\u{1F3FD}\u{200D}\u{1F4BB}";
    const RAINBOW: &str = "\u{1F3F3}\u{FE0F}\u{200D}\u{1F308}";
    const ENGLAND: &str = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}";
    const COUPLE: &str = "\u{1F469}\u{200D}\u{2764}\u{FE0F}\u{200D}\u{1F468}";

    #[test]
    fn each_emoji_sequence_is_one_cluster() {
        for seq in [
            "\u{1F600}",
            "\u{1F44D}\u{1F3FD}",
            "\u{1F1EF}\u{1F1F5}",
            "1\u{FE0F}\u{20E3}",
            "#\u{20E3}",
            FAMILY,
            TECHNOLOGIST,
            RAINBOW,
            ENGLAND,
            COUPLE,
            "\u{2764}\u{FE0F}",
            "\u{2764}\u{FE0E}",
            "\u{1F9D1}\u{1F3FB}\u{200D}\u{1F91D}\u{200D}\u{1F9D1}\u{1F3FF}",
            "\u{A9}\u{FE0F}",
        ] {
            let text = format!("a{seq}b");
            assert_eq!(clusters(&text), ["a", seq, "b"], "{seq:?}");
            // And next to itself.
            let twice = format!("{seq}{seq}");
            assert_eq!(clusters(&twice), [seq, seq], "{seq:?} twice");
        }
    }

    #[test]
    fn flags_pair_from_the_start_of_their_run() {
        // Four indicators: two flags. Five: two flags and a letter.
        let (j, p, u, s) = ("\u{1F1EF}", "\u{1F1F5}", "\u{1F1FA}", "\u{1F1F8}");
        let four = format!("{j}{p}{u}{s}");
        assert_eq!(clusters(&four), [format!("{j}{p}"), format!("{u}{s}")]);
        let five = format!("x{j}{p}{u}{s}{j}y");
        let (jp, us) = (format!("{j}{p}"), format!("{u}{s}"));
        assert_eq!(clusters(&five), ["x", jp.as_str(), us.as_str(), j, "y"]);
        // Stepping back from the end lands between the flags, not inside
        // one, however many there are.
        let many = format!("{j}{p}").repeat(5);
        assert_eq!(prev_boundary(&many, many.len()), many.len() - 8);
        assert_eq!(prev_boundary(&many, many.len() - 8), many.len() - 16);
        assert!(!is_boundary(&many, 4));
        assert!(is_boundary(&many, 8));
    }

    #[test]
    fn a_joiner_only_joins_pictographs() {
        // A ZWJ after a letter stays with it, but what follows is its own.
        assert_eq!(clusters("a\u{200D}b"), ["a\u{200D}", "b"]);
        assert_eq!(clusters("a\u{200D}\u{1F600}"), ["a\u{200D}", "\u{1F600}"]);
        // Two emoji side by side are two.
        assert_eq!(clusters("\u{1F600}\u{1F601}"), ["\u{1F600}", "\u{1F601}"]);
        // A trailing joiner stays with the emoji before it.
        assert_eq!(clusters("\u{1F468}\u{200D}"), ["\u{1F468}\u{200D}"]);
    }

    #[test]
    fn marks_jamo_conjuncts_and_line_ends() {
        // e + combining acute; a + two marks.
        assert_eq!(
            clusters("e\u{301}a\u{308}\u{304}z"),
            ["e\u{301}", "a\u{308}\u{304}", "z"]
        );
        // Hangul: jamo L V T is one syllable; a precomposed LV takes a T.
        assert_eq!(
            clusters("\u{1112}\u{1161}\u{11AB}\u{AC00}\u{11A8}\u{AC01}"),
            ["\u{1112}\u{1161}\u{11AB}", "\u{AC00}\u{11A8}", "\u{AC01}"]
        );
        // Devanagari: ka + virama + ssa is one conjunct; ka + vowel sign.
        assert_eq!(
            clusters("\u{0915}\u{094D}\u{0937}\u{0915}\u{093F}"),
            ["\u{0915}\u{094D}\u{0937}", "\u{0915}\u{093F}"]
        );
        // Thai: a consonant with its vowel and tone marks.
        assert_eq!(
            clusters("\u{0E01}\u{0E34}\u{0E48}\u{0E01}"),
            ["\u{0E01}\u{0E34}\u{0E48}", "\u{0E01}"]
        );
        // \r\n is one; \n\r is two; a mark after a line end is alone.
        assert_eq!(
            clusters("a\r\nb\n\r\u{301}"),
            ["a", "\r\n", "b", "\n", "\r", "\u{301}"]
        );
        assert_eq!(clusters(""), Vec::<&str>::new());
        assert_eq!(clusters("abc"), ["a", "b", "c"]);
    }

    #[test]
    fn stepping_agrees_with_the_whole_scan() {
        let text = format!(
            "ab{FAMILY} e\u{301}\u{1F1EF}\u{1F1F5}\u{1F1FA}\r\n{ENGLAND}\u{3042}1\u{FE0F}\u{20E3}{COUPLE}x"
        );
        let all = boundaries(&text);
        for i in 0..=text.len() {
            let on = all.contains(&i);
            assert_eq!(is_boundary(&text, i), on, "is_boundary({i})");
            let prev = all.iter().rev().find(|&&b| b < i).copied().unwrap_or(0);
            let next = all.iter().find(|&&b| b > i).copied().unwrap_or(text.len());
            let floor = all.iter().rev().find(|&&b| b <= i).copied().unwrap_or(0);
            assert_eq!(prev_boundary(&text, i), prev, "prev_boundary({i})");
            assert_eq!(next_boundary(&text, i), next, "next_boundary({i})");
            assert_eq!(floor_boundary(&text, i), floor, "floor_boundary({i})");
        }
        // The same line after others, with no ASCII to start from.
        let lines = format!("\u{3042}\n{FAMILY}{FAMILY}\u{3042}");
        let start = "\u{3042}\n".len();
        assert_eq!(prev_boundary(&lines, lines.len() - 3), start + FAMILY.len());
        assert_eq!(prev_boundary(&lines, start + FAMILY.len()), start);
        assert_eq!(next_boundary(&lines, start + 4), start + FAMILY.len());
        // Past the end is the end.
        assert_eq!(next_boundary(&text, text.len() + 9), text.len());
        assert_eq!(prev_boundary("", 0), 0);
    }

    #[test]
    fn backspace_takes_an_emoji_whole_and_a_mark_alone() {
        for seq in [
            FAMILY,
            TECHNOLOGIST,
            RAINBOW,
            ENGLAND,
            "\u{1F1EF}\u{1F1F5}",
            "1\u{FE0F}\u{20E3}",
        ] {
            let text = format!("ab{seq}");
            assert_eq!(backspace_start(&text, text.len()), 2, "{seq:?}");
        }
        // The accent goes, the letter stays; so does a conjunct's first half.
        assert_eq!(backspace_start("xe\u{301}", 4), 2);
        assert_eq!(backspace_start("\u{0915}\u{094D}\u{0937}", 9), 6);
        assert_eq!(backspace_start("a\r\n", 3), 1);
        assert_eq!(backspace_start("ab", 2), 1);
        assert_eq!(backspace_start("ab", 0), 0);
        // In the middle of a character: from the character's start.
        assert_eq!(backspace_start("a\u{3042}", 2), 0);
    }

    /// Every way in from a byte offset agrees with `all`, `text`'s
    /// boundaries.
    fn stepping_agrees(text: &str, all: &[usize]) {
        assert_eq!(count(text), all.len().saturating_sub(1), "{text:?}");
        for i in 0..=text.len() {
            let on = all.contains(&i);
            let prev = all.iter().rev().find(|&&b| b < i).copied().unwrap_or(0);
            let next = all.iter().find(|&&b| b > i).copied().unwrap_or(text.len());
            let floor = all.iter().rev().find(|&&b| b <= i).copied().unwrap_or(0);
            let ceil = all.iter().find(|&&b| b >= i).copied().unwrap_or(text.len());
            assert_eq!(is_boundary(text, i), on, "is_boundary({text:?}, {i})");
            assert_eq!(prev_boundary(text, i), prev, "prev({text:?}, {i})");
            assert_eq!(next_boundary(text, i), next, "next({text:?}, {i})");
            assert_eq!(floor_boundary(text, i), floor, "floor({text:?}, {i})");
            assert_eq!(ceil_boundary(text, i), ceil, "ceil({text:?}, {i})");
        }
    }

    /// A case in the notation of Unicode's `GraphemeBreakTest.txt`: code
    /// points in hexadecimal, `÷` where a cluster ends and `×` where none
    /// does. The text and its boundaries.
    fn case(line: &str) -> (String, Vec<usize>) {
        let mut text = String::new();
        let mut edges = Vec::new();
        for token in line.split_whitespace() {
            match token {
                "÷" => edges.push(text.len()),
                "×" => {}
                hex => text.push(char::from_u32(u32::from_str_radix(hex, 16).unwrap()).unwrap()),
            }
        }
        (text, edges)
    }

    #[test]
    fn the_standards_own_cases() {
        // The cases Unicode 17's GraphemeBreakTest.txt ends with (the ones
        // written by hand, after those it generates from the property
        // table): line ends, marks, joiners, jamo, flags, skin tones,
        // emoji joined and not, and the conjuncts of Devanagari, Gujarati,
        // Myanmar, Balinese and Khmer.
        for line in [
            "÷ 000D × 000A ÷ 0061 ÷ 000A ÷ 0308 ÷",
            "÷ 0061 × 0308 ÷",
            "÷ 0020 × 200D ÷ 0646 ÷",
            "÷ 0646 × 200D ÷ 0020 ÷",
            "÷ 1100 × 1100 ÷",
            "÷ AC00 × 11A8 ÷ 1100 ÷",
            "÷ AC01 × 11A8 ÷ 1100 ÷",
            "÷ 1F1E6 × 1F1E7 ÷ 1F1E8 ÷ 0062 ÷",
            "÷ 0061 ÷ 1F1E6 × 1F1E7 ÷ 1F1E8 ÷ 0062 ÷",
            "÷ 0061 ÷ 1F1E6 × 1F1E7 × 200D ÷ 1F1E8 ÷ 0062 ÷",
            "÷ 0061 ÷ 1F1E6 × 200D ÷ 1F1E7 × 1F1E8 ÷ 0062 ÷",
            "÷ 0061 ÷ 1F1E6 × 1F1E7 ÷ 1F1E8 × 1F1E9 ÷ 0062 ÷",
            "÷ 0061 × 200D ÷",
            "÷ 0061 × 0308 ÷ 0062 ÷",
            "÷ 0061 × 0903 ÷ 0062 ÷",
            "÷ 0061 ÷ 0600 × 0062 ÷",
            "÷ 1F476 × 1F3FF ÷ 1F476 ÷",
            "÷ 0061 × 1F3FF ÷ 1F476 ÷",
            "÷ 0061 × 1F3FF ÷ 1F476 × 200D × 1F6D1 ÷",
            "÷ 1F476 × 1F3FF × 0308 × 200D × 1F476 × 1F3FF ÷",
            "÷ 1F6D1 × 200D × 1F6D1 ÷",
            "÷ 0061 × 200D ÷ 1F6D1 ÷",
            "÷ 2701 × 200D ÷ 2701 ÷",
            "÷ 0061 × 200D ÷ 2701 ÷",
            "÷ 0915 ÷ 0924 ÷",
            "÷ 0915 × 094D × 0924 ÷",
            "÷ 0915 × 094D × 094D × 0924 ÷",
            "÷ 0915 × 094D × 200D × 0924 ÷",
            "÷ 0915 × 093C × 200D × 094D × 0924 ÷",
            "÷ 0915 × 093C × 094D × 200D × 0924 ÷",
            "÷ 0915 × 094D × 0924 × 094D × 092F ÷",
            "÷ 0915 × 094D ÷ 0061 ÷",
            "÷ 0061 × 094D ÷ 0924 ÷",
            "÷ 003F × 094D ÷ 0924 ÷",
            "÷ 0AB8 × 0AFB × 0ACD × 0AB8 × 0AFB ÷",
            "÷ 1019 × 1039 × 1018 ÷ 102C × 1037 ÷",
            "÷ 1004 × 103A × 1039 × 1011 × 1039 × 1011 ÷",
            "÷ 1B12 × 1B01 ÷ 1B32 × 1B44 × 1B2F ÷ 1B32 × 1B44 × 1B22 × 1B44 × 1B2C ÷ 1B32 × 1B44 × 1B22 × 1B38 ÷",
            "÷ 179F × 17D2 × 178F × 17D2 × 179A × 17B8 ÷",
            "÷ 1B26 ÷ 1B17 × 1B44 × 1B13 ÷",
            "÷ 1B27 ÷ 1B13 × 1B44 × 1B0B ÷ 1B0B × 1B04 ÷",
            "÷ 1795 × 17D2 × 17AF ÷ 1798 ÷",
            "÷ 17A0 × 17D2 × 17AB ÷ 1791 × 17D0 ÷ 1799 ÷",
        ] {
            let (text, edges) = case(line);
            assert_eq!(boundaries(&text), edges, "{line}");
            stepping_agrees(&text, &edges);
        }
    }

    #[test]
    fn what_the_tables_know_and_a_list_of_ranges_did_not() {
        // Thai and Lao: the vowel AM is a letter to Unicode's categories and
        // a spacing mark to its clusters. It stays with its consonant (and
        // the tone mark between them).
        assert_eq!(
            clusters("\u{0E19}\u{0E49}\u{0E33}\u{0E01}\u{0E33}"),
            ["\u{0E19}\u{0E49}\u{0E33}", "\u{0E01}\u{0E33}"]
        );
        assert_eq!(
            clusters("\u{0E99}\u{0EC9}\u{0EB3}"),
            ["\u{0E99}\u{0EC9}\u{0EB3}"]
        );
        // Khmer: the consonants the coeng sign puts under the first one are
        // one cluster with it (the caret used to land between them).
        assert_eq!(
            clusters("\u{1781}\u{17D2}\u{1798}\u{17C2}\u{179A}"),
            ["\u{1781}\u{17D2}\u{1798}\u{17C2}", "\u{179A}"]
        );
        // Myanmar's stacked consonants, and Javanese's with its pangkon.
        assert_eq!(
            clusters("\u{1000}\u{1039}\u{1000}\u{1000}"),
            ["\u{1000}\u{1039}\u{1000}", "\u{1000}"]
        );
        assert_eq!(
            clusters("\u{A98F}\u{A9C0}\u{A98F}"),
            ["\u{A98F}\u{A9C0}\u{A98F}"]
        );
        // Myanmar's vowel sign AA is a spacing mark the standard leaves out
        // of the cluster.
        assert_eq!(clusters("\u{1019}\u{102C}"), ["\u{1019}", "\u{102C}"]);
        // A non-joiner after the virama keeps the two consonants apart (the
        // first drawn with its virama): two clusters. A joiner doesn't.
        assert_eq!(
            clusters("\u{0915}\u{094D}\u{200C}\u{0937}"),
            ["\u{0915}\u{094D}\u{200C}", "\u{0937}"]
        );
        assert_eq!(
            clusters("\u{0915}\u{094D}\u{200D}\u{0937}"),
            ["\u{0915}\u{094D}\u{200D}\u{0937}"]
        );
        // The scripts whose virama doesn't stack (Tamil) have none.
        assert_eq!(
            clusters("\u{0B95}\u{0BCD}\u{0BB7}"),
            ["\u{0B95}\u{0BCD}", "\u{0BB7}"]
        );
        // A prepended mark the short list didn't have: Masaram Gondi's
        // repha, with the letter after it.
        assert_eq!(clusters("a\u{11D46}\u{11D0C}"), ["a", "\u{11D46}\u{11D0C}"]);
        // A format control stands alone, whatever follows it: the ones of
        // Egyptian hieroglyphs and of musical notation too.
        assert_eq!(
            clusters("\u{13000}\u{13430}\u{301}\u{1D173}\u{301}"),
            ["\u{13000}", "\u{13430}", "\u{301}", "\u{1D173}", "\u{301}"]
        );
        // A symbol that is no emoji (a black star) isn't joined by a
        // joiner; two that are (hearts) are.
        assert_eq!(
            clusters("\u{2605}\u{200D}\u{2605}"),
            ["\u{2605}\u{200D}", "\u{2605}"]
        );
        assert_eq!(
            clusters("\u{2764}\u{200D}\u{2764}"),
            ["\u{2764}\u{200D}\u{2764}"]
        );
    }

    #[test]
    fn every_short_text_is_cut_as_intl_cuts_it() {
        // One of each kind of character the rules tell apart, next to each
        // other and to ASCII, in every order: the whole scan is `intl`'s
        // (the ASCII answered here included), and every way in from a
        // byte offset agrees with it.
        let kinds = [
            'a',
            '\r',
            '\n',
            '\u{301}',
            '\u{200D}',
            '\u{1F600}',
            '\u{1F1EF}',
            '\u{0915}',
            '\u{094D}',
            '\u{0600}',
            '\u{1100}',
            '\u{1161}',
            '\u{3042}',
        ];
        let mut texts = 0;
        for len in 0..=4u32 {
            for n in 0..kinds.len().pow(len) {
                let text: String = (0..len)
                    .map(|i| kinds[n / kinds.len().pow(i) % kinds.len()])
                    .collect();
                let mut edges = vec![0];
                for cluster in graphemes(&text) {
                    edges.push(edges.last().unwrap() + cluster.len());
                }
                assert_eq!(boundaries(&text), edges, "{text:?}");
                stepping_agrees(&text, &edges);
                texts += 1;
            }
        }
        assert!(texts > 30_000, "{texts}");
    }

    #[test]
    fn the_scan_around_an_offset_starts_next_to_it() {
        // A long line of Japanese, no ASCII and no line end in it: two
        // letters side by side are two clusters whatever precedes them.
        let line = "日本語のテキスト".repeat(50);
        let i = line.len() - 3;
        assert_eq!(safe_start(&line, i), i);
        assert_eq!(prev_boundary(&line, i), i - 3);
        // A run of flags pairs up from its start: back to it.
        let flags = format!("日{}", "\u{1F1EF}\u{1F1F5}".repeat(6));
        assert_eq!(safe_start(&flags, flags.len() - 4), 3);
        assert_eq!(prev_boundary(&flags, flags.len()), flags.len() - 8);
        // A joiner, a mark or a virama goes with what is before it: back
        // to before the first of the characters they hold together.
        let family = format!("本{FAMILY}");
        assert_eq!(safe_start(&family, family.len() - 4), 3);
        let conjunct = "語\u{0915}\u{094D}\u{0937}";
        assert_eq!(safe_start(conjunct, conjunct.len() - 3), 3);
        let marks = "e\u{301}\u{308}\u{304}";
        assert_eq!(safe_start(marks, marks.len() - 2), 0);
    }
}
