//! Android's `InputConnection` model of a text field, on top of Stipple's.
//!
//! An Android input method edits an *editable*: one string with a selection
//! and, while composing, a composing region inside it, addressed in UTF-16
//! units. Stipple's text fields keep their text and a separate preedit at the
//! caret ([`Ime::Preedit`]), addressed in bytes, and tell the backend what they
//! hold through [`ImeState`]. [`Editor`] keeps the editable the input method
//! believes in (the field's last known text with the composition inserted at
//! the selection), answers its queries from it, and turns its edits into
//! [`Ime`] events for the field, updating itself at once so the next query
//! sees the edit before the field has even run.
//!
//! Host-testable logic; the JNI side is `backend::android::ime`.

use crate::platform::event::Ime;
use crate::platform::window::ImeState;

/// The `TextUtils.CAP_MODE_*` bits [`Editor::caps_mode`] answers with.
pub(crate) const CAP_MODE_CHARACTERS: i32 = 0x1000;
pub(crate) const CAP_MODE_WORDS: i32 = 0x2000;
pub(crate) const CAP_MODE_SENTENCES: i32 = 0x4000;

/// What the backend must tell the input method after the field changed (see
/// [`Editor::sync`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sync {
    /// Nothing it doesn't know.
    Unchanged,
    /// The selection moved, or the text changed under the input method:
    /// `InputMethodManager.updateSelection`.
    Selection,
    /// A field gained focus: `InputMethodManager.restartInput`.
    Restart,
}

/// The editable an input method sees. See the [module docs](self).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Editor {
    /// The field's text, without the composition.
    text: String,
    /// The caret and the other end of the selection, as byte indices.
    cursor: usize,
    anchor: usize,
    /// The composition in progress, at the selection.
    composing: String,
    /// Anchor and caret in the preedit, in UTF-8 bytes. The committed
    /// selection stays in place until the preedit is committed.
    preedit_selection: (usize, usize),
    /// A keyboard can mark existing text for replacement without typing.
    /// Leave it in the field until the keyboard actually replaces it.
    region: Option<(usize, usize)>,
    /// Edits sent to the field and not yet handled by it.
    in_flight: u32,
    /// Keys went to the field since it last said what it holds, so the text
    /// here may be behind it: a caret position the input method computed from
    /// it can't be trusted until the next [`sync`](Self::sync).
    stale: bool,
    /// Whether a text field has focus.
    focused: bool,
}

/// The UTF-16 length of `s`.
fn len16(s: &str) -> usize {
    s.encode_utf16().count()
}

/// The last `units` UTF-16 units of `s`, whole characters only.
fn tail16(s: &str, units: usize) -> &str {
    let mut n = 0;
    let mut start = s.len();
    for (i, c) in s.char_indices().rev() {
        if n + c.len_utf16() > units {
            break;
        }
        n += c.len_utf16();
        start = i;
    }
    &s[start..]
}

/// The first `units` UTF-16 units of `s`, whole characters only.
fn head16(s: &str, units: usize) -> &str {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        if n + c.len_utf16() > units {
            return &s[..i];
        }
        n += c.len_utf16();
    }
    s
}

