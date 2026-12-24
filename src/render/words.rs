//! Where a run of letters and digits divides into words with no space or
//! punctuation to do it: between text written with spaces between its
//! words and text written without.
//!
//! Word motion, word deletion, a double-click's word and the word a screen
//! reader asks for go by runs of one kind of character (letters and
//! digits, punctuation, spaces), which is each platform's convention where
//! words have spaces between them. Japanese, Chinese and Thai have none: a
//! run of letters is a whole clause, and a name or a number written in it
//! in Latin letters or digits is part of that run ("USBメモリ", "使用Rust编写",
//! "2024年", "ราคา100บาท").
//!
//! The words of UAX #29 (`intl::unicode::segment::words`) tell these
//! apart: "USB" is a word to it, and ends where the katakana starts. That
//! boundary is the one taken from it, and no other:
//!
//! - Between two ideographs, two kana or two Thai, Lao, Khmer or Myanmar
//!   letters the standard ends a word at every character, for want of the
//!   dictionary that knows their words (`intl` 0.4 has none), and it parts
//!   a kanji from its repeat mark (時々) and a hiragana from a long vowel
//!   (らーめん). Such text stays one run, as it was.
//! - In text written with spaces the standard keeps "don't", "3.14" and
//!   "example.com" whole; here an apostrophe or a full stop ends a word
//!   and is a run of its own, as before.

use intl::unicode::segment::words;
use intl::unicode::{EastAsianWidth, east_asian_width};

/// A letter, a digit or `_`: what word motion takes for part of a word.
fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether UAX #29 keeps `a` and `b`, one after the other, in one word.
/// (`intl` gives a text's words and not the property they come from, so
/// the two are asked about as a text of their own.)
fn joins(a: char, b: char) -> bool {
    let mut pair = [0u8; 8];
    let first = a.encode_utf8(&mut pair).len();
    let len = first + b.encode_utf8(&mut pair[first..]).len();
    std::str::from_utf8(&pair[..len])
        .is_ok_and(|pair| words(pair).next().is_some_and(|word| word.len() == len))
}

/// Whether `c` is of text written without spaces between its words: a
/// character of East Asian width (an ideograph, a kana, the marks ー and
/// 々, a fullwidth or halfwidth form), or a letter the standard makes no
/// word of with another of itself (a Thai, Lao, Khmer or Myanmar letter:
/// the scripts whose words take a dictionary to find).
fn unspaced(c: char) -> bool {
    !c.is_ascii()
        && (matches!(
            east_asian_width(c),
            EastAsianWidth::Wide | EastAsianWidth::Fullwidth | EastAsianWidth::Halfwidth
        ) || (c.is_alphabetic() && !joins(c, c)))
}

/// Whether the standard has words for `c`: a letter, or a digit it joins
/// to another (a superscript or a fraction is neither, and stays with the
/// run it is in).
fn lettered(c: char) -> bool {
    c.is_alphabetic() || joins(c, c)
}

/// Whether a word ends between `a` and `b`, the first characters of two
/// clusters that follow each other: both letters or digits, which word
/// motion would keep in one run, one of text written without spaces and
/// the other not, with a word boundary of UAX #29 between them.
pub(crate) fn divides(a: char, b: char) -> bool {
    if a.is_ascii() && b.is_ascii() {
        return false;
    }
    word_char(a)
        && word_char(b)
        && !joins(a, b)
        && unspaced(a) != unspaced(b)
        && lettered(a)
        && lettered(b)
}

/// Where words end inside the runs of letters and digits of `chars`, in
/// code points: those of `edges`, the boundaries of its clusters (see
/// [`grapheme::char_boundaries`](super::grapheme::char_boundaries)), with
/// a cluster on each side that [`divides`] says are two words.
pub(crate) fn divisions<'a>(
    chars: &'a [char],
    edges: &'a [usize],
) -> impl Iterator<Item = usize> + 'a {
    edges
        .windows(2)
        .filter(|w| w[1] < chars.len() && divides(chars[w[0]], chars[w[1]]))
        .map(|w| w[1])
}

