//! Grapheme clusters: what a reader takes for one character, and so what the
//! caret steps over, a selection ends at, Delete removes and an ellipsis
//! cuts at (UAX #29's extended grapheme clusters).
//!
//! A letter with its combining marks, a Hangul syllable written as jamo, an
//! Indic conjunct, `\r\n`, and every emoji sequence: a pictograph with its
//! selector, skin tone and tag characters, pictographs joined by zero-width
//! joiners (a family, a profession, the rainbow flag), a pair of regional
//! indicators (a flag), a keycap.
//!
//! The classes come from oxideav-scribe's general categories (the marks),
//! from [`emoji_seq`](super::emoji_seq)'s ranges (the pictographs) and from
//! a few ranges here (Hangul jamo, the consonants and viramas of the Indic
//! scripts that form conjuncts, format controls), not from Unicode's
//! `GraphemeBreakProperty.txt`: a spacing mark counts as any other mark,
//! and the rarer prepended marks are a short list.

use super::emoji_seq::{is_modifier, is_pictographic, is_regional_indicator};
use oxideav_scribe::shaping::cluster::{ClusterCategory, cluster_category};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Class {
    Cr,
    Lf,
    Control,
    /// Marks, selectors, skin tones, tag characters, the non-joiner.
    Extend,
    Zwj,
    RegionalIndicator,
    Prepend,
    /// Hangul jamo and syllables.
    L,
    V,
    T,
    Lv,
    Lvt,
    Pictographic,
    Other,
}

fn class(c: char) -> Class {
    let u = c as u32;
    if u < 0x300 {
        return match c {
            '\r' => Class::Cr,
            '\n' => Class::Lf,
            '\u{A9}' | '\u{AE}' => Class::Pictographic,
            '\u{AD}' => Class::Control,
            _ if c.is_control() => Class::Control,
            _ => Class::Other,
        };
    }
    match u {
        0x200D => return Class::Zwj,
        0x1100..=0x115F | 0xA960..=0xA97C => return Class::L,
        0x1160..=0x11A7 | 0xD7B0..=0xD7C6 => return Class::V,
        0x11A8..=0x11FF | 0xD7CB..=0xD7FB => return Class::T,
        0xAC00..=0xD7A3 => {
            return if (u - 0xAC00).is_multiple_of(28) {
                Class::Lv
            } else {
                Class::Lvt
            };
        }
        // The non-joiner, halfwidth voiced marks, tag characters.
        0x200C | 0xFF9E | 0xFF9F | 0xE0020..=0xE007F => return Class::Extend,
        0x0600..=0x0605
        | 0x06DD
        | 0x070F
        | 0x0890
        | 0x0891
        | 0x08E2
        | 0x0D4E
        | 0x110BD
        | 0x110CD
        | 0x111C2
        | 0x111C3 => return Class::Prepend,
        0x061C
        | 0x180E
        | 0x200B
        | 0x200E
        | 0x200F
        | 0x2028..=0x202E
        | 0x2060..=0x206F
        | 0xFEFF
        | 0xFFF0..=0xFFFB
        | 0xE0000..=0xE001F => return Class::Control,
        _ => {}
    }
    if is_regional_indicator(c) {
        Class::RegionalIndicator
    } else if is_modifier(c) || cluster_category(c) == ClusterCategory::Mark {
        Class::Extend
    } else if is_pictographic(c) {
        Class::Pictographic
    } else {
        Class::Other
    }
}

/// A virama that joins two consonants into a conjunct (UAX #29's
/// `InCB=Linker`): Devanagari, Bengali, Gujarati, Oriya, Telugu, Malayalam.
fn is_linker(c: char) -> bool {
    matches!(
        c as u32,
        0x094D | 0x09CD | 0x0ACD | 0x0B4D | 0x0C4D | 0x0D4D
    )
}

/// A consonant of those scripts (`InCB=Consonant`).
fn is_conjunct_consonant(c: char) -> bool {
    matches!(c as u32,
        0x0915..=0x0939 | 0x0958..=0x095F | 0x0978..=0x097F
        | 0x0995..=0x09A8 | 0x09AA..=0x09B0 | 0x09B2 | 0x09B6..=0x09B9
        | 0x09DC..=0x09DF | 0x09F0..=0x09F1
        | 0x0A95..=0x0AA8 | 0x0AAA..=0x0AB0 | 0x0AB2..=0x0AB3 | 0x0AB5..=0x0AB9 | 0x0AF9
        | 0x0B15..=0x0B28 | 0x0B2A..=0x0B30 | 0x0B32..=0x0B33 | 0x0B35..=0x0B39
        | 0x0B5C..=0x0B5F | 0x0B71
        | 0x0C15..=0x0C28 | 0x0C2A..=0x0C39 | 0x0C58..=0x0C5A
        | 0x0D15..=0x0D3A)
}