impl Editor {
    /// No field: what [`Default`] gives, as a constant.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub(crate) const EMPTY: Editor = Editor {
        text: String::new(),
        cursor: 0,
        anchor: 0,
        composing: String::new(),
        preedit_selection: (0, 0),
        region: None,
        in_flight: 0,
        stale: false,
        focused: false,
    };

    /// Whether a text field (one that shares its text) has focus.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub(crate) fn is_focused(&self) -> bool {
        self.focused
    }

    /// The selection, as byte indices `(start, end)` into the field's text.
    fn selection(&self) -> (usize, usize) {
        (self.cursor.min(self.anchor), self.cursor.max(self.anchor))
    }

    fn preedit_range(&self) -> (usize, usize) {
        let (a, b) = self.preedit_selection;
        (a.min(b), a.max(b))
    }

    /// The whole editable, as the input method sees it.
    fn editable(&self) -> String {
        if !self.is_composing() {
            return self.text.clone();
        }
        let (s, e) = self.selection();
        [&self.text[..s], &self.composing, &self.text[e..]].concat()
    }

    /// The selection in the editable, in UTF-16 units. Android keeps the
    /// anchor first even for a selection extended towards the start.
    pub(crate) fn selection16(&self) -> (i32, i32) {
        if self.is_composing() {
            let start = len16(&self.text[..self.selection().0]);
            let offset = |i| (start + len16(&self.composing[..i])) as i32;
            let (a, b) = self.preedit_selection;
            (offset(a), offset(b))
        } else {
            (
                len16(&self.text[..self.anchor]) as i32,
                len16(&self.text[..self.cursor]) as i32,
            )
        }
    }

    /// The composing region in the editable, in UTF-16 units, or `(-1, -1)`.
    pub(crate) fn composing16(&self) -> (i32, i32) {
        if let Some((start, end)) = self.region {
            return (
                len16(&self.text[..start]) as i32,
                len16(&self.text[..end]) as i32,
            );
        }
        if self.composing.is_empty() {
            return (-1, -1);
        }
        let start = len16(&self.text[..self.selection().0]) as i32;
        (start, start + len16(&self.composing) as i32)
    }

    /// Whether a new preedit is in progress.
    pub(crate) fn is_composing(&self) -> bool {
        !self.composing.is_empty()
    }

    /// `getTextBeforeCursor`: up to `n` UTF-16 units before the selection.
    pub(crate) fn text_before(&self, n: usize) -> String {
        // Only visit the requested suffix, even in a very large field.
        // If the limit splits a surrogate pair, stop at that character.
        let marked = &self.composing[..self.preedit_range().0];
        let tail = tail16(marked, n);
        if tail.len() < marked.len() {
            return tail.to_string();
        }
        let before = tail16(&self.text[..self.selection().0], n - len16(tail));
        [before, tail].concat()
    }

    /// `getTextAfterCursor`: up to `n` UTF-16 units after the selection.
    pub(crate) fn text_after(&self, n: usize) -> String {
        let marked = &self.composing[self.preedit_range().1..];
        let head = head16(marked, n);
        if head.len() < marked.len() {
            return head.to_string();
        }
        let after = head16(&self.text[self.selection().1..], n - len16(head));
        [head, after].concat()
    }

    /// `getSelectedText`: the selection, or `None` when it's empty.
    pub(crate) fn selected(&self) -> Option<String> {
        let (s, e) = if self.is_composing() {
            self.preedit_range()
        } else {
            self.selection()
        };
        let text = if self.is_composing() {
            &self.composing
        } else {
            &self.text
        };
        (s != e).then(|| text[s..e].to_string())
    }

    /// `getCursorCapsMode`: words start after whitespace, sentences
    /// after a sentence terminator and whitespace, or at the start.
    pub(crate) fn caps_mode(&self, req: i32) -> i32 {
        let mut before = self.composing[..self.preedit_range().0]
            .chars()
            .rev()
            .chain(self.text[..self.selection().0].chars().rev());
        let mut mode = req & CAP_MODE_CHARACTERS;
        if before.next().is_none_or(char::is_whitespace) {
            mode |= req & CAP_MODE_WORDS;
            if matches!(
                before.find(|c| !c.is_whitespace()),
                None | Some('.' | '!' | '?')
            ) {
                mode |= req & CAP_MODE_SENTENCES;
            }
        }
        mode
    }

    /// Note `events` as sent to the field, and return them.
    fn send(&mut self, events: Vec<Ime>) -> Vec<Ime> {
        self.in_flight += events.len() as u32;
        events
    }

    /// The field is handling one of the events sent. Call it before
    /// delivering the event, so a [`sync`](Self::sync) it causes counts it.
    pub(crate) fn handled(&mut self) {
        self.in_flight = self.in_flight.saturating_sub(1);
    }

    /// A key (typed, not from the input method) is about to reach the field:
    /// end the composition first, as Android's own fields do, and distrust
    /// positions until the field reports its text again. Returns the edit
    /// that ends the composition, already counted as handled.
    pub(crate) fn key_typed(&mut self) -> Vec<Ime> {
        let edits = self.finish_composing();
        self.in_flight = self.in_flight.saturating_sub(edits.len() as u32);
        if self.focused {
            self.stale = true;
        }
        edits
    }

    /// The app handles a key synchronously. When the key changed nothing
    /// (Shift, or an arrow at the end), it won't send another ImeState.
    pub(crate) fn key_handled(&mut self) {
        self.stale = false;
    }

    /// Replace the selection (or the composition) with `text`, the caret
    /// after it.
    fn replace(&mut self, text: &str) {
        let (s, e) = self.selection();
        self.text.replace_range(s..e, text);
        self.cursor = s + text.len();
        self.anchor = self.cursor;
        self.composing.clear();
        self.preedit_selection = (0, 0);
    }

    /// A replacement targets the composing region, even if the selection
    /// is elsewhere. The field needs a selection only when the edit lands.
    fn select_region(&mut self, edits: &mut Vec<Ime>) {
        if let Some((anchor, caret)) = self.region.take() {
            self.anchor = anchor;
            self.cursor = caret;
            edits.push(Ime::SetSelection { anchor, caret });
        }
    }

    /// Android measures positive cursor positions from the end of the
    /// replacement (1 means immediately after it), and zero or negative
    /// positions from its start. Counts are UTF-16 units.
    pub(crate) fn replace_from_ime(
        &mut self,
        text: &str,
        cursor: i32,
        composing: bool,
    ) -> Vec<Ime> {
        let at = self.region.unwrap_or_else(|| self.selection()).0;
        let target = (cursor != 1).then(|| {
            let start = len16(&self.text[..at]);
            if cursor > 0 {
                start
                    .saturating_add(len16(text))
                    .saturating_add((cursor - 1) as usize)
            } else {
                start.saturating_sub(cursor.unsigned_abs() as usize)
            }
        });
        let mut edits = if composing {
            self.set_composing(text)
        } else {
            self.commit(text)
        };
        if let Some(pos) = target
            && let Some(moved) = self.set_selection(pos, pos)
        {
            edits.extend(moved);
        }
        edits
    }

    /// `commitText`: `text` replaces the composition, or the selection.
    pub(crate) fn commit(&mut self, text: &str) -> Vec<Ime> {
        if text.is_empty() && (self.region.is_some() || self.anchor != self.cursor) {
            // An empty insert can be ignored by a rich editor. Delete the
            // marked word explicitly instead.
            let (lo, hi) = self.region.take().unwrap_or_else(|| self.selection());
            self.anchor = lo;
            self.cursor = hi;
            self.replace("");
            return self.send(vec![
                Ime::SetSelection {
                    anchor: lo,
                    caret: lo,
                },
                Ime::DeleteSurrounding {
                    before: 0,
                    after: hi - lo,
                },
            ]);
        }
        let mut edits = Vec::new();
        self.select_region(&mut edits);
        self.replace(text);
        edits.push(Ime::Commit(text.to_string()));
        self.send(edits)
    }

    /// `setComposingText`: `text` is the composition now (empty ends it).
    pub(crate) fn set_composing(&mut self, text: &str) -> Vec<Ime> {
        if text.is_empty() && (self.region.is_some() || self.anchor != self.cursor) {
            return self.commit("");
        }
        if let Some((a, b)) = self.region
            && &self.text[a..b] == text
        {
            // Re-marking a word unchanged must not take it out of the
            // committed text. It would be lost if focus left now.
            return self.move_selection(b, b);
        }
        if text == self.composing && self.preedit_selection == (text.len(), text.len()) {
            return Vec::new();
        }
        let mut edits = Vec::new();
        self.select_region(&mut edits);
        // EditBuffer drops the selection when composition begins. Mirror
        // that edit here too, or sync will see unexpected text and discard
        // the composition before the next update.
        if self.cursor != self.anchor {
            self.replace("");
        }
        self.composing = text.to_string();
        self.preedit_selection = (text.len(), text.len());
        let cursor = (!text.is_empty()).then_some((text.len(), text.len()));
        edits.push(Ime::Preedit {
            text: text.to_string(),
            cursor,
        });
        self.send(edits)
    }

    /// `finishComposingText`: the composition becomes part of the text.
    pub(crate) fn finish_composing(&mut self) -> Vec<Ime> {
        self.region = None;
        if self.composing.is_empty() {
            return Vec::new();
        }
        let start = self.selection().0;
        let (anchor, caret) = self.preedit_selection;
        let text = std::mem::take(&mut self.composing);
        self.replace(&text);
        let mut edits = self.send(vec![Ime::Commit(text)]);
        edits.extend(self.move_selection(start + anchor, start + caret));
        edits
    }

    /// BaseInputConnection counts past both the selection and any
    /// composing span, even when the two do not coincide.
    fn protected_range(&self) -> (usize, usize) {
        let (s, e) = self.selection();
        self.region.map_or((s, e), |(a, b)| (a.min(s), b.max(e)))
    }

    /// Delete `before` bytes before the selection and `after` bytes after it.
    fn delete_bytes(&mut self, before: usize, after: usize) -> Vec<Ime> {
        if before == 0 && after == 0 {
            return Vec::new();
        }
        let (s, e) = self.protected_range();
        self.text.replace_range(e..e + after, "");
        self.text.replace_range(s - before..s, "");
        self.cursor -= before;
        self.anchor -= before;
        let delete = Ime::DeleteSurrounding { before, after };
        if let Some((a, b)) = self.region {
            self.region = Some((a - before, b - before));
            return self.send(vec![
                Ime::SetSelection {
                    anchor: s,
                    caret: e,
                },
                delete,
                Ime::SetSelection {
                    anchor: self.anchor,
                    caret: self.cursor,
                },
            ]);
        }
        self.send(vec![delete])
    }

    /// `deleteSurroundingText`: delete `before` UTF-16 units before the
    /// selection and `after` after it (the composition stays).
    ///
    /// The request is honoured as counted, not widened to grapheme
    /// clusters: Android's own fields (`BaseInputConnection`, so `TextView`)
    /// delete exactly the code units asked for, and the keyboard goes on
    /// from what it believes the text to be (it works out itself how much a
    /// Backspace takes of an emoji sequence, and may well mean to take one
    /// code point from a cluster). The exception is a surrogate pair, which
    /// `TextView` would cut (leaving a lone surrogate, as the documentation
    /// warns keyboards) and UTF-8 text can't: a pair the count reaches only
    /// half of stays whole, and nothing past it is deleted.
    pub(crate) fn delete_surrounding(&mut self, before: usize, after: usize) -> Vec<Ime> {
        let (s, e) = self.protected_range();
        let head = &self.text[..s];
        let b = head.len() - tail16(head, before).len();
        let a = head16(&self.text[e..], after).len();
        self.delete_bytes(head.len() - b, a)
    }

    /// `deleteSurroundingTextInCodePoints`: the same, in code points, as
    /// the platform counts them (`BaseInputConnection` walks code points,
    /// not clusters): two code points before a family emoji's end are its
    /// last person and the joiner, which is what the keyboard asked for.
    pub(crate) fn delete_surrounding_chars(&mut self, before: usize, after: usize) -> Vec<Ime> {
        let (s, e) = self.protected_range();
        let b: usize = self.text[..s]
            .chars()
            .rev()
            .take(before)
            .map(char::len_utf8)
            .sum();
        let a: usize = self.text[e..].chars().take(after).map(char::len_utf8).sum();
        self.delete_bytes(b, a)
    }

    /// Mark an existing word for recomposition. Gboard does this even
    /// after a hardware keystroke. Merely marking a word must not remove
    /// it from the app or move the caret, and finishing it is a no-op.
    pub(crate) fn set_composing_region(&mut self, start: usize, end: usize) -> (Vec<Ime>, bool) {
        if !self.focused || self.stale {
            return (vec![], false);
        }
        // After deleting an emoji, Gboard can mark the preceding word
        // and then repeat the request with offsets from before deletion.
        // Validate against the current editable before touching the mark.
        // Clipping the stale range to the end would clear the valid one.
        let composing = self.is_composing().then(|| self.editable());
        let text = composing.as_deref().unwrap_or(&self.text);
        let endpoint = |units| {
            let at = super::input::utf16_to_byte(text, units);
            (len16(&text[..at]) == units && crate::render::grapheme::is_boundary(text, at))
                .then_some(at)
        };
        let (Some(a), Some(b)) = (endpoint(start), endpoint(end)) else {
            return (vec![], false);
        };
        let edits = self.finish_composing();
        self.region = (a != b).then_some((a.min(b), a.max(b)));
        (edits, true)
    }

    /// Select the requested UTF-16 range in one edit. Synthesized arrow
    /// keys would step by visual grapheme, which can skip several code
    /// points or move the opposite way in right-to-left text.
    pub(crate) fn set_selection(&mut self, start: usize, end: usize) -> Option<Vec<Ime>> {
        if !self.focused || self.stale {
            return None;
        }
        use super::input::selection_from_utf16;
        if !self.is_composing() {
            let (anchor, caret) = selection_from_utf16(&self.text, start, end);
            return Some(self.move_selection(anchor, caret));
        }
        let base = self.selection().0;
        let first = len16(&self.text[..base]);
        let span = first..=first + len16(&self.composing);
        if span.contains(&start) && span.contains(&end) {
            let cursor = selection_from_utf16(&self.composing, start - first, end - first);
            if self.preedit_selection == cursor {
                return Some(vec![]);
            }
            self.preedit_selection = cursor;
            return Some(self.send(vec![Ime::Preedit {
                text: self.composing.clone(),
                cursor: Some(cursor),
            }]));
        }

        // A preedit can only render a selection inside its own span.
        // Materialize it and mark the same bytes for replacement. Android
        // can now move anywhere and the next commit still replaces the
        // marked word, even when the selection no longer touches it.
        let text = std::mem::take(&mut self.composing);
        self.replace(&text);
        self.region = Some((base, base + text.len()));
        let (anchor, caret) = selection_from_utf16(&self.text, start, end);
        let mut edits = self.send(vec![Ime::Commit(text)]);
        edits.extend(self.move_selection(anchor, caret));
        Some(edits)
    }

    fn move_selection(&mut self, anchor: usize, caret: usize) -> Vec<Ime> {
        if (self.anchor, self.cursor) == (anchor, caret) {
            return Vec::new();
        }
        self.anchor = anchor;
        self.cursor = caret;
        self.send(vec![Ime::SetSelection { anchor, caret }])
    }

    /// The field told the backend what it holds now (`None`: no text field
    /// has focus, or one that keeps its text from the input method). Adopts
    /// it, and says what the input method must hear. While edits are on the
    /// way to the field, its state is older than this editor's and is
    /// ignored.
    pub(crate) fn sync(&mut self, state: Option<&ImeState>) -> Sync {
        let Some(state) = state else {
            let had = *self != Editor::default();
            *self = Editor::default();
            return if had { Sync::Restart } else { Sync::Unchanged };
        };
        if self.in_flight > 0 {
            return Sync::Unchanged;
        }
        self.stale = false;
        // A field that gains focus is new to the input method; one whose text
        // changed under it (a key typed, the app's own edit) only needs to
        // hear where the selection is now, as Android's own fields do.
        let gained = !self.focused;
        let text_changed = state.surrounding != self.text;
        self.focused = true;
        let cursor = state.surrounding.floor_char_boundary(state.cursor);
        let anchor = state.surrounding.floor_char_boundary(state.anchor);
        let selection_changed = cursor != self.cursor || anchor != self.anchor;
        // A length-limited field previews a replacement over its selection
        // until the commit fits. It and a field that already deleted the
        // selection have the same editable as far as Android is concerned.
        let (lo, hi) = (cursor.min(anchor), cursor.max(anchor));
        let held = self.is_composing()
            && lo < hi
            && self.selection() == (lo, lo)
            && state.surrounding[..lo] == self.text[..lo]
            && state.surrounding[hi..] == self.text[lo..];
        if text_changed {
            self.text.clone_from(&state.surrounding);
        }
        self.cursor = cursor;
        self.anchor = anchor;
        if held {
            return Sync::Unchanged;
        }
        if text_changed || selection_changed {
            self.region = None;
        }
        if text_changed {
            self.composing.clear();
            self.preedit_selection = (0, 0);
        }
        if gained {
            Sync::Restart
        } else if text_changed || selection_changed {
            Sync::Selection
        } else {
            Sync::Unchanged
        }
    }
}

