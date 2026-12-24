//! Where a paragraph may break across lines: the opportunities of the
//! Unicode Line Breaking Algorithm (UAX #14), from the `intl` crate.
//!
//! Latin breaks after its spaces and hyphens; Japanese and Chinese between
//! almost any two characters, but not before closing punctuation, small kana
//! or the long vowel mark, nor after an opening bracket; Korean between
//! syllables; at U+200B ZERO WIDTH SPACE, which is how Thai, Lao and Khmer
//! (whose words a dictionary would have to find) are given their break
//! points; never at U+00A0 NO-BREAK SPACE or U+2060 WORD JOINER.
//!
//! A break at a space (U+0020) takes that space out of both lines; any
//! other break has the two lines touch. Each space of a run of them is a
//! break of its own, so a run too long for its line goes on to the next
//! rather than hanging past the edge.
//!
//! After U+00AD SOFT HYPHEN a word may break, and the line that ends there
//! shows a hyphen the text doesn't have ([`Break::hyphen`]): whoever
//! lays the lines out draws it and counts its width.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use intl::unicode::segment::line_breaks;

use super::glyph_mask::FastHash;

/// A place a line may end and the next one start, in bytes of the
/// paragraph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Break {
    /// Where the line before the break ends.
    pub end: usize,
    /// Where the line after it starts: `end`, or `end + 1` past the space
    /// the break is at, which belongs to neither line.
    pub next: usize,
    /// Whether the break is the one a soft hyphen gives (the text up to
    /// `end` ends with it): a line that ends here ends with a hyphen. Not
    /// when a space follows the soft hyphen: the break is the space's.
    pub hyphen: bool,
}

impl Break {
    /// How many bytes (0 or 1: a space) the break takes out of the text.
    pub(crate) fn gap(self) -> usize {
        self.next - self.end
    }
}

/// U+00AD SOFT HYPHEN: where a word may break, showing a hyphen if it does
/// and nothing if it doesn't.
pub(crate) const SOFT_HYPHEN: char = '\u{AD}';

/// The breaks of the paragraphs that went through the algorithm, by their
/// text: a paragraph is laid out again on every pass it is on screen for,
/// and the algorithm costs more than the rest of a line's layout does
/// (some 60 ns a character against a lookup here). Cleared wholesale past
/// [`KEPT_BYTES`] of text.
#[derive(Default)]
struct Kept {
    by_text: HashMap<Box<str>, Arc<[Break]>, FastHash>,
    bytes: usize,
}

static KEPT: Mutex<Option<Kept>> = Mutex::new(None);

/// How much text has its breaks kept. A break is 24 bytes, and Chinese has
/// one for every 3 of its own: some 2 MB at most.
const KEPT_BYTES: usize = 256 * 1024;

/// A longer paragraph than this is broken again each time.
const KEPT_PARAGRAPH: usize = 16 * 1024;

/// Whether breaking `para` at its spaces is all UAX #14 would do: letters,
/// digits and spaces only, and the commas, full stops, colons and semicolons
/// that follow a letter or a digit. Every such character keeps to its
/// neighbours (rules LB15d, LB23, LB25, LB28 and LB29) and breaks after a
/// space (LB18), so the scan below stands in for the algorithm, at a
/// fraction of its cost: most of the text of a user interface.
fn only_spaces_break(para: &str) -> bool {
    let mut after_space = true;
    for &b in para.as_bytes() {
        match b {
            b' ' => after_space = true,
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => after_space = false,
            // Not after a space: there a full stop breaks before a digit
            // (LB15c) and nothing else does.
            b',' | b'.' | b':' | b';' if !after_space => {}
            _ => return false,
        }
    }
    true
}

/// The places `para` (no `\n` in it) may break, in order. The pieces between
/// two of them (and before the first, and after the last) never break,
/// unless one alone is wider than the line.
pub(crate) fn breaks(para: &str) -> Arc<[Break]> {
    if only_spaces_break(para) {
        return para
            .bytes()
            .enumerate()
            .filter(|(_, b)| *b == b' ')
            .map(|(i, _)| Break {
                end: i,
                next: i + 1,
                hyphen: false,
            })
            .collect();
    }
    let keep = para.len() <= KEPT_PARAGRAPH;
    if keep
        && let Ok(kept) = KEPT.lock()
        && let Some(hit) = kept.as_ref().and_then(|k| k.by_text.get(para))
    {
        return hit.clone();
    }
    let found: Arc<[Break]> = algorithm(para).into();
    if keep && let Ok(mut kept) = KEPT.lock() {
        let kept = kept.get_or_insert_with(Kept::default);
        if kept.bytes + para.len() > KEPT_BYTES {
            *kept = Kept::default();
        }
        if kept.by_text.insert(para.into(), found.clone()).is_none() {
            kept.bytes += para.len();
        }
    }
    found
}

