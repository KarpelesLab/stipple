//! The document `UITextInput` shows the keyboard, kept free of UIKit so it is
//! unit-tested on every host: the focused field's text from
//! [`Window::set_ime`](crate::platform::Window::set_ime) with the composition
//! spliced in at the caret, in the UTF-16 offsets UIKit counts in.

use crate::platform::{Ime, ImeState};

/// The document as the keyboard sees it: the text, the selection and the
/// marked range, in UTF-16 offsets.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Doc {
    pub(crate) text: String,
    pub(crate) sel: (usize, usize),
    pub(crate) marked: Option<(usize, usize)>,
}

pub(crate) fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// The largest char boundary of `s` at or before byte `at`.
pub(crate) fn floor_boundary(s: &str, at: usize) -> usize {
    let mut at = at.min(s.len());
    while !s.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The document `ime` and the composition make.
pub(crate) fn document(ime: Option<&ImeState>, marked: &str, marked_sel: (usize, usize)) -> Doc {
    let Some(ime) = ime else {
        let len = utf16_len(marked);
        return Doc {
            text: marked.to_string(),
            sel: (marked_sel.0.min(len), marked_sel.1.min(len)),
            marked: (!marked.is_empty()).then_some((0, len)),
        };
    };
    let base = &ime.surrounding;
    let cursor = floor_boundary(base, ime.cursor);
    let anchor = floor_boundary(base, ime.anchor);
    if marked.is_empty() {
        let (lo, hi) = (cursor.min(anchor), cursor.max(anchor));
        return Doc {
            text: base.clone(),
            sel: (utf16_len(&base[..lo]), utf16_len(&base[..hi])),
            marked: None,
        };
    }
    let start = utf16_len(&base[..cursor]);
    let len = utf16_len(marked);
    let mut text = base[..cursor].to_string();
    text.push_str(marked);
    text.push_str(&base[cursor..]);
    Doc {
        text,
        sel: (start + marked_sel.0.min(len), start + marked_sel.1.min(len)),
        marked: Some((start, start + len)),
    }
}

/// `ime` after replacing the bytes `lo..hi` of its text with `text`, the
/// caret after it: how the keyboard's own edits show until the app reports
/// the field again.
pub(crate) fn spliced(ime: &ImeState, lo: usize, hi: usize, text: &str) -> ImeState {
    let base = &ime.surrounding;
    let lo = floor_boundary(base, lo);
    let hi = floor_boundary(base, hi).max(lo);
    let mut surrounding = base[..lo].to_string();
    surrounding.push_str(text);
    surrounding.push_str(&base[hi..]);
    let caret = lo + text.len();
    ImeState {
        surrounding,
        cursor: caret,
        anchor: caret,
        ..ime.clone()
    }
}

/// Apply a selection from UIKit. Inside the marked text the selection
/// belongs to the preedit. Moving out accepts the marked text first, so
/// the new position still refers to the same document the keyboard saw.
pub(crate) fn select(
    ime: &mut ImeState,
    marked: &mut String,
    marked_sel: &mut (usize, usize),
    (a, b): (usize, usize),
) -> Vec<Ime> {
    use crate::platform::input::selection_from_utf16;
    let mut edits = Vec::new();
    if !marked.is_empty() {
        let (lo, hi) = (ime.cursor.min(ime.anchor), ime.cursor.max(ime.anchor));
        let start = utf16_len(&ime.surrounding[..lo]);
        let span = start..=start + utf16_len(marked);
        if span.contains(&a) && span.contains(&b) {
            let (s, e) = selection_from_utf16(marked, a - start, b - start);
            let next = (utf16_len(&marked[..s]), utf16_len(&marked[..e]));
            if *marked_sel != next {
                *marked_sel = next;
                edits.push(Ime::Preedit {
                    text: marked.clone(),
                    cursor: Some((s, e)),
                });
            }
            return edits;
        }
        *ime = spliced(ime, lo, hi, marked);
        *marked_sel = (0, 0);
        edits.push(Ime::Commit(std::mem::take(marked)));
    }
    let (anchor, caret) = selection_from_utf16(&ime.surrounding, a, b);
    if (ime.anchor, ime.cursor) != (anchor, caret) {
        ime.anchor = anchor;
        ime.cursor = caret;
        edits.push(Ime::SetSelection { anchor, caret });
    }
    edits
}

/// Mirror the field's Backspace before UIKit asks for the document again.
pub(crate) fn backspaced(ime: &ImeState) -> ImeState {
    let (lo, hi) = (ime.cursor.min(ime.anchor), ime.cursor.max(ime.anchor));
    let start = if lo == hi {
        crate::render::grapheme::backspace_start(&ime.surrounding, lo)
    } else {
        lo
    };
    spliced(ime, start, hi, "")
}

/// The events for `replaceRange:withText:` outside a composition: the bytes
/// `range` of the field's text replaced by `text` while `sel` is selected
/// (equal ends for a caret). `None` for a range that can't be said as an edit
/// around the selection (one that doesn't touch the caret, or covers only
/// part of the selection).
///
/// [`Ime::DeleteSurrounding`] deletes around the selection and keeps it, and
/// the commit then replaces it, as typing does. With nothing to commit the
/// selection has to go too, so it is put down first and the whole range
/// deleted around the caret.
pub(crate) fn replace_events(
    sel: (usize, usize),
    range: (usize, usize),
    text: &str,
) -> Option<Vec<Ime>> {
    let ((lo, hi), (a, b)) = (sel, range);
    if a > lo || b < hi {
        return None;
    }
    let mut out = Vec::new();
    let delete = |out: &mut Vec<Ime>, before: usize, after: usize| {
        if before > 0 || after > 0 {
            out.push(Ime::DeleteSurrounding { before, after });
        }
    };
    if text.is_empty() && lo != hi {
        out.push(Ime::SetSelection {
            anchor: lo,
            caret: lo,
        });
        delete(&mut out, lo - a, b - lo);
    } else {
        delete(&mut out, lo - a, b - hi);
        if !text.is_empty() {
            out.push(Ime::Commit(text.to_string()));
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Rect;

    fn field(text: &str, cursor: usize, anchor: usize) -> ImeState {
        ImeState {
            geometry: None,
            cursor_area: Rect::from_xywh(10.0, 20.0, 2.0, 16.0),
            surrounding: text.into(),
            cursor,
            anchor,
        }
    }

    #[test]
    fn the_document_counts_utf16_and_splices_the_composition_at_the_caret() {
        // "é" is 2 bytes, 1 unit; "😀" 4 bytes, 2 units.
        let ime = field("é😀b", 6, 6);
        let doc = document(Some(&ime), "", (0, 0));
        assert_eq!(doc.sel, (3, 3));
        assert_eq!(doc.marked, None);
        let doc = document(Some(&ime), "にほん", (3, 3));
        assert_eq!(doc.text, "é😀にほんb");
        assert_eq!(doc.marked, Some((3, 6)));
        assert_eq!(doc.sel, (6, 6));
        // A selection, either way round.
        let doc = document(Some(&field("abcd", 1, 3)), "", (0, 0));
        assert_eq!(doc.sel, (1, 3));
        // No field: only the composition.
        let doc = document(None, "ab", (1, 1));
        assert_eq!(
            (doc.text.as_str(), doc.sel, doc.marked),
            ("ab", (1, 1), Some((0, 2)))
        );
    }

    #[test]
    fn selection_moves_through_and_out_of_a_mark_in_the_document_uikit_saw() {
        let mut ime = field("éZ", 2, 2);
        let mut marked = "日🎉".to_string();
        let mut sel = (3, 3);
        let before = document(Some(&ime), &marked, sel);
        assert_eq!(&before.text, "é日🎉Z");
        assert_eq!(
            select(&mut ime, &mut marked, &mut sel, (2, 4)),
            [Ime::Preedit {
                text: "日🎉".into(),
                cursor: Some((3, 7))
            }]
        );
        assert_eq!(document(Some(&ime), &marked, sel).sel, (2, 4));
        assert!(select(&mut ime, &mut marked, &mut sel, (2, 4)).is_empty());
        assert_eq!(
            select(&mut ime, &mut marked, &mut sel, (0, 5)),
            [
                Ime::Commit("日🎉".into()),
                Ime::SetSelection {
                    anchor: 0,
                    caret: 10
                },
            ]
        );
        let after = document(Some(&ime), &marked, sel);
        assert_eq!(after.text, before.text);
        assert_eq!(after.marked, None);
        assert_eq!(after.sel, (0, 5));
    }

    #[test]
    fn keyboard_edits_show_until_the_app_reports_back() {
        let ime = field("Hi", 2, 2);
        let typed = spliced(&ime, 2, 2, "日本");
        assert_eq!((typed.surrounding.as_str(), typed.cursor), ("Hi日本", 8));
        let replaced = spliced(&typed, 2, 8, "JP");
        assert_eq!(
            (replaced.surrounding.as_str(), replaced.cursor),
            ("HiJP", 4)
        );
        // Offsets inside a character snap back to its start.
        assert_eq!(spliced(&typed, 3, 3, "x").surrounding, "Hix日本");
    }

    #[test]
    fn backspace_matches_the_field_for_marks_emoji_and_selections() {
        let text = "a👩‍🚒e\u{301}z";
        let mut buffer = crate::widgets::EditBuffer::from_text(text);
        buffer.place_caret(text.len() - 1);
        let mut ime = field(text, buffer.caret(), buffer.caret());
        for expected in ["a👩‍🚒ez", "a👩‍🚒z", "az"] {
            buffer.backspace();
            ime = backspaced(&ime);
            assert_eq!(ime.surrounding, expected);
            assert_eq!(ime.surrounding, buffer.text());
            assert_eq!(ime.cursor, buffer.caret());
        }
        assert_eq!(
            backspaced(&field(text, 1, text.len() - 1)).surrounding,
            "az"
        );
    }

    /// `replaceRange:withText:` as the field applies it: around the
    /// selection, which the commit replaces, or which is put down first
    /// when there is nothing to commit.
    #[test]
    fn a_replaced_range_is_an_edit_around_the_selection() {
        use crate::core::KeyInput;
        use crate::widgets::EditBuffer;
        let run = |text: &str, sel: (usize, usize), range: (usize, usize), with: &str| {
            let mut b = EditBuffer::from_text(text);
            b.set_selection(sel.0, sel.1);
            for e in replace_events(sel, range, with)? {
                b.apply(&match e {
                    Ime::SetSelection { anchor, caret } => KeyInput::SetSelection { anchor, caret },
                    Ime::DeleteSurrounding { before, after } => {
                        KeyInput::DeleteSurrounding { before, after }
                    }
                    Ime::Commit(t) => KeyInput::Text(t),
                    Ime::Preedit { text, cursor } => KeyInput::Preedit { text, cursor },
                });
            }
            Some((b.text().to_string(), b.caret(), b.selection()))
        };
        // Autocorrect: the word before the caret.
        assert_eq!(
            replace_events((7, 7), (3, 7), "the"),
            Some(vec![
                Ime::DeleteSurrounding {
                    before: 4,
                    after: 0
                },
                Ime::Commit("the".into())
            ])
        );
        assert_eq!(
            run("at teh end", (6, 6), (3, 6), "the"),
            Some(("at the end".into(), 6, None))
        );
        // A range around the caret, deleted.
        assert_eq!(
            run("abcdef", (3, 3), (1, 5), ""),
            Some(("af".into(), 1, None))
        );
        // A selection and more around it, replaced: the commit takes the
        // selection.
        assert_eq!(
            run("ab[SEL]cd", (3, 6), (1, 7), "x"),
            Some(("axcd".into(), 2, None))
        );
        // The selection alone: only the commit.
        assert_eq!(
            replace_events((3, 6), (3, 6), "x"),
            Some(vec![Ime::Commit("x".into())])
        );
        // Deleted, with nothing to commit: the selection goes too.
        assert_eq!(
            run("ab[SEL]cd", (3, 6), (1, 7), ""),
            Some(("acd".into(), 1, None))
        );
        assert_eq!(
            run("ab[SEL]cd", (3, 6), (3, 6), ""),
            Some(("ab[]cd".into(), 3, None))
        );
        // Ranges away from the caret, or over part of the selection.
        assert_eq!(replace_events((5, 5), (0, 3), "x"), None);
        assert_eq!(replace_events((5, 5), (6, 8), "x"), None);
        assert_eq!(replace_events((3, 6), (4, 8), "x"), None);
    }
}