/// Android's cursor update modes. API 33 added a separate filter argument,
/// while some input methods put the filter bits in the mode itself.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CursorUpdates {
    pub(crate) immediate: bool,
    pub(crate) monitor: bool,
}

impl CursorUpdates {
    pub(crate) fn request(mode: i32, filter: i32) -> Option<Self> {
        const IMMEDIATE: i32 = 1;
        const MONITOR: i32 = 2;
        const INSERTION_MARKER: i32 = 16;
        if mode & !(IMMEDIATE | MONITOR | INSERTION_MARKER) != 0 || filter & !INSERTION_MARKER != 0
        {
            return None;
        }
        Some(Self {
            immediate: mode & IMMEDIATE != 0,
            monitor: mode & MONITOR != 0,
        })
    }
}

/// The parts of CursorAnchorInfo the keyboard reads from the editable.
pub(crate) struct CursorSnapshot {
    pub(crate) selection: (i32, i32),
    pub(crate) composition: Option<(i32, String)>,
    pub(crate) marker: (crate::geometry::Rect, f64, bool),
}

impl Editor {
    pub(crate) fn cursor_snapshot(
        &self,
        geometry: &crate::core::ImeGeometry,
    ) -> Option<CursorSnapshot> {
        if !self.focused {
            return None;
        }
        let (marker, composition) = if self.is_composing() {
            let text = self.editable();
            let caret = self.selection().0 + self.preedit_selection.1;
            let marker = geometry.insertion_marker(&text, caret)?;
            let composition = (self.composing.len() <= 65536)
                .then(|| (self.composing16().0, self.composing.clone()));
            (marker, composition)
        } else {
            let marker = geometry.insertion_marker(&self.text, self.cursor)?;
            let composition = self
                .region
                .filter(|(a, b)| b - a <= 65536)
                .map(|(a, b)| (len16(&self.text[..a]) as i32, self.text[a..b].to_string()));
            (marker, composition)
        };
        Some(CursorSnapshot {
            selection: self.selection16(),
            composition,
            marker,
        })
    }
}

