//! The UI Automation bridge's logic that needs no COM: which patterns a
//! node has, what its Name and Value read, where a text range's units start
//! and end, how far a scroll moves, and which events a tree swap raises. The
//! Windows-only provider (`platform::uia`) answers UIA's calls from these;
//! kept apart (and not gated on Windows) so they're unit-tested everywhere.

use crate::platform::access::{A11yChange, A11yNode, A11yRole, A11yScroll, A11yTextRun, changes};

// Property ids (UIAutomationClient.h) the events report.
pub(crate) const NAME: i32 = 30005;
pub(crate) const VALUE_VALUE: i32 = 30045;
pub(crate) const SCROLL_HORIZONTAL_PERCENT: i32 = 30053;
pub(crate) const SCROLL_VERTICAL_PERCENT: i32 = 30055;
pub(crate) const EXPAND_COLLAPSE_STATE: i32 = 30070;
pub(crate) const SELECTION_ITEM_IS_SELECTED: i32 = 30079;
pub(crate) const TOGGLE_STATE: i32 = 30086;
pub(crate) const RANGE_VALUE_VALUE: i32 = 30047;

// Events (UIAutomationClient.h).
pub(crate) const TEXT_SELECTION_CHANGED: i32 = 20014;
pub(crate) const TEXT_CHANGED: i32 = 20015;

// Text attributes.
pub(crate) const BACKGROUND_COLOR: i32 = 40001;
pub(crate) const CULTURE: i32 = 40004;
pub(crate) const FONT_NAME: i32 = 40005;
pub(crate) const FONT_SIZE: i32 = 40006;
pub(crate) const FONT_WEIGHT: i32 = 40007;
pub(crate) const FOREGROUND_COLOR: i32 = 40008;
pub(crate) const IS_ITALIC: i32 = 40014;
pub(crate) const IS_READ_ONLY: i32 = 40015;
pub(crate) const STRIKETHROUGH_STYLE: i32 = 40026;
pub(crate) const UNDERLINE_STYLE: i32 = 40030;

/// `UIA_ScrollPatternNoScroll`: the percent of an axis that doesn't scroll.
pub(crate) const NO_SCROLL: f64 = -1.0;

/// Which control patterns a node has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Patterns {
    pub(crate) invoke: bool,
    pub(crate) value: bool,
    pub(crate) toggle: bool,
    pub(crate) selection: bool,
    pub(crate) selection_item: bool,
    pub(crate) expand_collapse: bool,
    pub(crate) scroll: bool,
    pub(crate) text: bool,
    pub(crate) range_value: bool,
    /// Grid and Table, on a table.
    pub(crate) grid: bool,
    /// GridItem and TableItem, on a table's cell or column header.
    pub(crate) grid_item: bool,
}

/// Where a provider built from an earlier tree finds its node in the
/// window's current tree `now`: the path of the node of its `identity`
/// there, wherever that node is now (rows may have come in above it since
/// the client got the provider). Every read on the provider (its
/// properties, its patterns' properties, its neighbours) answers from that
/// node, not from the tree the provider was built from, which is stale;
/// `None` once the node is gone, and the read fails with
/// `UIA_E_ELEMENTNOTAVAILABLE` rather than answering from the node now in
/// its place.
pub(crate) fn current_path(now: &A11yNode, identity: u64) -> Option<Vec<usize>> {
    now.path_of(identity)
}

/// The patterns of `n` (in a window: the actions all need one to land in).
pub(crate) fn patterns(n: &A11yNode) -> Patterns {
    use A11yRole::*;
    let toggle = matches!(n.role, CheckBox | Switch);
    let selection_item = matches!(n.role, ListItem | TreeItem | Row | Tab | RadioButton);
    let expand_collapse = n.expanded.is_some() || n.role == ComboBox;
    Patterns {
        // A checkbox toggles, an item is selected, a tree item expands: UIA
        // clients use those patterns for them, so Invoke stays on the plain
        // activatable controls (and a select, which a click opens).
        invoke: matches!(
            n.role,
            Button | MenuItem | ComboBox | CheckBox | RadioButton | Switch | Tab | ColumnHeader
        ),
        value: matches!(n.role, TextField | PasswordField | SpinButton),
        toggle,
        selection: matches!(n.role, List | Tree | Table | TabList),
        selection_item,
        expand_collapse,
        scroll: n.scroll.is_some(),
        text: matches!(n.role, TextField | PasswordField | SpinButton | Text),
        range_value: n.range.is_some(),
        grid: n.role == Table && n.table.is_some(),
        grid_item: matches!(n.role, Cell | ColumnHeader) && n.cell.is_some(),
    }
}

/// The RangeValue pattern's numbers: `(value, minimum, maximum, small
/// change, large change)`, a large change being a tenth of the range (or
/// the small one, when larger).
pub(crate) fn range_numbers(n: &A11yNode) -> Option<(f64, f64, f64, f64, f64)> {
    let r = n.range?;
    let small = r.increment();
    let span = r.max - r.min;
    let large = if span > 0.0 && span < 1e15 {
        (span / 10.0).max(small)
    } else {
        small * 10.0
    };
    Some((r.value, r.min, r.max, small, large))
}

/// The value of text attribute `attr` over all of `n`'s text (see
/// [`range_attribute`]), `None` when it isn't one the tree knows.
#[cfg(test)]
pub(crate) fn text_attribute(n: &A11yNode, attr: i32) -> Option<Val> {
    let len = text_of(n).len();
    match range_attribute(n, attr, (0, len), &|_| None) {
        Some(Attr::Val(v)) => Some(v),
        _ => None,
    }
}

/// A text attribute's value over a range: one value, or mixed (the range
/// spans runs where it differs: UIA's reserved mixed-attribute value).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Attr {
    Val(Val),
    Mixed,
}

/// `n`'s text runs, as character ranges of its text.
pub(crate) fn char_runs(n: &A11yNode) -> Vec<((usize, usize), A11yTextRun)> {
    n.text_runs()
        .into_iter()
        .map(|r| ((char_at(n, r.range.0), char_at(n, r.range.1)), r))
        .collect()
}

/// Where `n`'s format runs start (in characters), with the text's length at
/// the end: what the Format unit moves by.
pub(crate) fn format_bounds(n: &A11yNode) -> Vec<usize> {
    let len = text_of(n).len();
    let mut out = vec![0];
    out.extend(char_runs(n).into_iter().map(|((_, e), _)| e.min(len)));
    out.push(len);
    out.dedup();
    out
}

/// A COLORREF (`0x00bbggrr`), as UIA's color attributes carry one.
fn colorref([r, g, b, _]: [u8; 4]) -> i32 {
    i32::from(r) | (i32::from(g) << 8) | (i32::from(b) << 16)
}

/// Attribute `attr` of run `r`; `None` when the run doesn't say (a color
/// plain text doesn't carry, a language it doesn't name) or it isn't one
/// the runs know. `lcid` maps a language tag to its LCID.
fn run_attribute(r: &A11yTextRun, attr: i32, lcid: &dyn Fn(&str) -> Option<i32>) -> Option<Val> {
    let f = &r.font;
    let line = |on: bool| Val::I4(i32::from(on));
    Some(match attr {
        FONT_NAME => Val::Str(f.family.clone()?),
        // Points: a logical pixel is a 96th of an inch.
        FONT_SIZE => Val::R8((f.size * 0.75 * 2.0).round() / 2.0),
        FONT_WEIGHT => Val::I4(i32::from(f.weight)),
        IS_ITALIC => Val::Bool(f.italic),
        // TextDecorationLineStyle: None 0, Single 1.
        UNDERLINE_STYLE => line(r.underline),
        STRIKETHROUGH_STYLE => line(r.strikethrough),
        FOREGROUND_COLOR => Val::I4(colorref(r.color?)),
        BACKGROUND_COLOR => Val::I4(colorref(r.background?)),
        CULTURE => Val::I4(lcid(r.language.as_deref()?)?),
        _ => return None,
    })
}

/// The value of text attribute `attr` over the characters `[start, end)`
/// of `n`'s text (an empty range: the run it's in): the runs' value, or
/// [`Attr::Mixed`] where the runs it spans differ. `None` when it isn't
/// one the tree knows (or no run says).
pub(crate) fn range_attribute(
    n: &A11yNode,
    attr: i32,
    (start, end): (usize, usize),
    lcid: &dyn Fn(&str) -> Option<i32>,
) -> Option<Attr> {
    if attr == IS_READ_ONLY {
        return Some(Attr::Val(Val::Bool(!crate::platform::access::editable(
            n.role,
        ))));
    }
    let runs = char_runs(n);
    let last = runs.len().checked_sub(1)?;
    let covered: Vec<&A11yTextRun> = if start >= end {
        let i = runs.iter().position(|(r, _)| start < r.1).unwrap_or(last);
        vec![&runs[i].1]
    } else {
        runs.iter()
            .filter(|(r, _)| r.0 < end && start < r.1)
            .map(|(_, run)| run)
            .collect()
    };
    let mut values = covered.iter().map(|r| run_attribute(r, attr, lcid));
    let first = values.next()?;
    if values.any(|v| v != first) {
        return Some(Attr::Mixed);
    }
    first.map(Attr::Val)
}