/// Where the emoji rule (GB11) stands: after a pictograph and its marks,
/// or after the joiner that follows them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Emoji {
    None,
    Pictograph,
    Joined,
}

/// Where the conjunct rule (GB9c) stands: after a consonant and its marks,
/// or once a virama is among them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Conjunct {
    None,
    Consonant,
    Linked,
}

/// What the rules need to know of the cluster so far.
#[derive(Clone, Copy)]
struct State {
    prev: Class,
    /// Regional indicators in a row, ending with the previous character.
    indicators: u32,
    emoji: Emoji,
    conjunct: Conjunct,
}

impl State {
    fn start(c: char) -> Self {
        let mut st = State {
            prev: Class::Other,
            indicators: 0,
            emoji: Emoji::None,
            conjunct: Conjunct::None,
        };
        st.advance(c, class(c));
        st
    }

    /// Whether a cluster ends before `c` (of class `cur`).
    fn breaks_before(&self, c: char, cur: Class) -> bool {
        use Class::*;
        let prev = self.prev;
        // GB3 to GB5: `\r\n` is one; controls stand alone.
        if prev == Cr && cur == Lf {
            return false;
        }
        if matches!(prev, Cr | Lf | Control) || matches!(cur, Cr | Lf | Control) {
            return true;
        }
        // GB6 to GB8: Hangul syllables.
        match (prev, cur) {
            (L, L | V | Lv | Lvt) | (Lv | V, V | T) | (Lvt | T, T) => return false,
            _ => {}
        }
        // GB9, GB9a, GB9b: marks and joiners stay with what is before
        // them, a prepended mark with what follows.
        if matches!(cur, Extend | Zwj) || prev == Prepend {
            return false;
        }
        // GB9c: a conjunct.
        if self.conjunct == Conjunct::Linked && is_conjunct_consonant(c) {
            return false;
        }
        // GB11: pictographs joined by a zero-width joiner.
        if self.emoji == Emoji::Joined && cur == Pictographic {
            return false;
        }
        // GB12, GB13: regional indicators pair up.
        if prev == RegionalIndicator && cur == RegionalIndicator && self.indicators % 2 == 1 {
            return false;
        }
        true
    }

    fn advance(&mut self, c: char, cur: Class) {
        self.indicators = if cur == Class::RegionalIndicator {
            self.indicators + 1
        } else {
            0
        };
        self.emoji = match (cur, self.emoji) {
            (Class::Pictographic, _) => Emoji::Pictograph,
            (Class::Extend, Emoji::Pictograph) => Emoji::Pictograph,
            (Class::Zwj, Emoji::Pictograph) => Emoji::Joined,
            _ => Emoji::None,
        };
        self.conjunct = if is_conjunct_consonant(c) {
            Conjunct::Consonant
        } else if self.conjunct != Conjunct::None && is_linker(c) {
            Conjunct::Linked
        } else if self.conjunct != Conjunct::None && matches!(cur, Class::Extend | Class::Zwj) {
            self.conjunct
        } else {
            Conjunct::None
        };
        self.prev = cur;
    }
}

/// The end of the cluster starting at byte `start` of `text` (a cluster
/// boundary); `text.len()` at the end.
fn cluster_end(text: &str, start: usize) -> usize {
    let rest = &text[start..];
    let mut chars = rest.char_indices();
    let Some((_, first)) = chars.next() else {
        return text.len();
    };
    // Most text: an ASCII character followed by another is a cluster.
    let bytes = rest.as_bytes();
    if first != '\r' && bytes.len() > 1 && bytes[0] < 0x80 && bytes[1] < 0x80 {
        return start + 1;
    }
    let mut st = State::start(first);
    for (i, c) in chars {
        let cur = class(c);
        if st.breaks_before(c, cur) {
            return start + i;
        }
        st.advance(c, cur);
    }
    text.len()
}

/// A byte index at or before `i` where a cluster surely starts whatever
/// comes before: the start of the text or of a line, or between two ASCII
/// characters (other than `\r\n`). Segmenting from there finds the boundaries around
/// `i` without reading the whole text.
fn safe_start(text: &str, i: usize) -> usize {
    let bytes = text.as_bytes();
    let mut s = i.min(bytes.len());
    while s > 0 {
        let after_ascii = s < bytes.len()
            && bytes[s] < 0x80
            && bytes[s - 1] < 0x80
            && !(bytes[s - 1] == b'\r' && bytes[s] == b'\n');
        if after_ascii || bytes[s - 1] == b'\n' {
            break;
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
}