/// [`breaks`] by the algorithm.
fn algorithm(para: &str) -> Vec<Break> {
    let mut out = Vec::new();
    let mut at = 0;
    for segment in line_breaks(para) {
        let end = at + segment.text.len();
        // The spaces a segment ends in: a break at each.
        let body = segment.text.trim_end_matches(' ').len();
        for i in at + body..end {
            out.push(Break {
                end: i,
                next: i + 1,
                hyphen: false,
            });
        }
        // No space to break at: the lines touch. (The end of the text is
        // no break.)
        if body == segment.text.len() && end < para.len() {
            out.push(Break {
                end,
                next: end,
                hyphen: segment.text.ends_with(SOFT_HYPHEN),
            });
        }
        at = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pieces `text` may be cut into, the spaces broken at left out.
    fn pieces(text: &str) -> Vec<&str> {
        let mut out = Vec::new();
        let mut at = 0;
        for b in breaks(text).iter() {
            out.push(&text[at..b.end]);
            at = b.next;
        }
        out.push(&text[at..]);
        out
    }

    #[test]
    fn latin_breaks_at_its_spaces() {
        assert_eq!(pieces("the quick fox"), ["the", "quick", "fox"]);
        assert_eq!(
            pieces("Hello, world. 1,5: ok;"),
            ["Hello,", "world.", "1,5:", "ok;"]
        );
        // Each space of a run is a break; one at either end leaves an
        // empty piece.
        assert_eq!(pieces("a  b"), ["a", "", "b"]);
        assert_eq!(pieces(" a "), ["", "a", ""]);
        assert_eq!(pieces(""), [""]);
    }

    #[test]
    fn the_fast_scan_agrees_with_the_algorithm() {
        for text in [
            "the quick brown fox",
            "Hello, world. It is 3.14: yes; no",
            "a  b   c",
            "ends in a space ",
            "x1 2y 3,000.50 a.b.c v1.2;",
            "A. B, C: D; E",
        ] {
            assert!(only_spaces_break(text), "{text}");
            assert_eq!(breaks(text).to_vec(), algorithm(text), "{text}");
        }
        // Every text of up to six of the kinds of character the scan
        // takes: where it says spaces are the only breaks, they are.
        let kinds = ['a', 'Z', '7', ' ', ',', '.', ':', ';'];
        let mut taken = 0;
        for len in 0..=6u32 {
            for n in 0..kinds.len().pow(len) {
                let text: String = (0..len)
                    .map(|i| kinds[n / kinds.len().pow(i) % kinds.len()])
                    .collect();
                if only_spaces_break(&text) {
                    taken += 1;
                    assert_eq!(breaks(&text).to_vec(), algorithm(&text), "{text:?}");
                }
            }
        }
        assert!(taken > 50_000, "{taken}");
        // Not the scan's: punctuation after a space, and anything else.
        for text in ["a .5", "a , b", "well-known", "(a)", "a/b", "é", "a\tb"] {
            assert!(!only_spaces_break(text), "{text}");
        }
    }

    #[test]
    fn hyphens_and_slashes_break_after() {
        assert_eq!(pieces("well-known"), ["well-", "known"]);
        assert_eq!(pieces("example.com/a/b"), ["example.com/", "a/", "b"]);
        // French punctuation keeps to its word, whatever the space.
        assert_eq!(pieces("Bonjour ! Oui"), ["Bonjour !", "Oui"]);
        // An opening bracket keeps what follows, a closing one what it
        // follows.
        assert_eq!(pieces("a (b) c"), ["a", "(b)", "c"]);
    }

    #[test]
    fn japanese_and_chinese_break_between_characters() {
        assert_eq!(
            pieces("接続しました。接続"),
            ["接", "続", "し", "ま", "し", "た。", "接", "続"]
        );
        // Not after an opening bracket, nor before a closing one, a comma,
        // a full stop or a colon.
        assert_eq!(
            pieces("の「常時」と、V。シ：9"),
            ["の", "「常", "時」", "と、", "V。", "シ：", "9"]
        );
        // Not before a small kana or the long vowel mark.
        assert_eq!(pieces("ラーメンきょう"), ["ラー", "メ", "ン", "きょ", "う"]);
        assert_eq!(pieces("你好，世界"), ["你", "好，", "世", "界"]);
        // Korean: between syllables, and at its spaces.
        assert_eq!(pieces("한국어 텍"), ["한", "국", "어", "텍"]);
    }

    #[test]
    fn the_zero_width_space_breaks_and_the_joiners_do_not() {
        // Thai has no break of its own without a dictionary.
        assert_eq!(pieces("สวัสดีครับ"), ["สวัสดีครับ"]);
        assert_eq!(pieces("สวัสดี\u{200B}ครับ"), ["สวัสดี\u{200B}", "ครับ"]);
        assert_eq!(pieces("a\u{200B}b"), ["a\u{200B}", "b"]);
        assert_eq!(pieces("a\u{A0}b c"), ["a\u{A0}b", "c"]);
        assert_eq!(pieces("接\u{2060}続"), ["接\u{2060}続"]);
    }

    /// A soft hyphen is a break that shows a hyphen; other breaks show
    /// none, the one at a space after a soft hyphen included.
    #[test]
    fn soft_hyphens_break_and_hyphenate() {
        let text = "Donau\u{AD}dampf\u{AD}schiff";
        assert_eq!(pieces(text), ["Donau\u{AD}", "dampf\u{AD}", "schiff"]);
        assert!(breaks(text).iter().all(|b| b.hyphen));
        // Twice in a row is one place to break.
        assert_eq!(pieces("a\u{AD}\u{AD}b"), ["a\u{AD}\u{AD}", "b"]);
        // The end of the text is no break.
        assert_eq!(pieces("ab\u{AD}"), ["ab\u{AD}"]);
        for (text, hyphens) in [
            ("well-known", vec![false]),
            ("a b", vec![false]),
            ("接続", vec![false]),
            ("a\u{200B}b", vec![false]),
            // Before a space the break is the space's.
            ("ab\u{AD} cd", vec![false]),
            ("ab\u{AD}cd ef\u{AD}gh", vec![true, false, true]),
            // Glued by a word joiner: no break at all.
            ("ab\u{AD}\u{2060}cd", vec![]),
            ("ab\u{AD}", vec![]),
        ] {
            let got: Vec<bool> = breaks(text).iter().map(|b| b.hyphen).collect();
            assert_eq!(got, hyphens, "{text:?}");
        }
    }

    #[test]
    fn breaks_are_in_order_and_on_characters() {
        for text in [
            "the quick fox",
            "接続しました。 接続  しました",
            "a\u{200B} b - c/d (e) 「あ」 ",
            "👩‍💻 flags 🇯🇵🇫🇷 e\u{301}e\u{301}",
            "👍🏽👨‍👩‍👧‍👦1\u{FE0F}\u{20E3}각\u{1100}\u{1161}\u{11A8}क्षि\r",
            "Donau\u{AD}dampf\u{AD} schiff\u{AD}\u{AD}fahrt\u{AD}",
        ] {
            // The same from the algorithm and, the second time, as kept.
            assert_eq!(breaks(text).to_vec(), algorithm(text));
            assert_eq!(breaks(text).to_vec(), algorithm(text));
            let mut at = 0;
            for &b in breaks(text).iter() {
                assert!(b.end >= at && b.gap() <= 1, "{text}: {b:?}");
                assert!(text.is_char_boundary(b.end) && text.is_char_boundary(b.next));
                // Never inside what the caret takes for one character.
                assert!(
                    crate::render::grapheme::is_boundary(text, b.end)
                        && crate::render::grapheme::is_boundary(text, b.next),
                    "{text}: {b:?} is inside a cluster"
                );
                assert!(
                    b.next > at || b.gap() == 1,
                    "{text}: {b:?} makes no progress"
                );
                if b.gap() == 1 {
                    assert_eq!(&text[b.end..b.next], " ");
                }
                assert_eq!(
                    b.hyphen,
                    b.gap() == 0 && text[..b.end].ends_with(SOFT_HYPHEN),
                    "{text}: {b:?}"
                );
                at = b.next;
            }
            assert!(at <= text.len());
        }
    }
}