/// `FindAttribute`: the first (or last, `backward`) stretch of
/// `[start, end)` whose runs' attribute `attr` is one `want` accepts,
/// neighbouring runs that match joined.
pub(crate) fn find_attribute(
    n: &A11yNode,
    attr: i32,
    (start, end): (usize, usize),
    backward: bool,
    want: &dyn Fn(&Val) -> bool,
    lcid: &dyn Fn(&str) -> Option<i32>,
) -> Option<(usize, usize)> {
    if start >= end {
        return None;
    }
    let mut stretches: Vec<(usize, usize)> = Vec::new();
    let mut joined = false;
    for ((s, e), run) in char_runs(n) {
        let (s, e) = (s.max(start), e.min(end));
        if s >= e {
            continue;
        }
        let hit = run_attribute(&run, attr, lcid).is_some_and(|v| want(&v));
        match stretches.last_mut() {
            Some(last) if hit && joined && last.1 == s => last.1 = e,
            _ if hit => stretches.push((s, e)),
            _ => {}
        }
        joined = hit;
    }
    if backward {
        stretches.pop()
    } else {
        stretches.first().copied()
    }
}

/// Whether `n`'s name is its text (an editable field whose caret the tree
/// carries): then UIA reads the text as its Value and names it by its
/// caption, as a Win32 edit control is.
pub(crate) fn name_is_text(n: &A11yNode) -> bool {
    matches!(
        n.role,
        A11yRole::TextField | A11yRole::SpinButton | A11yRole::PasswordField
    ) && n.caret.is_some()
}

/// The node `id` names in `root`'s tree.
fn by_id<'a>(root: &'a A11yNode, id: &str) -> Option<&'a A11yNode> {
    if root.id.as_deref() == Some(id) {
        return Some(root);
    }
    root.children.iter().find_map(|c| by_id(c, id))
}

/// The Name UIA reports for `n` in `root`'s tree: its name, except for a
/// field whose name is its text, which is named by the node it's
/// [`labelled_by`](A11yNode::labelled_by) (nothing when none: its text is
/// its Value).
pub(crate) fn uia_name(root: &A11yNode, n: &A11yNode) -> String {
    if !name_is_text(n) {
        return n.name.clone();
    }
    n.labelled_by
        .as_deref()
        .and_then(|id| by_id(root, id))
        .map(|l| l.name.clone())
        .unwrap_or_default()
}

/// A field's Value: its text (a password field's reads as empty).
pub(crate) fn uia_value(n: &A11yNode) -> String {
    if n.role == A11yRole::PasswordField {
        String::new()
    } else {
        n.name.clone()
    }
}

/// The text the Text pattern serves, as characters.
pub(crate) fn text_of(n: &A11yNode) -> Vec<char> {
    if n.role == A11yRole::PasswordField {
        Vec::new()
    } else {
        n.name.chars().collect()
    }
}

/// A byte index of `n`'s name as a character offset.
pub(crate) fn char_at(n: &A11yNode, byte: usize) -> usize {
    let b = byte.min(n.name.len());
    n.name.char_indices().take_while(|&(i, _)| i < b).count()
}

/// A character offset of `n`'s name as a byte index.
pub(crate) fn byte_at(n: &A11yNode, ch: usize) -> usize {
    n.name
        .char_indices()
        .nth(ch)
        .map_or(n.name.len(), |(i, _)| i)
}

/// The field's selection, else its caret, as a character range (UIA's
/// `GetSelection`: a degenerate range at the caret when nothing is
/// selected). `None` when the tree doesn't carry them.
pub(crate) fn selection_of(n: &A11yNode) -> Option<(usize, usize)> {
    if let Some((s, e)) = n.text_selection {
        return Some((char_at(n, s), char_at(n, e)));
    }
    let c = char_at(n, n.caret?);
    Some((c, c))
}

/// `ToggleState`: Off 0, On 1.
pub(crate) fn toggle_state(n: &A11yNode) -> i32 {
    i32::from(n.checked == Some(true))
}

/// `ExpandCollapseState`: Collapsed 0, Expanded 1, LeafNode 3 (a tree item
/// that can't expand).
pub(crate) fn expand_state(n: &A11yNode) -> i32 {
    match n.expanded {
        Some(true) => 1,
        Some(false) => 0,
        None if n.role == A11yRole::ComboBox => 0,
        None => 3,
    }
}

/// How far scrolling `s` is along its axis, in percent: 0 to 100, or
/// [`NO_SCROLL`] when there is none that way or its content fits.
fn axis_percent(s: Option<A11yScroll>) -> f64 {
    s.filter(A11yScroll::scrolls)
        .map_or(NO_SCROLL, |s| s.fraction() * 100.0)
}

/// The Scroll pattern's percents `(horizontal, vertical)` of scroll
/// container `n`: 0 to 100 on each axis it scrolls on (both, for one that
/// scrolls both ways: a table wider than its view), [`NO_SCROLL`] on an
/// axis it doesn't scroll on or whose content fits.
pub(crate) fn scroll_percent(n: &A11yNode) -> (f64, f64) {
    (
        axis_percent(n.scroll_along(true)),
        axis_percent(n.scroll_along(false)),
    )
}

/// The view sizes `(horizontal, vertical)` of scroll container `n`, in
/// percent: the share of its content in view on each axis it scrolls on,
/// all of it on another.
pub(crate) fn view_size(n: &A11yNode) -> (f64, f64) {
    let size = |s: Option<A11yScroll>| s.map_or(100.0, |s| s.view_fraction() * 100.0);
    (size(n.scroll_along(true)), size(n.scroll_along(false)))
}

/// `(HorizontallyScrollable, VerticallyScrollable)` of scroll container
/// `n`: whether its content overflows each way.
pub(crate) fn scrollable(n: &A11yNode) -> (bool, bool) {
    let on = |s: Option<A11yScroll>| s.is_some_and(|s| s.scrolls());
    (on(n.scroll_along(true)), on(n.scroll_along(false)))
}

/// What `ScrollAmount` `amount` (LargeDecrement 0, SmallDecrement 1,
/// NoAmount 2, LargeIncrement 3, SmallIncrement 4) moves along the axis.
pub(crate) fn scroll_amount(s: &A11yScroll, amount: i32) -> f64 {
    let line = crate::platform::event::SCROLL_LINE_PX;
    match amount {
        0 => -s.page(),
        1 => -line,
        3 => s.page(),
        4 => line,
        _ => 0.0,
    }
}

/// How far `Scroll(horizontal, vertical)` moves scroll container `n` on
/// each axis it scrolls on: `(sideways, by)`, sideways first. An axis it
/// doesn't scroll on, or a `NoAmount`, is left.
pub(crate) fn scroll_request(n: &A11yNode, horizontal: i32, vertical: i32) -> Vec<(bool, f64)> {
    [(true, horizontal), (false, vertical)]
        .into_iter()
        .filter_map(|(sideways, amount)| {
            let by = scroll_amount(&n.scroll_along(sideways)?, amount);
            (by != 0.0).then_some((sideways, by))
        })
        .collect()
}

/// The fractions `SetScrollPercent(horizontal, vertical)` asks for on each
/// axis scroll container `n` scrolls on: `(sideways, fraction)`, sideways
/// first. [`NO_SCROLL`] (any negative percent) leaves an axis, as does an
/// axis it doesn't scroll on.
pub(crate) fn scroll_target(n: &A11yNode, horizontal: f64, vertical: f64) -> Vec<(bool, f64)> {
    [(true, horizontal), (false, vertical)]
        .into_iter()
        .filter(|&(sideways, p)| p >= 0.0 && n.scroll_along(sideways).is_some())
        .map(|(sideways, p)| (sideways, (p / 100.0).clamp(0.0, 1.0)))
        .collect()
}

/// A scroll bar's RangeValue numbers, in [`range_numbers`]' order: `(value,
/// minimum, maximum, small change, large change)`. The value is its
/// container's offset, from 0 to the largest; a small change is a line and
/// a large one a page, what the container's Scroll pattern moves by.
pub(crate) fn bar_numbers(s: &A11yScroll) -> (f64, f64, f64, f64, f64) {
    (
        s.offset,
        0.0,
        s.max.max(0.0),
        crate::platform::event::SCROLL_LINE_PX,
        s.page(),
    )
}