/// A bounded portion of the editable for Android's ExtractedText.
/// All offsets are in UTF-16. The selection is relative to the window.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Extracted {
    pub(crate) text: String,
    pub(crate) start: i32,
    pub(crate) anchor: i32,
    pub(crate) caret: i32,
}

impl Editor {
    /// Keep the selection and as much nearby text as fits. The IME's
    /// length is a hint. Limit even an unrestricted request so a large
    /// document cannot exhaust the Binder transaction buffer.
    pub(crate) fn extracted(&self, hint: i32) -> Option<Extracted> {
        const MAX: usize = 64 * 1024;
        if !self.focused {
            return None;
        }
        let (anchor, caret) = self.selection16();
        let selected = anchor.abs_diff(caret) as usize;
        if selected > MAX {
            return None;
        }
        let limit = if hint <= 0 {
            MAX
        } else {
            (hint as usize).clamp(selected, MAX)
        };
        let remaining = limit - selected;
        let first = anchor.min(caret) as usize;
        let right = self.text_after(remaining - first.min(remaining / 2));
        let left = self.text_before(remaining - len16(&right));
        let start = (first - len16(&left)) as i32;
        let mut text = left;
        if let Some(s) = self.selected() {
            text.push_str(&s);
        }
        text.push_str(&right);
        Some(Extracted {
            text,
            start,
            anchor: anchor - start,
            caret: caret - start,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Rect;

    fn state(text: &str, cursor: usize) -> ImeState {
        ImeState {
            geometry: None,
            cursor_area: Rect::from_xywh(0.0, 0.0, 2.0, 10.0),
            surrounding: text.to_string(),
            cursor,
            anchor: cursor,
        }
    }

    fn editor(text: &str, cursor: usize) -> Editor {
        let mut e = Editor::default();
        assert_eq!(e.sync(Some(&state(text, cursor))), Sync::Restart);
        e
    }

    #[test]
    fn cursor_update_requests_support_both_signatures_and_cancellation() {
        for (mode, immediate, monitor) in [
            (0, false, false),
            (1, true, false),
            (2, false, true),
            (3, true, true),
        ] {
            let expected = Some(CursorUpdates { immediate, monitor });
            assert_eq!(CursorUpdates::request(mode, 0), expected);
            assert_eq!(CursorUpdates::request(mode | 16, 0), expected);
            assert_eq!(CursorUpdates::request(mode, 16), expected);
        }
        for invalid in [-1, i32::MIN, 4, 8, 24, 32, 64] {
            assert_eq!(CursorUpdates::request(invalid, 0), None);
            assert_eq!(CursorUpdates::request(1, invalid), None);
        }
        assert_eq!(CursorUpdates::request(2, 1), None);
    }

    #[test]
    fn utf16_helpers_count_surrogate_pairs() {
        use crate::platform::input::utf16_to_byte;
        let s = "a🎉b";
        assert_eq!(len16(s), 4);
        assert_eq!(utf16_to_byte(s, 1), 1);
        assert_eq!(utf16_to_byte(s, 2), 5, "never inside the pair");
        assert_eq!(utf16_to_byte(s, 3), 5);
        assert_eq!(utf16_to_byte(s, 9), s.len());
        assert_eq!(tail16(s, 2), "b", "a pair that doesn't fit is left out");
        assert_eq!(tail16(s, 3), "🎉b");
        assert_eq!(head16(s, 2), "a");
        assert_eq!(head16(s, 3), "a🎉");
    }

    #[test]
    fn composing_then_committing() {
        let mut e = editor("ab", 1);
        assert_eq!(
            e.set_composing("に"),
            [Ime::Preedit {
                text: "に".into(),
                cursor: Some((3, 3))
            }]
        );
        assert_eq!(e.editable(), "aにb");
        assert_eq!(e.composing16(), (1, 2));
        assert_eq!(e.selection16(), (2, 2));
        assert_eq!(e.text_before(10), "aに");
        assert_eq!(e.text_after(10), "b");
        assert_eq!(e.set_composing("に"), [], "no change, nothing sent");
        assert_eq!(e.commit("日"), [Ime::Commit("日".into())]);
        assert_eq!(e.editable(), "a日b");
        assert_eq!(e.composing16(), (-1, -1));
        assert_eq!(e.selection16(), (2, 2));
    }

    #[test]
    fn finishing_commits_the_composition() {
        let mut e = editor("", 0);
        e.set_composing("hel");
        assert_eq!(e.finish_composing(), [Ime::Commit("hel".into())]);
        assert_eq!(e.finish_composing(), [], "nothing left to finish");
        assert_eq!(e.editable(), "hel");
        // An empty composition ends it without committing.
        e.set_composing("x");
        assert_eq!(
            e.set_composing(""),
            [Ime::Preedit {
                text: String::new(),
                cursor: None
            }]
        );
        assert_eq!(e.editable(), "hel");
    }

    #[test]
    fn deleting_around_the_caret_counts_utf16_units() {
        let mut e = editor("x🎉y", 5);
        // The emoji is two UTF-16 units, four bytes.
        assert_eq!(
            e.delete_surrounding(2, 1),
            [Ime::DeleteSurrounding {
                before: 4,
                after: 1
            }]
        );
        assert_eq!(e.editable(), "x");
        assert_eq!(e.selection16(), (1, 1));
        let mut e = editor("é🎉", 6);
        assert_eq!(
            e.delete_surrounding_chars(2, 0),
            [Ime::DeleteSurrounding {
                before: 6,
                after: 0
            }]
        );
        assert_eq!(e.editable(), "");
        assert_eq!(e.delete_surrounding(3, 3), [], "nothing to delete");
    }

    /// `deleteSurroundingText` is around the selection, which stays
    /// selected; the field's buffer does the same with the event, so the
    /// two stay in step whichever end the caret is at.
    #[test]
    fn deleting_around_a_selection_keeps_it_here_and_in_the_field() {
        use crate::core::KeyInput;
        for (cursor, anchor) in [(6, 3), (3, 6)] {
            let mut e = Editor::default();
            e.sync(Some(&ImeState {
                anchor,
                ..state("ab[SEL]cd", cursor)
            }));
            let mut field = crate::widgets::EditBuffer::from_text("ab[SEL]cd");
            field.set_selection(anchor, cursor);
            let events = e.delete_surrounding(2, 1);
            assert_eq!(
                events,
                [Ime::DeleteSurrounding {
                    before: 2,
                    after: 1
                }]
            );
            for ev in events {
                let Ime::DeleteSurrounding { before, after } = ev else {
                    unreachable!()
                };
                field.apply(&KeyInput::DeleteSurrounding { before, after });
            }
            assert_eq!(e.editable(), "aSELcd");
            assert_eq!(e.selection16(), (anchor as i32 - 2, cursor as i32 - 2));
            assert_eq!(field.text(), e.editable());
            assert_eq!(field.selection(), Some((1, 4)));
            assert_eq!(field.caret(), e.cursor);
            // The commit that follows replaces the selection in both.
            e.commit("x");
            field.apply(&KeyInput::Text("x".into()));
            assert_eq!((field.text(), field.caret()), ("axcd", e.cursor));
            assert_eq!(e.editable(), "axcd");
        }
    }

    /// What the keyboard counts is what goes: clusters aren't widened to
    /// (Android's own fields don't), and a surrogate pair is never cut.
    #[test]
    fn deleting_around_the_caret_honours_the_count_but_keeps_pairs_whole() {
        // A family: man, joiner, woman (5 UTF-16 units, 11 bytes).
        let family = "\u{1F468}\u{200D}\u{1F469}";
        let text = format!("a{family}b");
        // Three units before the caret: the woman and the joiner, though
        // they are part of one cluster with the man.
        let mut e = editor(&text, 1 + family.len());
        assert_eq!(
            e.delete_surrounding(3, 0),
            [Ime::DeleteSurrounding {
                before: 7,
                after: 0
            }]
        );
        assert_eq!(e.text, "a\u{1F468}b");
        // One unit is half of the man: he stays, whole.
        assert_eq!(e.delete_surrounding(1, 0), []);
        assert_eq!(e.text, "a\u{1F468}b");
        // And after the caret the same.
        let mut e = editor(&text, 1);
        assert_eq!(e.delete_surrounding(0, 1), []);
        assert_eq!(
            e.delete_surrounding(0, 3),
            [Ime::DeleteSurrounding {
                before: 0,
                after: 7
            }]
        );
        assert_eq!(e.text, "a\u{1F469}b");
        // In code points: two of the family's three.
        let mut e = editor(&text, 1 + family.len());
        assert_eq!(
            e.delete_surrounding_chars(2, 0),
            [Ime::DeleteSurrounding {
                before: 7,
                after: 0
            }]
        );
        assert_eq!(e.text, "a\u{1F468}b");
    }

    #[test]
    fn marking_existing_text_does_not_edit_the_field_until_replaced() {
        let mut e = editor("one two", 7);
        assert_eq!(e.set_composing_region(3, 0), (vec![], true));
        assert_eq!(e.composing16(), (0, 3));
        assert_eq!(e.selection16(), (7, 7));
        assert_eq!(e.editable(), "one two");
        assert!(e.finish_composing().is_empty());
        assert_eq!(e.composing16(), (-1, -1));
        e.set_composing("x");
        assert_eq!(
            e.set_composing_region(0, 3),
            (vec![Ime::Commit("x".into())], true)
        );
        assert_eq!(
            e.commit("1"),
            [
                Ime::SetSelection {
                    anchor: 0,
                    caret: 3
                },
                Ime::Commit("1".into())
            ]
        );
        assert_eq!(e.editable(), "1 twox");
    }

    #[test]
    fn gboard_backspaces_a_joined_emoji_then_recomposes_the_previous_word() {
        let text = "Cafe\u{301}👩‍🚒";
        let mut e = editor(text, text.len());
        e.delete_surrounding(5, 0);
        assert_eq!(e.set_composing_region(0, 5), (vec![], true));
        e.handled();
        assert_eq!(e.sync(Some(&state("Cafe\u{301}", 6))), Sync::Unchanged);
        // A second, stale request on the API 34 emulator used the old
        // caret (10) twice. Keep the mark on the surviving word.
        for _ in 0..2 {
            assert_eq!(e.set_composing_region(5, 10), (vec![], false));
        }
        assert_eq!(e.composing16(), (0, 5));
        assert_eq!(
            e.set_composing("Caf"),
            [
                Ime::SetSelection {
                    anchor: 0,
                    caret: 6
                },
                Ime::Preedit {
                    text: "Caf".into(),
                    cursor: Some((3, 3))
                },
            ]
        );
        assert_eq!(e.editable(), "Caf");
        assert_eq!(e.set_composing_region(7, 10), (vec![], false));
        assert_eq!(e.composing16(), (0, 3));
        e.set_composing("Ca");
        e.finish_composing();
        assert_eq!(e.editable(), "Ca");
    }

    #[test]
    fn a_partial_surrogate_cannot_move_a_composing_mark() {
        let mut e = editor("a🎉", 5);
        assert_eq!(e.set_composing_region(1, 3), (vec![], true));
        assert_eq!(e.set_composing_region(2, 3), (vec![], false));
        assert_eq!(e.composing16(), (1, 3));
        assert_eq!(e.set_composing_region(3, 3), (vec![], true));
        assert_eq!(e.composing16(), (-1, -1));
    }

    #[test]
    fn a_region_moves_with_deletions_and_expires_on_an_outside_edit() {
        let mut e = editor("x[abc]y", 3);
        e.set_composing_region(2, 5);
        assert_eq!(
            e.delete_surrounding(1, 1),
            [
                Ime::SetSelection {
                    anchor: 2,
                    caret: 5
                },
                Ime::DeleteSurrounding {
                    before: 1,
                    after: 1
                },
                Ime::SetSelection {
                    anchor: 2,
                    caret: 2
                },
            ]
        );
        assert_eq!(e.editable(), "xabcy");
        assert_eq!(e.composing16(), (1, 4));
        for _ in 0..3 {
            e.handled();
        }
        e.sync(Some(&state("new", 3)));
        assert_eq!(e.composing16(), (-1, -1));
        e.set_composing_region(0, 3);
        assert_eq!(
            e.set_composing(""),
            [
                Ime::SetSelection {
                    anchor: 0,
                    caret: 0
                },
                Ime::DeleteSurrounding {
                    before: 0,
                    after: 3
                },
            ]
        );
        assert_eq!(e.editable(), "");
    }

    #[test]
    fn unchanged_and_partial_regions_leave_the_field_intact() {
        let text = "Cafe\u{301}";
        let mut e = editor(text, text.len());
        e.key_typed();
        e.key_handled();
        assert_eq!(e.set_composing_region(0, 4), (vec![], false));
        assert_eq!(e.set_composing_region(0, 5), (vec![], true));
        assert!(e.set_composing(text).is_empty());
        assert_eq!(e.text, text);
        assert_eq!(e.composing16(), (0, 5));
        e.finish_composing();
        e.set_selection(5, 3).unwrap();
        assert_eq!(e.selection16(), (5, 3));
        assert_eq!(
            e.set_composing(""),
            [
                Ime::SetSelection {
                    anchor: 3,
                    caret: 3
                },
                Ime::DeleteSurrounding {
                    before: 0,
                    after: 3
                },
            ]
        );
        assert_eq!(e.editable(), "Caf");
    }

    #[test]
    fn typed_keys_end_the_composition_and_hold_positions_until_synced() {
        let mut e = editor("ab", 2);
        e.set_composing("c");
        e.handled();
        assert_eq!(e.key_typed(), [Ime::Commit("c".into())]);
        assert_eq!(e.editable(), "abc");
        // The field took a key the editor hasn't seen: a caret position
        // computed from the old text isn't trusted.
        assert_eq!(e.set_selection(0, 0), None);
        assert_eq!(e.sync(Some(&state("abcd", 4))), Sync::Selection);
        assert_eq!(
            e.set_selection(0, 0).unwrap(),
            [Ime::SetSelection {
                anchor: 0,
                caret: 0
            }]
        );
        // Without a field, keys don't make anything stale.
        let mut e = Editor::default();
        assert_eq!(e.key_typed(), []);
        assert!(!e.stale);
    }

    #[test]
    fn keyboard_selections_are_absolute_and_snap_to_cluster_edges() {
        let text = "a👩‍🚒e\u{301}z";
        let mut e = editor(text, text.len());
        // Inside the join and inside the accented letter.
        let end = "a👩‍🚒".len();
        assert_eq!(
            e.set_selection(3, 7).unwrap(),
            [Ime::SetSelection {
                anchor: 1,
                caret: end
            }]
        );
        assert_eq!(e.selection16(), (1, 6));
        assert_eq!(e.selected().as_deref(), Some("👩‍🚒"));
        // The next edit can arrive before the field echoes the first.
        assert_eq!(
            e.set_selection(8, 6).unwrap(),
            [Ime::SetSelection {
                anchor: end + 3,
                caret: end
            }]
        );
        e.handled();
        assert_eq!(e.sync(Some(&state(text, 1))), Sync::Unchanged);
        assert_eq!(e.selected().as_deref(), Some("e\u{301}"));
        assert_eq!(
            e.set_selection(1, 1).unwrap(),
            [Ime::SetSelection {
                anchor: 1,
                caret: 1
            }]
        );
        assert_eq!(e.selection16(), (1, 1));
        assert_eq!(e.set_selection(1, 1), Some(vec![]));
    }

    #[test]
    fn composing_over_a_selection_survives_the_fields_reply() {
        let mut e = editor("a👩‍🚒z", 1);
        e.set_selection(1, 6).unwrap();
        e.handled();
        e.set_composing("に");
        e.handled();
        assert_eq!(e.sync(Some(&state("az", 1))), Sync::Unchanged);
        assert_eq!(e.editable(), "aにz");
        assert!(e.set_selection(0, 0).is_some());
        assert_eq!(e.composing16(), (1, 2));
        e.commit("日");
        assert_eq!(e.editable(), "a日z");
    }

    #[test]
    fn selection_moves_inside_the_preedit_and_survives_finish() {
        let mut e = editor("ab", 1);
        e.set_composing("日🎉X");
        assert_eq!(
            e.set_selection(4, 2),
            Some(vec![Ime::Preedit {
                text: "日🎉X".into(),
                cursor: Some((7, 3)),
            }])
        );
        assert_eq!(e.selection16(), (4, 2));
        assert_eq!(e.composing16(), (1, 5));
        assert_eq!(e.text_before(2), "a日");
        assert_eq!(e.selected().as_deref(), Some("🎉"));
        assert_eq!(e.text_after(2), "Xb");
        assert_eq!(e.set_selection(4, 2), Some(vec![]));
        assert_eq!(
            e.finish_composing(),
            [
                Ime::Commit("日🎉X".into()),
                Ime::SetSelection {
                    anchor: 8,
                    caret: 4
                }
            ]
        );
        assert_eq!(e.composing16(), (-1, -1));
        assert_eq!(e.selection16(), (4, 2));
        assert_eq!(e.selected().as_deref(), Some("🎉"));
        assert_eq!(e.editable(), "a日🎉Xb");
    }

    #[test]
    fn moving_outside_the_preedit_retains_its_replacement_range() {
        let mut e = editor("left right", 4);
        e.set_composing("🎉");
        assert_eq!(
            e.set_selection(7, 2),
            Some(vec![
                Ime::Commit("🎉".into()),
                Ime::SetSelection {
                    anchor: 9,
                    caret: 2
                }
            ])
        );
        assert_eq!(e.composing16(), (4, 6));
        assert_eq!(e.selection16(), (7, 2));
        assert_eq!(e.selected().unwrap(), "ft🎉 ");
        assert_eq!(
            e.commit("!"),
            [
                Ime::SetSelection {
                    anchor: 4,
                    caret: 8
                },
                Ime::Commit("!".into())
            ]
        );
        assert_eq!(e.editable(), "left! right");
    }

    #[test]
    fn replacement_positions_are_relative_to_the_correct_end_in_utf16() {
        let mut e = editor("a🎉bc", 5);
        e.replace_from_ime("に", 0, true);
        assert_eq!(e.selection16(), (3, 3));
        assert_eq!(e.text_after(2), "にb");
        e.replace_from_ime("に", 1, true);
        assert_eq!(e.selection16(), (4, 4));
        e.replace_from_ime("🎉", 2, false);
        assert_eq!(e.selection16(), (6, 6));
        assert_eq!(e.editable(), "a🎉🎉bc");
        e.replace_from_ime("!", -1, false);
        assert_eq!(e.selection16(), (5, 5));
        e.replace_from_ime("?", i32::MIN, false);
        assert_eq!(e.selection16(), (0, 0));
        e.replace_from_ime("x", i32::MAX, true);
        assert_eq!(e.selection16(), (10, 10));
        assert_eq!(e.composing16(), (0, 1));
        assert_eq!(e.editable(), "xa🎉🎉?b!c");
    }

    #[test]
    fn small_cursor_reads_never_skip_a_surrogate_or_copy_the_wrong_side() {
        let mut e = editor("a🎉x", 1);
        e.set_composing("🎉. 🎉");
        e.set_selection(5, 5).unwrap();
        assert_eq!(e.text_before(3), ". ");
        assert_eq!(e.text_after(1), "");
        assert_eq!(e.text_after(3), "🎉");
        assert_eq!(e.text_after(4), "🎉🎉");
        assert_eq!(e.caps_mode(CAP_MODE_SENTENCES), CAP_MODE_SENTENCES);
        e.set_selection(3, 3).unwrap();
        assert_eq!(e.text_before(1), "");
        assert_eq!(e.text_before(2), "🎉");
        assert_eq!(e.text_before(3), "a🎉");
        assert_eq!(e.caps_mode(CAP_MODE_SENTENCES), 0);
    }

    #[test]
    fn an_uncommitted_preview_can_keep_the_selected_bytes_in_a_limited_field() {
        let mut e = editor("aoldz", 1);
        e.set_selection(1, 4).unwrap();
        e.handled();
        e.set_composing("に");
        e.handled();
        let mut held = state("aoldz", 4);
        held.anchor = 1;
        assert_eq!(e.sync(Some(&held)), Sync::Unchanged);
        assert_eq!(e.editable(), "aにz");
        assert_eq!(e.composing16(), (1, 2));
        e.set_selection(1, 1).unwrap();
        assert_eq!(e.text_after(10), "にz");
        e.commit("日");
        assert_eq!(e.editable(), "a日z");
    }

    #[test]
    fn extracted_text_tracks_composition_and_reversed_selection() {
        let mut e = editor("abcdXYZ", 4);
        e.set_composing("に🎉");
        e.set_selection(7, 5).unwrap();
        assert_eq!(
            e.extracted(6),
            Some(Extracted {
                text: "dに🎉XY".into(),
                start: 3,
                anchor: 4,
                caret: 2,
            })
        );
        assert_eq!(e.extracted(1).unwrap().text, "🎉");
        assert_eq!(e.extracted(0).unwrap().text, "abcdに🎉XYZ");
        e.finish_composing();
        assert_eq!(e.extracted(6).unwrap().text, "dに🎉XY");
    }

    #[test]
    fn extracted_text_is_bounded_and_requires_a_shared_field() {
        assert_eq!(Editor::default().extracted(10), None);
        let text = "a".repeat(100_000);
        let mut e = editor(&text, 0);
        assert_eq!(e.extracted(i32::MAX).unwrap().text.len(), 65536);
        e.set_selection(100_000, 100_000).unwrap();
        let last = e.extracted(8).unwrap();
        assert_eq!(last.start, 99992);
        assert_eq!(last.caret, 8);
        assert_eq!(last.text, "aaaaaaaa");
        e.set_selection(0, 100_000).unwrap();
        assert_eq!(e.extracted(0), None);
        e.sync(None);
        assert_eq!(e.extracted(0), None);
    }

    #[test]
    fn caps_mode_follows_sentences_and_words() {
        let all = CAP_MODE_CHARACTERS | CAP_MODE_WORDS | CAP_MODE_SENTENCES;
        assert_eq!(editor("", 0).caps_mode(all), all, "the start is everything");
        assert_eq!(
            editor("Hi. ", 4).caps_mode(CAP_MODE_SENTENCES),
            CAP_MODE_SENTENCES
        );
        assert_eq!(editor("Hi.", 3).caps_mode(CAP_MODE_SENTENCES), 0);
        assert_eq!(editor("Hi there", 8).caps_mode(CAP_MODE_WORDS), 0);
        assert_eq!(
            editor("Hi there ", 9).caps_mode(CAP_MODE_WORDS | CAP_MODE_SENTENCES),
            CAP_MODE_WORDS
        );
    }

    #[test]
    fn the_fields_state_wins_once_its_edits_are_in() {
        let mut e = editor("", 0);
        e.commit("a");
        e.commit("b");
        assert_eq!(e.editable(), "ab");
        // The field reports having handled only the first so far: stale.
        e.handled();
        assert_eq!(e.sync(Some(&state("a", 1))), Sync::Unchanged);
        assert_eq!(e.editable(), "ab");
        e.handled();
        assert_eq!(e.sync(Some(&state("ab", 2))), Sync::Unchanged);
        // A caret the user moved, then text the app replaced.
        assert_eq!(e.sync(Some(&state("ab", 0))), Sync::Selection);
        assert_eq!(e.sync(Some(&state("xyz", 0))), Sync::Selection);
        assert_eq!(e.editable(), "xyz");
        assert_eq!(e.sync(None), Sync::Restart, "focus left the field");
        assert_eq!(e.sync(None), Sync::Unchanged);
    }
}