/// The word at byte `at` of `run`, a range of `text` that is one run of
/// letters and digits (whole clusters): `run` itself unless a word ends
/// inside it (see [`divides`]). Where two words meet at `at`, the one
/// that starts there.
pub(crate) fn word_in(
    text: &str,
    run: std::ops::Range<usize>,
    at: usize,
) -> std::ops::Range<usize> {
    let piece = &text[run.clone()];
    if piece.is_ascii() {
        return run;
    }
    let at = at.clamp(run.start, run.end) - run.start;
    let (mut start, mut end) = (0, piece.len());
    let mut before = None;
    for edge in super::grapheme::boundaries(piece) {
        let Some(first) = piece[edge..].chars().next() else {
            break;
        };
        if before.is_some_and(|before| divides(before, first)) {
            if edge > at {
                end = edge;
                break;
            }
            start = edge;
        }
        before = Some(first);
    }
    run.start + start..run.start + end
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` cut where its clusters' first characters are two words.
    fn pieces(text: &str) -> Vec<&str> {
        let mut out = Vec::new();
        let mut at = 0;
        while at < text.len() {
            let word = word_in(text, at..text.len(), at);
            out.push(&text[word.clone()]);
            at = word.end;
        }
        out
    }

    #[test]
    fn latin_and_digits_part_from_text_written_without_spaces() {
        // Japanese and Chinese with a name or a number in them.
        assert_eq!(pieces("USBメモリ"), ["USB", "メモリ"]);
        assert_eq!(pieces("Rustで書く"), ["Rust", "で書く"]);
        assert_eq!(pieces("使用Rust编写"), ["使用", "Rust", "编写"]);
        assert_eq!(
            pieces("2024年12月24日"),
            ["2024", "年", "12", "月", "24", "日"]
        );
        assert_eq!(pieces("iPhone15を買う"), ["iPhone15", "を買う"]);
        assert_eq!(pieces("café日本"), ["café", "日本"]);
        assert_eq!(pieces("Ωの値"), ["Ω", "の値"]);
        // Thai, with its marks, and its own digits; Khmer.
        assert_eq!(pieces("ราคา100บาท"), ["ราคา", "100", "บาท"]);
        assert_eq!(pieces("ที่ABC"), ["ที่", "ABC"]);
        assert_eq!(pieces("๑๒๓บาท"), ["๑๒๓", "บาท"]);
        assert_eq!(pieces("ខ្មែរABC"), ["ខ្មែរ", "ABC"]);
        // Halfwidth katakana is katakana; a Hangul word next to hanja.
        assert_eq!(pieces("ｶﾀｶﾅabc"), ["ｶﾀｶﾅ", "abc"]);
        assert_eq!(pieces("한자漢字"), ["한자漢字"]);
    }

    #[test]
    fn text_without_spaces_stays_one_run() {
        // No dictionary: the standard's boundary at every ideograph, kana
        // and Thai letter isn't taken, nor the ones around a repeat mark
        // or a long vowel, nor between kanji, hiragana and katakana.
        for text in [
            "日本語",
            "東京タワーに行きました",
            "時々",
            "らーめん",
            "ラーメンを食べる",
            "สวัสดีครับ",
            "မြန်မာ",
            "１２３円",
        ] {
            assert_eq!(pieces(text), [text]);
        }
    }

    #[test]
    fn text_with_spaces_between_its_words_is_as_it_was() {
        // Letters of any such script, digits and `_` are one run.
        for text in [
            "hello_world42",
            "naïve",
            "cafe\u{301}s",
            "Привет123",
            "αβγ",
            "שלום",
            "مرحبا٣",
            "नमस्ते",
            "한국어",
            "ÀéÎõü",
        ] {
            assert_eq!(pieces(text), [text]);
        }
        // What the standard would part or join, and word motion doesn't
        // ask about: a superscript and a fraction stay with their run.
        assert_eq!(pieces("x²"), ["x²"]);
        assert_eq!(pieces("1½"), ["1½"]);
        assert_eq!(pieces("日²"), ["日²"]);
        // Not letters or digits: never two words by this rule.
        for (a, b) in [
            (' ', '日'),
            ('日', ' '),
            ('.', '日'),
            ('a', '.'),
            ('\u{1F980}', '\u{1F980}'),
            ('!', '?'),
            ('a', 'b'),
            ('é', 'a'),
        ] {
            assert!(!divides(a, b), "{a:?} {b:?}");
        }
        assert!(divides('a', '日') && divides('日', 'a') && divides('9', 'あ'));
    }

    #[test]
    fn the_word_at_an_offset_of_a_run() {
        let text = "x USBメモリ y";
        let run = 2..2 + "USBメモリ".len();
        // Inside the first word, inside the second, and at the run's ends.
        assert_eq!(word_in(text, run.clone(), 3), 2..5);
        assert_eq!(word_in(text, run.clone(), 2), 2..5);
        assert_eq!(word_in(text, run.clone(), 8), 5..run.end);
        assert_eq!(word_in(text, run.clone(), run.end), 5..run.end);
        // Where the two meet: the one that starts there.
        assert_eq!(word_in(text, run.clone(), 5), 5..run.end);
        // Past the run on either side: its nearest word.
        assert_eq!(word_in(text, run.clone(), 0), 2..5);
        assert_eq!(word_in(text, run.clone(), text.len()), 5..run.end);
        // A run of one word, and an empty one.
        assert_eq!(word_in("abc", 0..3, 1), 0..3);
        assert_eq!(word_in("日本語", 0..9, 3), 0..9);
        assert_eq!(word_in("abc", 1..1, 1), 1..1);
    }

    #[test]
    fn divisions_are_at_cluster_edges_in_code_points() {
        let text = "ที่ABC x日本e\u{301}";
        let chars: Vec<char> = text.chars().collect();
        let edges = crate::render::grapheme::char_boundaries(text);
        // After "ที่" (3 code points), and around "日本" (8 to 10): not
        // before the space, nor between a letter and its accent.
        assert_eq!(divisions(&chars, &edges).collect::<Vec<_>>(), [3, 8, 10]);
        assert_eq!(divisions(&[], &[0]).count(), 0);
    }
}