/// The offset `SetValue(value)` on a scroll bar scrolls its container to;
/// `None` for a value outside its range (`E_INVALIDARG`, as for a slider).
/// Half a pixel past either end is taken as that end: the maximum a client
/// read may have been rounded.
pub(crate) fn bar_target(s: &A11yScroll, value: f64) -> Option<f64> {
    let max = s.max.max(0.0);
    (value.is_finite() && (-0.5..=max + 0.5).contains(&value)).then(|| value.clamp(0.0, max))
}

// ---- Text units ------------------------------------------------------------

/// A `TextUnit`, as the ranges here move by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unit<'a> {
    Character,
    /// A format run: where they start, with the text's length at the end
    /// (see [`format_bounds`]).
    Format(&'a [usize]),
    Word,
    Line,
    Document,
}

/// `TextUnit` (Character 0, Format 1, Word 2, Line 3, Paragraph 4, Page 5,
/// Document 6) as the unit it's served by: a format run by the text's
/// runs, starting at `format` (see [`format_bounds`]), a paragraph a line,
/// a page the document.
pub(crate) fn unit(id: i32, format: &[usize]) -> Unit<'_> {
    match id {
        1 => Unit::Format(format),
        2 => Unit::Word,
        3 | 4 => Unit::Line,
        5 | 6 => Unit::Document,
        _ => Unit::Character,
    }
}

#[derive(PartialEq)]
enum Class {
    Space,
    Word,
    Punct,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Punct
    }
}

/// Where `text`'s units start, in order, with `len` at the end: a word
/// starts where a run of letters or of punctuation begins (its spaces belong
/// to the word before) and where a run of letters passes between text
/// written with spaces and text written without (see
/// [`words`](crate::render::words)), a line after each newline.
///
/// A character (`TextUnit_Character`) is a grapheme cluster, what the caret
/// steps by: Narrator reading by character, or a client moving a range's
/// end by one, gets an emoji sequence or a letter with its accents whole
/// (UIA's own words for the unit: what a user perceives as a character),
/// and no other unit starts inside one.
pub(crate) fn boundaries(text: &[char], unit: Unit) -> Vec<usize> {
    let len = text.len();
    // The cluster edges, where the text has anything but one-code-point
    // clusters to find (ASCII without a carriage return doesn't).
    let clusters = text
        .iter()
        .any(|&c| !c.is_ascii() || c == '\r')
        .then(|| crate::render::grapheme::char_boundaries(&text.iter().collect::<String>()));
    if unit == Unit::Character {
        return clusters.unwrap_or_else(|| (0..=len).collect());
    }
    let mut out = boundaries_by_code_point(text, unit);
    if let Some(clusters) = clusters {
        out.retain(|x| clusters.binary_search(x).is_ok());
        if unit == Unit::Word {
            // A run of letters is two words where text written with
            // spaces meets text written without ("USBメモリ"), as it is to
            // the caret.
            out.extend(crate::render::words::divisions(text, &clusters));
            out.sort_unstable();
            out.dedup();
        }
    }
    out
}

/// [`boundaries`] of the units larger than a character, from the code
/// points alone.
fn boundaries_by_code_point(text: &[char], unit: Unit) -> Vec<usize> {
    let len = text.len();
    let mut out = vec![0];
    match unit {
        Unit::Character => out.extend(1..=len),
        Unit::Document => out.push(len),
        Unit::Format(starts) => {
            out.extend(starts.iter().map(|&x| x.min(len)));
            out.push(len);
            out.sort_unstable();
        }
        Unit::Word => {
            for i in 1..len {
                let c = class(text[i]);
                if c != Class::Space && c != class(text[i - 1]) {
                    out.push(i);
                }
            }
            out.push(len);
        }
        Unit::Line => {
            for i in 1..len {
                if text[i - 1] == '\n' {
                    out.push(i);
                }
            }
            out.push(len);
        }
    }
    out.dedup();
    out
}

/// The unit around `pos`: from the last start at or before it to the next
/// one (at the end of the text, the last unit).
pub(crate) fn enclosing(text: &[char], pos: usize, unit: Unit) -> (usize, usize) {
    let b = boundaries(text, unit);
    let len = text.len();
    let pos = pos.min(len);
    let i = match b.iter().rposition(|&x| x <= pos) {
        Some(i) if b[i] == len && i > 0 => i - 1,
        Some(i) => i,
        None => 0,
    };
    (b[i], b.get(i + 1).copied().unwrap_or(len))
}

/// `ExpandToEnclosingUnit` on `[start, end)`: the unit `start` is in (the
/// range stays at least that unit; a range longer than one unit is cut to
/// the first, as Win32's edit controls do).
pub(crate) fn expand(text: &[char], start: usize, unit: Unit) -> (usize, usize) {
    enclosing(text, start, unit)
}

/// `Move(unit, count)` on `[start, end)`: the range moved by `count` units
/// (back for a negative count), as the unit there, or degenerate when it
/// was. Returns the new range and how many units it moved.
pub(crate) fn move_range(
    text: &[char],
    (start, end): (usize, usize),
    unit: Unit,
    count: i32,
) -> ((usize, usize), i32) {
    let b = boundaries(text, unit);
    let len = text.len();
    let degenerate = start == end;
    let (s, _) = enclosing(text, start, unit);
    let mut i = b.iter().position(|&x| x == s).unwrap_or(0);
    // The last start a range can move to: the end of the text for a
    // degenerate one, else the last unit's start.
    let last = if degenerate || len == 0 {
        b.len() - 1
    } else {
        b.len().saturating_sub(2)
    };
    let mut moved = 0;
    while moved < count && i < last {
        i += 1;
        moved += 1;
    }
    while moved > count && i > 0 {
        i -= 1;
        moved -= 1;
    }
    let at = b[i];
    if degenerate {
        ((at, at), moved)
    } else {
        ((at, b.get(i + 1).copied().unwrap_or(len)), moved)
    }
}

/// Move the position `pos` across `count` unit boundaries (back for a
/// negative count). Returns where it lands and how many it crossed.
pub(crate) fn move_point(text: &[char], pos: usize, unit: Unit, count: i32) -> (usize, i32) {
    let b = boundaries(text, unit);
    let mut pos = pos.min(text.len());
    let mut moved = 0;
    while moved < count {
        match b.iter().find(|&&x| x > pos) {
            Some(&x) => pos = x,
            None => break,
        }
        moved += 1;
    }
    while moved > count {
        match b.iter().rev().find(|&&x| x < pos) {
            Some(&x) => pos = x,
            None => break,
        }
        moved -= 1;
    }
    (pos, moved)
}

/// `MoveEndpointByUnit`: move the start (`endpoint` 0) or the end (1) of
/// `[start, end)`; an endpoint moved past the other drags it along.
pub(crate) fn move_endpoint(
    text: &[char],
    (start, end): (usize, usize),
    endpoint: i32,
    unit: Unit,
    count: i32,
) -> ((usize, usize), i32) {
    let at = if endpoint == 0 { start } else { end };
    let (to, moved) = move_point(text, at, unit, count);
    (set_endpoint((start, end), endpoint, to), moved)
}

/// The range with its `endpoint` at `to`, the other end following when
/// they'd cross.
pub(crate) fn set_endpoint(
    (start, end): (usize, usize),
    endpoint: i32,
    to: usize,
) -> (usize, usize) {
    if endpoint == 0 {
        (to, end.max(to))
    } else {
        (start.min(to), to)
    }
}

/// The boxes `[x, y, w, h]` of `[start, end)` in a single line of `len`
/// characters filling `bounds` (each character an even share of its width;
/// the glyphs aren't known here). None for an empty range.
pub(crate) fn range_boxes(
    bounds: (f64, f64, f64, f64),
    len: usize,
    (start, end): (usize, usize),
) -> Option<[f64; 4]> {
    if end <= start || len == 0 {
        return None;
    }
    let (x, y, w, h) = bounds;
    let per = w / len as f64;
    Some([x + per * start as f64, y, per * (end - start) as f64, h])
}

/// `FindText`: where `needle` is in `hay[start..end]`, first (or last, going
/// `backward`), optionally ignoring case.
pub(crate) fn find_text(
    hay: &[char],
    (start, end): (usize, usize),
    needle: &str,
    backward: bool,
    ignore_case: bool,
) -> Option<(usize, usize)> {
    let fold = |c: char| {
        if ignore_case {
            c.to_lowercase().next().unwrap_or(c)
        } else {
            c
        }
    };
    let n: Vec<char> = needle.chars().map(fold).collect();
    let end = end.min(hay.len());
    if n.is_empty() || end < start || end - start < n.len() {
        return None;
    }
    let at = |i: usize| (0..n.len()).all(|k| fold(hay[i + k]) == n[k]);
    let mut starts = start..=end - n.len();
    let found = if backward {
        starts.rev().find(|&i| at(i))
    } else {
        starts.find(|&i| at(i))
    };
    found.map(|i| (i, i + n.len()))
}

// ---- Events ------------------------------------------------------------

/// A property's value, as a VARIANT carries it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Val {
    Bool(bool),
    I4(i32),
    R8(f64),
    Str(String),
}

/// `UiaAppendRuntimeId`: a runtime id starting with it is its fragment's
/// own, which UIA puts after its host's.
pub(crate) const APPEND_RUNTIME_ID: i32 = 3;

/// The runtime id of the element of node `identity` (below a window's
/// root): `[UiaAppendRuntimeId, high, low]`, the halves of the identity, the
/// same in every tree while the node lives. What its provider's
/// `GetRuntimeId` gives, and what a `ChildRemoved` names the child that
/// went by.
pub(crate) fn runtime_id(identity: u64) -> [i32; 3] {
    [
        APPEND_RUNTIME_ID,
        (identity >> 32) as u32 as i32,
        identity as u32 as i32,
    ]
}

/// More children than this coming in (or going) at once under one node are
/// one bulk event on it rather than one event each (Microsoft puts the
/// switch at two to five, so that a client isn't flooded).
pub(crate) const BULK_OVER: usize = 3;

/// One UIA event a tree swap raises, on the node at `path` of the new tree.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum UiaEvent {
    /// `UiaRaiseAutomationPropertyChangedEvent(property, old, new)`.
    Property {
        path: Vec<usize>,
        property: i32,
        old: Val,
        new: Val,
    },
    /// `UiaRaiseStructureChangedEvent(ChildrenInvalidated)` on the parent.
    ChildrenInvalidated { path: Vec<usize> },
    /// `UiaRaiseStructureChangedEvent(ChildAdded)` on the child that came
    /// in: the one structure change UIA has its element raise, not its
    /// container's.
    ChildAdded { path: Vec<usize> },
    /// `UiaRaiseStructureChangedEvent(ChildRemoved)` on the parent, with the
    /// runtime id of the child that went, of node `identity`.
    ChildRemoved { path: Vec<usize>, identity: u64 },
    /// `UiaRaiseStructureChangedEvent(ChildrenBulkAdded)` on the parent:
    /// more than [`BULK_OVER`] children came in at once.
    ChildrenBulkAdded { path: Vec<usize> },
    /// `UiaRaiseStructureChangedEvent(ChildrenBulkRemoved)` on the parent:
    /// more than [`BULK_OVER`] went at once.
    ChildrenBulkRemoved { path: Vec<usize> },
    /// `SelectionItem_ElementSelectedEvent`: the item became selected.
    ElementSelected { path: Vec<usize> },
    /// `UiaRaiseNotificationEvent`: an alert (a toast) to read out.
    Notification { path: Vec<usize>, text: String },
    /// `UiaRaiseAutomationEvent(id)`: a text pattern's selection or text
    /// changed.
    Automation { path: Vec<usize>, id: i32 },
}

impl UiaEvent {
    /// The path (in the new tree) of the node it is raised on.
    pub(crate) fn path(&self) -> &[usize] {
        match self {
            UiaEvent::Property { path, .. }
            | UiaEvent::ChildrenInvalidated { path }
            | UiaEvent::ChildAdded { path }
            | UiaEvent::ChildRemoved { path, .. }
            | UiaEvent::ChildrenBulkAdded { path }
            | UiaEvent::ChildrenBulkRemoved { path }
            | UiaEvent::ElementSelected { path }
            | UiaEvent::Notification { path, .. }
            | UiaEvent::Automation { path, .. } => path,
        }
    }
}

/// The events going from `old` to `new` (the node pairs `changes` matches by
/// identity), then a notification for each alert (toast) that appeared.
///
/// Where a node's children changed, it raises `ChildrenInvalidated`, each
/// child that came in raises `ChildAdded`, and the node a `ChildRemoved` for
/// each child that went (one bulk event on it for more than [`BULK_OVER`]).
/// A `ChildAdded` comes from the child itself, an element inside the
/// window's fragment: a change of the root's children (a toast coming in
/// puts the window's content a level down, under a new node, with the
/// toast's layer beside it) is told by the elements that came in, not only
/// by the root, which is the window's own element.
pub(crate) fn events(old: &A11yNode, new: &A11yNode) -> Vec<UiaEvent> {
    let mut out = Vec::new();
    // A change's path is in `new`; the node it was is the one of its
    // identity in `old`, wherever it was.
    let was = |p: &[usize]| {
        let at = old.path_of(new.identity_at(p)?)?;
        old.at_path(&at).cloned()
    };
    for change in changes(old, new) {
        let prop = |path: &Vec<usize>, property, f: &dyn Fn(&A11yNode, &A11yNode) -> Val| {
            let (a, b) = (was(path)?, new.at_path(path).cloned()?);
            Some(UiaEvent::Property {
                path: path.clone(),
                property,
                old: f(old, &a),
                new: f(new, &b),
            })
        };
        match &change {
            A11yChange::Name(p) => {
                // A field whose name is its text: its Value changed, below.
                if new.at_path(p).is_some_and(|n| !name_is_text(n)) {
                    out.extend(prop(p, NAME, &|t, n| Val::Str(uia_name(t, n))));
                }
                // The text a Text pattern serves changed.
                if new.at_path(p).is_some_and(|n| patterns(n).text) {
                    out.push(UiaEvent::Automation {
                        path: p.clone(),
                        id: TEXT_CHANGED,
                    });
                }
            }
            A11yChange::Value(p) => {
                out.extend(prop(p, VALUE_VALUE, &|_, n| Val::Str(uia_value(n))));
            }
            A11yChange::Checked(p) => {
                out.extend(prop(p, TOGGLE_STATE, &|_, n| Val::I4(toggle_state(n))));
            }
            A11yChange::Expanded(p) => {
                out.extend(prop(p, EXPAND_COLLAPSE_STATE, &|_, n| {
                    Val::I4(expand_state(n))
                }));
            }
            A11yChange::Selected(p) => {
                out.extend(prop(p, SELECTION_ITEM_IS_SELECTED, &|_, n| {
                    Val::Bool(n.selected)
                }));
                if new.at_path(p).is_some_and(|n| n.selected) {
                    out.push(UiaEvent::ElementSelected { path: p.clone() });
                }
            }
            // Its percent on each axis that moved (both, for a container
            // scrolling both ways that did); its own axis' when none did
            // (its content's length changed with it at an end).
            A11yChange::Scrolled(p) => {
                let percent = |n: &A11yNode, sideways: bool| {
                    let (h, v) = scroll_percent(n);
                    Val::R8(if sideways { h } else { v })
                };
                let property = |sideways| {
                    if sideways {
                        SCROLL_HORIZONTAL_PERCENT
                    } else {
                        SCROLL_VERTICAL_PERCENT
                    }
                };
                let mut moved: Vec<UiaEvent> = [true, false]
                    .into_iter()
                    .filter_map(|sideways| {
                        prop(p, property(sideways), &move |_, n| percent(n, sideways))
                    })
                    .filter(|e| matches!(e, UiaEvent::Property { old, new, .. } if old != new))
                    .collect();
                if moved.is_empty() {
                    let sideways = new
                        .at_path(p)
                        .and_then(|n| n.scroll)
                        .is_some_and(|s| s.horizontal);
                    moved.extend(prop(p, property(sideways), &move |_, n| {
                        percent(n, sideways)
                    }));
                }
                out.extend(moved);
            }
            A11yChange::Children(p) => {
                out.push(UiaEvent::ChildrenInvalidated { path: p.clone() });
                out.extend(came_and_went(old, new, p));
            }
            A11yChange::TextSelection(p) => {
                if new.at_path(p).is_some_and(|n| patterns(n).text) {
                    out.push(UiaEvent::Automation {
                        path: p.clone(),
                        id: TEXT_SELECTION_CHANGED,
                    });
                }
            }
            // A slider's value, or a scroll bar's (its container's offset).
            A11yChange::Range(p) => {
                out.extend(prop(p, RANGE_VALUE_VALUE, &|_, n| {
                    let bar = n.scroll_bar.map(|s| bar_numbers(&s).0);
                    Val::R8(n.range.map(|r| r.value).or(bar).unwrap_or(0.0))
                }));
            }
        }
    }
    for (path, text) in new_alerts(old, new) {
        out.push(UiaEvent::Notification { path, text });
    }
    out
}

/// The structure changes of the node at `path` of `new` whose children
/// changed, beyond its `ChildrenInvalidated`: `ChildRemoved` on it for each
/// child (by identity) its node in `old` had and it hasn't, then
/// `ChildAdded` on each child it has that wasn't there; more than
/// [`BULK_OVER`] either way is one `ChildrenBulkRemoved` or
/// `ChildrenBulkAdded` on it. A child that moved here from elsewhere came
/// in; one that only moved among its siblings, or turned another role,
/// neither came nor went.
fn came_and_went(old: &A11yNode, new: &A11yNode, path: &[usize]) -> Vec<UiaEvent> {
    use std::collections::HashSet;
    let mut out = Vec::new();
    let (Some(id), Some(now)) = (new.identity_at(path), new.at_path(path)) else {
        return out;
    };
    let Some(was) = old.path_of(id).and_then(|p| old.at_path(&p)) else {
        return out;
    };
    let before: Vec<u64> = was.child_identities(id).collect();
    let after: Vec<u64> = now.child_identities(id).collect();
    let (had, has): (HashSet<u64>, HashSet<u64>) = (
        before.iter().copied().collect(),
        after.iter().copied().collect(),
    );
    let went: Vec<u64> = before.into_iter().filter(|c| !has.contains(c)).collect();
    let came: Vec<usize> = (0..after.len())
        .filter(|&i| !had.contains(&after[i]))
        .collect();
    if went.len() > BULK_OVER {
        out.push(UiaEvent::ChildrenBulkRemoved {
            path: path.to_vec(),
        });
    } else {
        out.extend(went.into_iter().map(|identity| UiaEvent::ChildRemoved {
            path: path.to_vec(),
            identity,
        }));
    }
    if came.len() > BULK_OVER {
        out.push(UiaEvent::ChildrenBulkAdded {
            path: path.to_vec(),
        });
    } else {
        out.extend(came.into_iter().map(|i| {
            let mut child = path.to_vec();
            child.push(i);
            UiaEvent::ChildAdded { path: child }
        }));
    }
    out
}

/// The alerts in `new` that `old` didn't have (see
/// [`A11yNode::alerts_new_since`]), with the path to each one.
fn new_alerts(old: &A11yNode, new: &A11yNode) -> Vec<(Vec<usize>, String)> {
    fn alerts(n: &A11yNode, path: &mut Vec<usize>, out: &mut Vec<(Vec<usize>, String)>) {
        if n.role == A11yRole::Alert && !n.name.is_empty() {
            out.push((path.clone(), n.name.clone()));
        }
        for (i, c) in n.children.iter().enumerate() {
            path.push(i);
            alerts(c, path, out);
            path.pop();
        }
    }
    let mut all = Vec::new();
    alerts(new, &mut Vec::new(), &mut all);
    let mut wanted = new.alerts_new_since(Some(old));
    // The last of each name is the new one (an alert there before keeps
    // its earlier place).
    let mut out = Vec::new();
    for (path, name) in all.into_iter().rev() {
        if let Some(i) = wanted.iter().rposition(|w| *w == name) {
            wanted.remove(i);
            out.push((path, name));
        }
    }
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    fn leaf(role: A11yRole, name: &str) -> A11yNode {
        A11yNode::new(role, name, (0.0, 0.0, 100.0, 20.0))
    }

    fn scroll(offset: f64, horizontal: bool) -> A11yScroll {
        A11yScroll {
            offset,
            max: 200.0,
            viewport: 100.0,
            horizontal,
            rtl: false,
        }
    }

    #[test]
    fn patterns_follow_roles_and_state() {
        let p = patterns(&leaf(A11yRole::CheckBox, "Bold"));
        assert!(p.toggle && p.invoke && !p.value);
        let p = patterns(&leaf(A11yRole::TextField, "x"));
        assert!(p.value && p.text && !p.invoke);
        let item = A11yNode {
            expanded: Some(false),
            ..leaf(A11yRole::TreeItem, "src")
        };
        let p = patterns(&item);
        assert!(p.selection_item && p.expand_collapse);
        assert!(patterns(&leaf(A11yRole::ComboBox, "a")).expand_collapse);
        assert!(patterns(&leaf(A11yRole::List, "")).selection);
        let pane = A11yNode {
            scroll: Some(scroll(0.0, false)),
            ..leaf(A11yRole::Group, "")
        };
        assert!(patterns(&pane).scroll);
        assert_eq!(patterns(&leaf(A11yRole::Group, "")), Patterns::default());
        assert_eq!(expand_state(&leaf(A11yRole::TreeItem, "leaf")), 3);
        assert_eq!(expand_state(&item), 0);
    }

    #[test]
    fn a_field_is_named_by_its_caption_and_valued_by_its_text() {
        let field = A11yNode {
            caret: Some(2),
            labelled_by: Some("cap".into()),
            ..leaf(A11yRole::TextField, "hi")
        };
        let root = A11yNode {
            children: vec![
                A11yNode {
                    id: Some("cap".into()),
                    ..leaf(A11yRole::Text, "Note")
                },
                field.clone(),
            ],
            ..leaf(A11yRole::Window, "")
        };
        assert_eq!(uia_name(&root, &field), "Note");
        assert_eq!(uia_value(&field), "hi");
        // No caption: no name; its text is its value.
        let bare = A11yNode {
            labelled_by: None,
            ..field.clone()
        };
        assert_eq!(uia_name(&root, &bare), "");
        // A field the tree has no caret for keeps its name.
        let labelled = leaf(A11yRole::TextField, "Name");
        assert_eq!(uia_name(&root, &labelled), "Name");
        let password = A11yNode {
            caret: Some(0),
            ..leaf(A11yRole::PasswordField, "")
        };
        assert_eq!(uia_value(&password), "");
        assert!(text_of(&password).is_empty());
    }

    #[test]
    fn selection_in_characters() {
        let field = A11yNode {
            caret: Some(6),
            text_selection: Some((1, 6)),
            ..leaf(A11yRole::TextField, "héllo")
        };
        assert_eq!(selection_of(&field), Some((1, 5)));
        let caret = A11yNode {
            text_selection: None,
            caret: Some(3),
            ..field.clone()
        };
        assert_eq!(selection_of(&caret), Some((2, 2)));
        assert_eq!(byte_at(&field, 2), 3);
        assert_eq!(byte_at(&field, 9), 6);
        assert_eq!(selection_of(&leaf(A11yRole::TextField, "x")), None);
    }

    fn pane(scroll: A11yScroll) -> A11yNode {
        A11yNode {
            scroll: Some(scroll),
            ..leaf(A11yRole::Group, "")
        }
    }

    #[test]
    fn scroll_percents_and_amounts() {
        let v = pane(scroll(50.0, false));
        assert_eq!(scroll_percent(&v), (NO_SCROLL, 25.0));
        let (vh, vv) = view_size(&v);
        assert_eq!(vh, 100.0);
        assert!((vv - 100.0 / 3.0).abs() < 1e-9);
        assert_eq!(scrollable(&v), (false, true));
        let h = pane(scroll(200.0, true));
        assert_eq!(scroll_percent(&h), (100.0, NO_SCROLL));
        assert_eq!(scrollable(&h), (true, false));
        let fits = pane(A11yScroll {
            max: 0.0,
            ..scroll(0.0, false)
        });
        assert_eq!(scroll_percent(&fits), (NO_SCROLL, NO_SCROLL));
        assert_eq!(scrollable(&fits), (false, false));
        assert_eq!(scroll_request(&v, 2, 3), vec![(false, 80.0)]);
        assert_eq!(scroll_request(&v, 3, 1), vec![(false, -40.0)]);
        assert_eq!(scroll_request(&h, 0, 2), vec![(true, -80.0)]);
        assert_eq!(scroll_target(&v, NO_SCROLL, 50.0), vec![(false, 0.5)]);
        assert!(scroll_target(&v, 30.0, NO_SCROLL).is_empty());
        assert_eq!(scroll_target(&h, 150.0, NO_SCROLL), vec![(true, 1.0)]);
    }

    #[test]
    fn a_container_scrolling_both_ways_has_both_axes() {
        // A table wider than its view: rows scrolled 50 of 200 down, columns
        // 150 of 300 sideways in a 100 wide view.
        let table = A11yNode {
            scroll_x: Some(A11yScroll {
                max: 300.0,
                ..scroll(150.0, true)
            }),
            ..pane(scroll(50.0, false))
        };
        assert!(patterns(&table).scroll);
        assert_eq!(scroll_percent(&table), (50.0, 25.0));
        let (hv, vv) = view_size(&table);
        assert_eq!(hv, 25.0);
        assert!((vv - 100.0 / 3.0).abs() < 1e-9);
        assert_eq!(scrollable(&table), (true, true));
        assert_eq!(
            scroll_request(&table, 3, 1),
            vec![(true, 80.0), (false, -40.0)]
        );
        assert_eq!(scroll_request(&table, 2, 4), vec![(false, 40.0)]);
        assert_eq!(scroll_target(&table, 100.0, NO_SCROLL), vec![(true, 1.0)]);
        assert_eq!(
            scroll_target(&table, 0.0, 50.0),
            vec![(true, 0.0), (false, 0.5)]
        );
        // Columns that fit: no sideways scrolling, though it has the axis.
        let narrow = A11yNode {
            scroll_x: Some(A11yScroll {
                max: 0.0,
                ..scroll(0.0, true)
            }),
            ..table.clone()
        };
        assert_eq!(scroll_percent(&narrow), (NO_SCROLL, 25.0));
        assert_eq!(scrollable(&narrow), (false, true));
        // A sideways scroll raises the sideways percent, and only it.
        let at = |x: f64| A11yNode {
            children: vec![A11yNode {
                scroll_x: Some(A11yScroll {
                    max: 300.0,
                    ..scroll(x, true)
                }),
                ..table.clone()
            }],
            ..leaf(A11yRole::Window, "")
        };
        assert_eq!(
            events(&at(0.0), &at(300.0)),
            vec![UiaEvent::Property {
                path: vec![0],
                property: SCROLL_HORIZONTAL_PERCENT,
                old: Val::R8(0.0),
                new: Val::R8(100.0),
            }]
        );
    }

    #[test]
    fn a_scroll_bar_ranges_over_its_containers_offsets() {
        let line = crate::platform::event::SCROLL_LINE_PX;
        let v = scroll(50.0, false);
        // Value, minimum, maximum, small change (a line), large (a page).
        assert_eq!(bar_numbers(&v), (50.0, 0.0, 200.0, line, 80.0));
        // A page is what the container's Scroll pattern moves by too.
        assert_eq!(bar_numbers(&v).4, scroll_amount(&v, 3));
        assert_eq!(bar_numbers(&v).3, scroll_amount(&v, 4));
        assert_eq!(bar_target(&v, 200.0), Some(200.0));
        assert_eq!(bar_target(&v, 100.0), Some(100.0));
        assert_eq!(bar_target(&v, 0.0), Some(0.0));
        // A maximum read rounded is still the end.
        assert_eq!(bar_target(&v, 200.4), Some(200.0));
        assert_eq!(bar_target(&v, -0.3), Some(0.0));
        assert_eq!(bar_target(&v, 201.0), None);
        assert_eq!(bar_target(&v, -1.0), None);
        assert_eq!(bar_target(&v, f64::NAN), None);
        assert_eq!(bar_target(&v, f64::INFINITY), None);
    }

    #[test]
    fn a_scroll_raises_the_containers_percent_and_its_bars_value() {
        let pane = |offset| A11yNode {
            children: vec![A11yNode {
                scroll: Some(scroll(offset, false)),
                children: vec![
                    leaf(A11yRole::Button, "Row 0"),
                    A11yNode {
                        scroll_bar: Some(scroll(offset, false)),
                        ..leaf(A11yRole::ScrollBar, "")
                    },
                ],
                ..leaf(A11yRole::Group, "")
            }],
            ..leaf(A11yRole::Window, "")
        };
        assert_eq!(
            events(&pane(0.0), &pane(200.0)),
            vec![
                UiaEvent::Property {
                    path: vec![0],
                    property: SCROLL_VERTICAL_PERCENT,
                    old: Val::R8(0.0),
                    new: Val::R8(100.0),
                },
                UiaEvent::Property {
                    path: vec![0, 1],
                    property: RANGE_VALUE_VALUE,
                    old: Val::R8(0.0),
                    new: Val::R8(200.0),
                },
            ]
        );
    }

    #[test]
    fn word_and_line_boundaries() {
        let t = chars("Hello, big world");
        assert_eq!(boundaries(&t, Unit::Word), vec![0, 5, 7, 11, 16]);
        assert_eq!(enclosing(&t, 8, Unit::Word), (7, 11));
        assert_eq!(
            enclosing(&t, 16, Unit::Word),
            (11, 16),
            "the end: the last word"
        );
        assert_eq!(enclosing(&t, 3, Unit::Character), (3, 4));
        assert_eq!(enclosing(&t, 3, Unit::Line), (0, 16));
        assert_eq!(expand(&t, 2, Unit::Document), (0, 16));
        let lines = chars("ab\ncd\n");
        assert_eq!(boundaries(&lines, Unit::Line), vec![0, 3, 6]);
        assert_eq!(enclosing(&lines, 4, Unit::Line), (3, 6));
        assert_eq!(unit(0, &[]), Unit::Character);
        assert_eq!(unit(1, &[0, 3]), Unit::Format(&[0, 3]));
        assert_eq!(unit(4, &[]), Unit::Line);
        assert_eq!(unit(5, &[]), Unit::Document);
        let empty: Vec<char> = Vec::new();
        assert_eq!(enclosing(&empty, 0, Unit::Word), (0, 0));
    }

    /// `TextUnit_Character` is a grapheme cluster: a range expands to one,
    /// moves by one, and an endpoint steps over one, whatever it's made of.
    #[test]
    fn a_character_is_a_grapheme_cluster() {
        // a, a family (5 code points), a decomposed é (2), a flag (2), z.
        let t = chars("a\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}e\u{301}\u{1F1EF}\u{1F1F5}z");
        let ch = Unit::Character;
        assert_eq!(boundaries(&t, ch), [0, 1, 6, 8, 10, 11]);
        for at in 1..6 {
            assert_eq!(expand(&t, at, ch), (1, 6), "from inside the family");
        }
        assert_eq!(expand(&t, 7, ch), (6, 8));
        // By character from the start: each cluster once.
        let mut range = expand(&t, 0, ch);
        let mut seen = vec![range];
        loop {
            let (next, moved) = move_range(&t, range, ch, 1);
            if moved == 0 {
                break;
            }
            range = next;
            seen.push(range);
        }
        assert_eq!(seen, [(0, 1), (1, 6), (6, 8), (8, 10), (10, 11)]);
        assert_eq!(move_range(&t, (10, 11), ch, -2), ((6, 8), -2));
        // A caret (a degenerate range) and an endpoint step over clusters.
        assert_eq!(move_range(&t, (1, 1), ch, 1), ((6, 6), 1));
        assert_eq!(move_point(&t, 6, ch, -1), (1, -1));
        assert_eq!(move_endpoint(&t, (0, 1), 1, ch, 2), ((0, 8), 2));
        // A word keeps its last letter's accent; "\r\n" is one character.
        let w = chars("cafe\u{301} noir\r\nx");
        assert_eq!(boundaries(&w, Unit::Word), [0, 6, 12, 13]);
        assert_eq!(expand(&w, 2, Unit::Word), (0, 6));
        assert_eq!(expand(&w, 11, ch), (10, 12));
        // Plain text is a code point each, as before.
        assert_eq!(boundaries(&chars("abc"), ch), [0, 1, 2, 3]);
    }

    #[test]
    fn a_latin_word_in_text_without_spaces_is_a_word() {
        // "USB" and "メモリ" are two words, as to the caret; the space
        // after them goes with the second.
        let t = chars("USBメモリ x");
        assert_eq!(boundaries(&t, Unit::Word), [0, 3, 7, 8]);
        assert_eq!(expand(&t, 1, Unit::Word), (0, 3));
        assert_eq!(enclosing(&t, 4, Unit::Word), (3, 7));
        assert_eq!(move_range(&t, (0, 3), Unit::Word, 1), ((3, 7), 1));
        // Japanese by itself is one word, and so is Latin.
        assert_eq!(boundaries(&chars("東京タワーに行く"), Unit::Word), [0, 8]);
        assert_eq!(boundaries(&chars("caf\u{e9} noir"), Unit::Word), [0, 5, 9]);
    }

    #[test]
    fn moving_ranges_and_endpoints() {
        let t = chars("one two three");
        // A word range moved on by one word, and back past the start.
        assert_eq!(move_range(&t, (0, 4), Unit::Word, 1), ((4, 8), 1));
        assert_eq!(move_range(&t, (4, 8), Unit::Word, -5), ((0, 4), -1));
        // Not past the last word; a degenerate range reaches the end.
        assert_eq!(move_range(&t, (0, 4), Unit::Word, 9), ((8, 13), 2));
        assert_eq!(move_range(&t, (0, 0), Unit::Word, 9), ((13, 13), 3));
        assert_eq!(move_range(&t, (5, 5), Unit::Character, 2), ((7, 7), 2));
        // Endpoints cross boundaries; one moved past the other drags it.
        assert_eq!(
            move_endpoint(&t, (0, 0), 1, Unit::Character, 3),
            ((0, 3), 3)
        );
        assert_eq!(move_endpoint(&t, (0, 3), 0, Unit::Word, 2), ((8, 8), 2));
        assert_eq!(
            move_endpoint(&t, (4, 8), 0, Unit::Character, -9),
            ((0, 8), -4)
        );
        assert_eq!(
            move_endpoint(&t, (0, 13), 1, Unit::Document, 1),
            ((0, 13), 0)
        );
        assert_eq!(set_endpoint((4, 8), 1, 2), (2, 2));
    }

    #[test]
    fn boxes_and_find() {
        assert_eq!(
            range_boxes((10.0, 5.0, 100.0, 20.0), 10, (2, 5)),
            Some([30.0, 5.0, 30.0, 20.0])
        );
        assert_eq!(range_boxes((0.0, 0.0, 1.0, 1.0), 10, (3, 3)), None);
        let t = chars("Abc abc");
        assert_eq!(find_text(&t, (0, 7), "abc", false, false), Some((4, 7)));
        assert_eq!(find_text(&t, (0, 7), "abc", false, true), Some((0, 3)));
        assert_eq!(find_text(&t, (0, 7), "ABC", true, true), Some((4, 7)));
        assert_eq!(find_text(&t, (1, 6), "abc", false, true), None);
    }

    #[test]
    fn a_swap_raises_property_structure_and_notification_events() {
        let tree = |text: &str, on: bool, offset: f64, alert: bool| {
            let mut children = vec![
                A11yNode {
                    caret: Some(text.len()),
                    ..leaf(A11yRole::TextField, text)
                },
                A11yNode {
                    checked: Some(on),
                    ..leaf(A11yRole::CheckBox, "Remember")
                },
                A11yNode {
                    scroll: Some(scroll(offset, false)),
                    children: vec![A11yNode {
                        selected: on,
                        ..leaf(A11yRole::ListItem, "Row 0")
                    }],
                    ..leaf(A11yRole::Group, "")
                },
            ];
            if alert {
                children.push(leaf(A11yRole::Alert, "Saved"));
            }
            A11yNode {
                children,
                ..leaf(A11yRole::Window, "")
            }
        };
        let old = tree("a", false, 0.0, false);
        assert!(events(&old, &old).is_empty());
        let new = tree("ab", true, 100.0, true);
        assert_eq!(
            events(&old, &new),
            vec![
                UiaEvent::ChildrenInvalidated { path: vec![] },
                // The alert came in.
                UiaEvent::ChildAdded { path: vec![3] },
                UiaEvent::Automation {
                    path: vec![0],
                    id: TEXT_CHANGED
                },
                UiaEvent::Property {
                    path: vec![0],
                    property: VALUE_VALUE,
                    old: Val::Str("a".into()),
                    new: Val::Str("ab".into())
                },
                UiaEvent::Automation {
                    path: vec![0],
                    id: TEXT_SELECTION_CHANGED
                },
                UiaEvent::Property {
                    path: vec![1],
                    property: TOGGLE_STATE,
                    old: Val::I4(0),
                    new: Val::I4(1)
                },
                UiaEvent::Property {
                    path: vec![2],
                    property: SCROLL_VERTICAL_PERCENT,
                    old: Val::R8(0.0),
                    new: Val::R8(50.0)
                },
                UiaEvent::Property {
                    path: vec![2, 0],
                    property: SELECTION_ITEM_IS_SELECTED,
                    old: Val::Bool(false),
                    new: Val::Bool(true)
                },
                UiaEvent::ElementSelected { path: vec![2, 0] },
                UiaEvent::Notification {
                    path: vec![3],
                    text: "Saved".into()
                },
            ]
        );
        // A label renamed is a Name change.
        let a = A11yNode {
            children: vec![leaf(A11yRole::Text, "Rows tapped: 0")],
            ..leaf(A11yRole::Window, "")
        };
        let b = A11yNode {
            children: vec![leaf(A11yRole::Text, "Rows tapped: 1")],
            ..leaf(A11yRole::Window, "")
        };
        assert_eq!(
            events(&a, &b),
            vec![
                UiaEvent::Property {
                    path: vec![0],
                    property: NAME,
                    old: Val::Str("Rows tapped: 0".into()),
                    new: Val::Str("Rows tapped: 1".into())
                },
                UiaEvent::Automation {
                    path: vec![0],
                    id: TEXT_CHANGED
                },
            ]
        );
    }

    #[test]
    fn ranges_tables_and_text_attributes() {
        use crate::platform::access::{A11yCell, A11yFont, A11yRange, A11yTable};
        let slider = |value| A11yNode {
            range: Some(A11yRange {
                value,
                min: 0.0,
                max: 1.0,
                step: 0.05,
                rtl: false,
            }),
            ..leaf(A11yRole::Slider, "Volume")
        };
        let p = patterns(&slider(0.5));
        assert!(p.range_value && !p.value && !p.grid);
        assert_eq!(
            range_numbers(&slider(0.5)),
            Some((0.5, 0.0, 1.0, 0.05, 0.1))
        );
        let table = A11yNode {
            table: Some(A11yTable {
                rows: 3,
                columns: 2,
                frozen: 0,
            }),
            ..leaf(A11yRole::Table, "")
        };
        assert!(patterns(&table).grid);
        let cell = A11yNode {
            cell: Some(A11yCell { row: 1, column: 0 }),
            ..leaf(A11yRole::Cell, "x")
        };
        assert!(patterns(&cell).grid_item);
        assert!(!patterns(&leaf(A11yRole::Cell, "x")).grid_item);

        // A slider moved: its RangeValue.Value changed.
        let window = |n| A11yNode {
            children: vec![n],
            ..leaf(A11yRole::Window, "")
        };
        assert_eq!(
            events(&window(slider(0.5)), &window(slider(0.75))),
            vec![UiaEvent::Property {
                path: vec![0],
                property: RANGE_VALUE_VALUE,
                old: Val::R8(0.5),
                new: Val::R8(0.75)
            }]
        );

        let text = A11yNode {
            font: Some(A11yFont {
                family: Some("Segoe UI".into()),
                size: 14.0,
                weight: 700,
                italic: true,
            }),
            ..leaf(A11yRole::Text, "Bold")
        };
        assert_eq!(
            text_attribute(&text, FONT_NAME),
            Some(Val::Str("Segoe UI".into()))
        );
        assert_eq!(text_attribute(&text, FONT_SIZE), Some(Val::R8(10.5)));
        assert_eq!(text_attribute(&text, FONT_WEIGHT), Some(Val::I4(700)));
        assert_eq!(text_attribute(&text, IS_ITALIC), Some(Val::Bool(true)));
        assert_eq!(text_attribute(&text, IS_READ_ONLY), Some(Val::Bool(true)));
        assert_eq!(text_attribute(&text, 40008), None, "not one it knows");
        assert_eq!(text_attribute(&leaf(A11yRole::Text, "x"), FONT_NAME), None);
    }

    /// "Rich bold link bonjour": plain, bold, plain, a blue underlined
    /// link, plain, italic French.
    fn rich() -> A11yNode {
        use crate::platform::access::{A11yFont, A11yRuns};
        let font = |weight, italic| A11yFont {
            family: Some("Segoe UI".into()),
            size: 16.0,
            weight,
            italic,
        };
        let plain = |s, e| A11yTextRun::plain((s, e), font(400, false));
        let runs = vec![
            plain(0, 5),
            A11yTextRun::plain((5, 9), font(700, false)),
            plain(9, 10),
            A11yTextRun {
                underline: true,
                color: Some([0x1a, 0x5f, 0xd0, 0xff]),
                link: Some("https://stipple.rs".into()),
                ..plain(10, 14)
            },
            plain(14, 15),
            A11yTextRun {
                language: Some("fr".into()),
                ..A11yTextRun::plain((15, 22), font(400, true))
            },
        ];
        A11yNode {
            font: Some(font(400, false)),
            runs: A11yRuns::fixed(runs),
            ..leaf(A11yRole::Text, "Rich bold link bonjour")
        }
    }

    #[test]
    fn text_attributes_by_run() {
        let n = rich();
        let lcid = |tag: &str| (tag == "fr").then_some(0x040c);
        let at = |attr, range| range_attribute(&n, attr, range, &lcid);
        let v = |v| Some(Attr::Val(v));
        assert_eq!(at(FONT_WEIGHT, (5, 9)), v(Val::I4(700)));
        assert_eq!(at(FONT_WEIGHT, (0, 5)), v(Val::I4(400)));
        assert_eq!(at(FONT_WEIGHT, (3, 7)), Some(Attr::Mixed));
        assert_eq!(at(FONT_WEIGHT, (6, 6)), v(Val::I4(700)), "the caret's run");
        assert_eq!(at(FONT_NAME, (0, 22)), v(Val::Str("Segoe UI".into())));
        assert_eq!(at(UNDERLINE_STYLE, (10, 14)), v(Val::I4(1)));
        assert_eq!(at(UNDERLINE_STYLE, (9, 14)), Some(Attr::Mixed));
        assert_eq!(at(STRIKETHROUGH_STYLE, (0, 22)), v(Val::I4(0)));
        assert_eq!(at(FOREGROUND_COLOR, (10, 14)), v(Val::I4(0x00d0_5f1a)));
        assert_eq!(at(FOREGROUND_COLOR, (0, 5)), None, "plain text says none");
        assert_eq!(at(BACKGROUND_COLOR, (0, 22)), None);
        assert_eq!(at(CULTURE, (15, 22)), v(Val::I4(0x040c)));
        assert_eq!(at(CULTURE, (10, 22)), Some(Attr::Mixed));
        assert_eq!(at(IS_ITALIC, (16, 18)), v(Val::Bool(true)));
        assert_eq!(at(IS_READ_ONLY, (0, 1)), v(Val::Bool(true)));
        assert_eq!(at(40013, (0, 1)), None, "not one it knows");

        let bold = |v: &Val| *v == Val::I4(700);
        let plain = |v: &Val| *v == Val::I4(400);
        let find = |range, backward, want: &dyn Fn(&Val) -> bool| {
            find_attribute(&n, FONT_WEIGHT, range, backward, want, &lcid)
        };
        assert_eq!(find((0, 22), false, &bold), Some((5, 9)));
        assert_eq!(find((6, 22), false, &bold), Some((6, 9)), "clipped");
        assert_eq!(find((9, 22), false, &bold), None);
        // Neighbouring runs that match join: weight 400 from 9 to the end.
        assert_eq!(find((0, 22), true, &plain), Some((9, 22)));
        assert_eq!(find((0, 22), false, &plain), Some((0, 5)));

        let b = format_bounds(&n);
        assert_eq!(b, vec![0, 5, 9, 10, 14, 15, 22]);
        let t = chars(&n.name);
        let f = unit(1, &b);
        assert_eq!(expand(&t, 6, f), (5, 9));
        assert_eq!(move_range(&t, (5, 9), f, 2), ((10, 14), 2));
        assert_eq!(move_endpoint(&t, (0, 0), 1, f, 1), ((0, 5), 1));
        // Text drawn alike is one run.
        let one = A11yNode {
            font: rich().font,
            ..leaf(A11yRole::Text, "abc")
        };
        assert_eq!(format_bounds(&one), vec![0, 3]);
    }

    #[test]
    fn a_provider_of_an_earlier_tree_reads_its_node_where_it_is_now() {
        let row = |identity, name: &str, on| A11yNode {
            identity,
            checked: Some(on),
            ..leaf(A11yRole::CheckBox, name)
        };
        let list = |rows| A11yNode {
            children: vec![A11yNode {
                identity: 5,
                children: rows,
                ..leaf(A11yRole::List, "")
            }],
            ..leaf(A11yRole::Window, "")
        };
        // A client got "Wrap"'s provider from this tree, at [0, 1].
        let built = list(vec![row(10, "Bold", false), row(11, "Wrap", true)]);
        let wrap = built.at_path(&[0, 1]).unwrap().identity;
        // Since, a row came in above it and it was turned off.
        let now = list(vec![
            row(12, "Mono", true),
            row(10, "Bold", false),
            row(11, "Wrap", false),
        ]);
        let path = current_path(&now, wrap).expect("still there");
        assert_eq!(path, [0, 2]);
        let n = now.at_path(&path).unwrap();
        assert_eq!((uia_name(&now, n).as_str(), toggle_state(n)), ("Wrap", 0));
        // Its own place has its neighbour now, and its own tree what it was.
        assert_eq!(now.at_path(&[0, 1]).unwrap().name, "Bold");
        assert_eq!(toggle_state(built.at_path(&[0, 1]).unwrap()), 1);
        // Deleted: nothing to read.
        let gone = list(vec![row(12, "Mono", true), row(10, "Bold", false)]);
        assert_eq!(current_path(&gone, wrap), None);
        // The window is the window, whatever its first node.
        assert_eq!(current_path(&now, built.root_identity()), Some(vec![]));
    }

    #[test]
    fn a_row_arriving_above_others_invalidates_its_list_and_nothing_else() {
        let row = |identity, name: &str, on| A11yNode {
            identity,
            checked: Some(on),
            ..leaf(A11yRole::CheckBox, name)
        };
        let list = |rows| A11yNode {
            children: vec![A11yNode {
                identity: 5,
                children: rows,
                ..leaf(A11yRole::List, "")
            }],
            ..leaf(A11yRole::Window, "")
        };
        let old = list(vec![row(10, "Bold", false), row(11, "Wrap", true)]);
        let new = list(vec![
            row(12, "Mono", true),
            row(10, "Bold", false),
            row(11, "Wrap", true),
        ]);
        // By place, both rows would have been renamed and toggled.
        assert_eq!(
            events(&old, &new),
            vec![
                UiaEvent::ChildrenInvalidated { path: vec![0] },
                UiaEvent::ChildAdded { path: vec![0, 0] },
            ]
        );
        // A moved row that toggled: its own old state, where it is now.
        let mut toggled = new.clone();
        toggled.children[0].children[2].checked = Some(false);
        let found = events(&old, &toggled);
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(matches!(
            &found[2],
            UiaEvent::Property { path, property: TOGGLE_STATE, old: Val::I4(1), new: Val::I4(0) }
                if path == &[0, 2]
        ));
    }

    #[test]
    fn children_that_come_in_are_added_by_themselves_and_those_that_go_by_their_container() {
        let node = |identity, role, children| A11yNode {
            identity,
            children,
            ..leaf(role, "")
        };
        let button = |identity| node(identity, A11yRole::Button, vec![]);
        // A window's content, then a toast coming in: the content goes a
        // level down, under a new node, with the toast's layer beside it.
        let content = || vec![button(10), button(11), button(12), button(13), button(14)];
        let old = node(0, A11yRole::Window, content());
        let new = node(
            0,
            A11yRole::Window,
            vec![
                node(20, A11yRole::Group, content()),
                node(
                    21,
                    A11yRole::Group,
                    vec![node(22, A11yRole::Alert, vec![button(23)])],
                ),
            ],
        );
        let structure: Vec<UiaEvent> = events(&old, &new)
            .into_iter()
            .filter(|e| !matches!(e, UiaEvent::Notification { .. }))
            .collect();
        assert_eq!(
            structure,
            vec![
                UiaEvent::ChildrenInvalidated { path: vec![] },
                // Five went from the root: one event for them.
                UiaEvent::ChildrenBulkRemoved { path: vec![] },
                // The two that came in each say so themselves, from below
                // the root: the content's new parent and the toast's layer.
                UiaEvent::ChildAdded { path: vec![0] },
                UiaEvent::ChildAdded { path: vec![1] },
            ]
        );

        // A few going: the container names each by its identity.
        let list = |rows: &[u64]| {
            node(
                0,
                A11yRole::Window,
                vec![node(
                    5,
                    A11yRole::List,
                    rows.iter().map(|&r| button(r)).collect(),
                )],
            )
        };
        assert_eq!(
            events(&list(&[1, 2, 3, 4]), &list(&[2, 4])),
            vec![
                UiaEvent::ChildrenInvalidated { path: vec![0] },
                UiaEvent::ChildRemoved {
                    path: vec![0],
                    identity: 1
                },
                UiaEvent::ChildRemoved {
                    path: vec![0],
                    identity: 3
                },
            ]
        );
        // Many coming in at once: one bulk event on their container.
        assert_eq!(
            events(&list(&[1]), &list(&[1, 2, 3, 4, 5])),
            vec![
                UiaEvent::ChildrenInvalidated { path: vec![0] },
                UiaEvent::ChildrenBulkAdded { path: vec![0] },
            ]
        );
        // Moved among their siblings: none came or went.
        assert_eq!(
            events(&list(&[1, 2, 3]), &list(&[3, 1, 2])),
            vec![UiaEvent::ChildrenInvalidated { path: vec![0] }]
        );
        // Each is raised on the node its path names in the new tree.
        assert_eq!(UiaEvent::ChildAdded { path: vec![0, 2] }.path(), [0, 2]);
    }

    #[test]
    fn a_runtime_id_is_the_identity_in_halves_after_the_append_marker() {
        assert_eq!(
            runtime_id(0x1234_5678_9abc_def0),
            [APPEND_RUNTIME_ID, 0x1234_5678, 0x9abc_def0_u32 as i32]
        );
        assert_eq!(runtime_id(7), [3, 0, 7]);
    }
}
