//! Apple's `morx` glyph metamorphosis table (AAT), read by hand: the
//! substitutions of the fonts that keep theirs there (Apple Color Emoji's
//! skin tones, flags, keycaps and ZWJ sequences, Geeza Pro's joining
//! forms, the ligatures of Apple's Hebrew fonts, the syllables of its
//! Indic, Thai and Tibetan fonts).
//!
//! A `morx` table is a list of chains, each a list of subtables applied in
//! turn to the whole glyph run when their feature flags are among the
//! chain's defaults. All five kinds are read: rearrangement (0),
//! contextual (1), ligature (2), noncontextual (4) and insertion (5). The
//! state machine drivers follow Apple's TrueType Reference Manual and
//! HarfBuzz's behaviour where the manual is vague (end of text, a mark
//! never set, a ligature stack running out, where an insertion leaves the
//! glyph pointer). Only the chain defaults are applied (no feature
//! selection, as HarfBuzz applies them), for horizontal text.
//!
//! The glyphs come in logical order. A subtable runs over them in layout
//! order, which is left to right (so a right-to-left run's glyphs in
//! reverse), else in logical order where its coverage says so, and
//! backwards from either where it says that: as HarfBuzz and Core Text run
//! it. Apple's right-to-left fonts mark theirs "backwards" (Geeza Pro,
//! Raanana), which in a right-to-left run is the logical order.

/// Glyph id marking a glyph a ligature consumed, as HarfBuzz marks it.
pub(crate) const DELETED: u16 = 0xFFFF;

/// Classes every extended state table reserves.
const END_OF_TEXT: u16 = 0;
const OUT_OF_BOUNDS: u16 = 1;
const DELETED_GLYPH: u16 = 2;

/// Coverage bits of a subtable.
const VERTICAL: u32 = 0x8000_0000;
const BACKWARDS: u32 = 0x4000_0000;
const ALL_DIRECTIONS: u32 = 0x2000_0000;
const LOGICAL: u32 = 0x1000_0000;

/// Entry flags shared by the state machines.
const DONT_ADVANCE: u16 = 0x4000;

/// How many glyphs a ligature subtable remembers as components.
const STACK: usize = 64;

/// How many steps a run of `len` glyphs may take through its subtables
/// without advancing, and how many glyphs it may grow to: HarfBuzz's
/// bounds (`HB_BUFFER_MAX_OPS_FACTOR`, `HB_BUFFER_MAX_LEN_FACTOR` and
/// their minimums), against tables that never advance or insert forever.
fn limit(len: usize) -> usize {
    len.saturating_mul(64).max(16384)
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        b.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        b.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

/// The `tag` table of the face whose table directory starts at `header` in
/// `bytes` (0 for a lone font; a collection's per-face offset otherwise).
pub(crate) fn find_table<'a>(bytes: &'a [u8], header: usize, tag: &[u8; 4]) -> Option<&'a [u8]> {
    let n = be16(bytes, header.checked_add(4)?)? as usize;
    for i in 0..n {
        let rec = header + 12 + i * 16;
        if bytes.get(rec..rec + 4)? == tag {
            let off = be32(bytes, rec + 8)? as usize;
            let len = be32(bytes, rec + 12)? as usize;
            return bytes.get(off..off.checked_add(len)?);
        }
    }
    None
}

/// Whether `morx` is a `morx` table stipple applies (version 2 or 3), which
/// then shapes the font in place of its `GSUB`.
pub(crate) fn usable(morx: &[u8]) -> bool {
    matches!(be16(morx, 0), Some(2 | 3))
}

/// Where face `index` of a collection starts (0 for a lone font).
pub(crate) fn face_header(bytes: &[u8], index: Option<u32>) -> usize {
    match index {
        Some(i) if bytes.get(0..4) == Some(b"ttcf") => {
            be32(bytes, 12 + i as usize * 4).unwrap_or(0) as usize
        }
        _ => 0,
    }
}

/// An AAT lookup table (formats 0, 2, 4, 6, 8 and 10) at the start of `t`:
/// the value for `glyph`, if the table has one.
pub(crate) fn lookup(t: &[u8], glyph: u16, num_glyphs: u16) -> Option<u16> {
    lookup_sized(t, glyph, num_glyphs, 2).map(|v| v as u16)
}

/// [`lookup`] for a table whose values are `size` bytes long (2 or 4; in
/// format 10, whatever the table says).
pub(crate) fn lookup_sized(t: &[u8], glyph: u16, num_glyphs: u16, size: usize) -> Option<u32> {
    let format = be16(t, 0)?;
    let g = glyph as usize;
    let value = |at: usize| match size {
        4 => be32(t, at),
        _ => be16(t, at).map(u32::from),
    };
    match format {
        // Simple array, one value per glyph.
        0 => {
            if glyph >= num_glyphs {
                return None;
            }
            value(2 + g * size)
        }
        // Segments mapping a range to one value (2), or to an array of
        // values (4).
        2 | 4 => {
            let unit = be16(t, 2)? as usize;
            let n = be16(t, 4)? as usize;
            if unit < 4 + if format == 2 { size } else { 2 } {
                return None;
            }
            let (mut lo, mut hi) = (0usize, n);
            while lo < hi {
                let mid = (lo + hi) / 2;
                let rec = 12 + mid * unit;
                let last = be16(t, rec)?;
                let first = be16(t, rec + 2)?;
                if glyph > last {
                    lo = mid + 1;
                } else if glyph < first {
                    hi = mid;
                } else {
                    if last == 0xFFFF && first == 0xFFFF {
                        return None; // the terminating segment
                    }
                    return if format == 2 {
                        value(rec + 4)
                    } else {
                        let at = be16(t, rec + 4)? as usize;
                        value(at + (glyph - first) as usize * size)
                    };
                }
            }
            None
        }
        // Single glyphs, each with its value.
        6 => {
            let unit = be16(t, 2)? as usize;
            let n = be16(t, 4)? as usize;
            if unit < 2 + size {
                return None;
            }
            let (mut lo, mut hi) = (0usize, n);
            while lo < hi {
                let mid = (lo + hi) / 2;
                let rec = 12 + mid * unit;
                let at = be16(t, rec)?;
                match glyph.cmp(&at) {
                    std::cmp::Ordering::Greater => lo = mid + 1,
                    std::cmp::Ordering::Less => hi = mid,
                    std::cmp::Ordering::Equal => {
                        return if at == 0xFFFF { None } else { value(rec + 2) };
                    }
                }
            }
            None
        }
        // A trimmed array: values for a run of glyphs.
        8 => {
            let first = be16(t, 2)?;
            let count = be16(t, 4)?;
            let i = glyph.checked_sub(first)?;
            if i >= count {
                return None;
            }
            value(6 + i as usize * size)
        }
        // The same, with values of 1, 2, 4 or 8 bytes (only the low 32
        // bits are wanted here).
        10 => {
            let size = be16(t, 2)? as usize;
            let first = be16(t, 4)?;
            let count = be16(t, 6)?;
            let i = glyph.checked_sub(first)?;
            if i >= count || !matches!(size, 1 | 2 | 4 | 8) {
                return None;
            }
            let at = 8 + i as usize * size;
            let bytes = t.get(at..at + size)?;
            let mut v: u64 = 0;
            for &b in bytes {
                v = (v << 8) | b as u64;
            }
            Some(v as u32)
        }
        _ => None,
    }
}

/// An extended state table's header (`STXHeader`): `t` starts at it.
struct StateTable<'a> {
    t: &'a [u8],
    classes: u32,
    class_table: usize,
    states: usize,
    entries: usize,
    num_glyphs: u16,
}

impl<'a> StateTable<'a> {
    fn new(t: &'a [u8], num_glyphs: u16) -> Option<Self> {
        Some(Self {
            t,
            classes: be32(t, 0)?,
            class_table: be32(t, 4)? as usize,
            states: be32(t, 8)? as usize,
            entries: be32(t, 12)? as usize,
            num_glyphs,
        })
    }

    fn class(&self, glyph: u16) -> u16 {
        if glyph == DELETED {
            return DELETED_GLYPH;
        }
        self.t
            .get(self.class_table..)
            .and_then(|t| lookup(t, glyph, self.num_glyphs))
            .unwrap_or(OUT_OF_BOUNDS)
    }

    /// The entry index for `state` and `class`.
    fn entry(&self, state: u16, class: u16) -> Option<u16> {
        let class = if (class as u32) < self.classes {
            class
        } else {
            OUT_OF_BOUNDS
        };
        let at = self.states + (state as usize * self.classes as usize + class as usize) * 2;
        be16(self.t, at)
    }

    /// Entry `i`'s bytes, entries being `size` bytes each.
    fn entry_data(&self, i: u16, size: usize) -> Option<&'a [u8]> {
        let at = self.entries + i as usize * size;
        self.t.get(at..at + size)
    }
}

/// A state machine's actions: `transition` sees the glyph at `*i` (or the
/// end of text, at `*i == glyphs.len()`) with the entry its state and class
/// chose. Only an insertion changes how many glyphs there are, and moves
/// `*i`.
trait Machine {
    /// Bytes per entry, `newState` and `flags` first.
    const ENTRY: usize;
    fn transition(
        &mut self,
        glyphs: &mut Vec<u16>,
        i: &mut usize,
        flags: u16,
        entry: &[u8],
        budget: &mut Budget,
    );
}

/// What is left of a run's [limits](limit): steps without advancing, and
/// room to insert glyphs in.
struct Budget {
    ops: usize,
    max_len: usize,
}

/// Run `machine` over `glyphs` through `table`.
fn drive<M: Machine>(
    table: &StateTable<'_>,
    glyphs: &mut Vec<u16>,
    machine: &mut M,
    budget: &mut Budget,
) {
    let mut state: u16 = 0;
    let mut i = 0usize;
    loop {
        let class = if i < glyphs.len() {
            table.class(glyphs[i])
        } else {
            END_OF_TEXT
        };
        let Some(e) = table.entry(state, class) else {
            return;
        };
        let Some(entry) = table.entry_data(e, M::ENTRY) else {
            return;
        };
        let new_state = u16::from_be_bytes([entry[0], entry[1]]);
        let flags = u16::from_be_bytes([entry[2], entry[3]]);
        machine.transition(glyphs, &mut i, flags, entry, budget);
        state = new_state;
        if i >= glyphs.len() {
            return;
        }
        if flags & DONT_ADVANCE == 0 || budget.ops == 0 {
            i += 1;
        } else {
            budget.ops -= 1;
        }
    }
}

/// Type 0: swap glyphs at the ends of a marked range.
struct Rearrangement {
    start: usize,
    end: usize,
}

impl Machine for Rearrangement {
    const ENTRY: usize = 4;
    fn transition(
        &mut self,
        glyphs: &mut Vec<u16>,
        i: &mut usize,
        flags: u16,
        _: &[u8],
        _: &mut Budget,
    ) {
        let i = *i;
        const MARK_FIRST: u16 = 0x8000;
        const MARK_LAST: u16 = 0x2000;
        // Per verb: how many glyphs move from the start (high nibble) and
        // the end (low), 3 meaning two that also swap.
        const MAP: [u8; 16] = [
            0x00, 0x10, 0x01, 0x11, 0x20, 0x30, 0x02, 0x03, 0x12, 0x13, 0x21, 0x31, 0x22, 0x32,
            0x23, 0x33,
        ];
        let len = glyphs.len();
        if flags & MARK_FIRST != 0 {
            self.start = i;
        }
        if flags & MARK_LAST != 0 {
            self.end = (i + 1).min(len);
        }
        let verb = (flags & 0xF) as usize;
        if verb == 0 || self.start >= self.end || self.end > len {
            return;
        }
        let m = MAP[verb];
        let l = 2.min(m >> 4) as usize;
        let r = 2.min(m & 0xF) as usize;
        let (start, end) = (self.start, self.end);
        if end - start < l + r {
            return;
        }
        let left: Vec<u16> = glyphs[start..start + l].to_vec();
        let right: Vec<u16> = glyphs[end - r..end].to_vec();
        let middle: Vec<u16> = glyphs[start + l..end - r].to_vec();
        let mut out = right;
        out.extend(middle);
        out.extend(left);
        glyphs[start..end].copy_from_slice(&out);
        if m >> 4 == 3 {
            glyphs.swap(end - 1, end - 2);
        }
        if m & 0xF == 3 {
            glyphs.swap(start, start + 1);
        }
    }
}

/// Type 1: substitute the current glyph and a marked earlier one through
/// lookup tables the entry names.
struct Contextual<'a> {
    /// The subtable's list of lookup table offsets.
    subs: &'a [u8],
    num_glyphs: u16,
    mark: usize,
    mark_set: bool,
}

impl Contextual<'_> {
    fn substitute(&self, index: u16, glyph: u16) -> Option<u16> {
        if index == 0xFFFF || glyph == DELETED {
            return None;
        }
        let off = be32(self.subs, index as usize * 4)? as usize;
        lookup(self.subs.get(off..)?, glyph, self.num_glyphs)
    }
}

impl Machine for Contextual<'_> {
    const ENTRY: usize = 8;
    fn transition(
        &mut self,
        glyphs: &mut Vec<u16>,
        i: &mut usize,
        flags: u16,
        entry: &[u8],
        _: &mut Budget,
    ) {
        let i = *i;
        const SET_MARK: u16 = 0x8000;
        let len = glyphs.len();
        if len == 0 || (i >= len && !self.mark_set) {
            return;
        }
        let mark_index = u16::from_be_bytes([entry[4], entry[5]]);
        let current_index = u16::from_be_bytes([entry[6], entry[7]]);
        if self.mark < len
            && let Some(g) = self.substitute(mark_index, glyphs[self.mark])
        {
            glyphs[self.mark] = g;
        }
        let at = i.min(len - 1);
        if let Some(g) = self.substitute(current_index, glyphs[at]) {
            glyphs[at] = g;
        }
        if flags & SET_MARK != 0 {
            self.mark_set = true;
            self.mark = i;
        }
    }
}

/// Type 2: glyphs pushed as components, joined into a ligature by actions
/// that sum each component's value into an index of the ligature list.
struct Ligature<'a> {
    actions: &'a [u8],
    components: &'a [u8],
    ligatures: &'a [u8],
    stack: [usize; STACK],
    len: usize,
}

impl Machine for Ligature<'_> {
    const ENTRY: usize = 6;
    fn transition(
        &mut self,
        glyphs: &mut Vec<u16>,
        i: &mut usize,
        flags: u16,
        entry: &[u8],
        _: &mut Budget,
    ) {
        let i = *i;
        const SET_COMPONENT: u16 = 0x8000;
        const PERFORM_ACTION: u16 = 0x2000;
        const LAST: u32 = 0x8000_0000;
        const STORE: u32 = 0x4000_0000;
        if flags & SET_COMPONENT != 0 {
            // The same glyph twice (after a "don't advance") counts once.
            if self.len > 0 && self.stack[(self.len - 1) % STACK] == i {
                self.len -= 1;
            }
            self.stack[self.len % STACK] = i;
            self.len += 1;
        }
        if flags & PERFORM_ACTION == 0 || self.len == 0 || i >= glyphs.len() {
            return;
        }
        let mut action_at = u16::from_be_bytes([entry[4], entry[5]]) as usize * 4;
        let mut cursor = self.len;
        let mut ligature_idx: u32 = 0;
        loop {
            if cursor == 0 {
                // The stack ran out: forget it.
                self.len = 0;
                return;
            }
            cursor -= 1;
            let pos = self.stack[cursor % STACK];
            let Some(action) = be32(self.actions, action_at) else {
                return;
            };
            let Some(&glyph) = glyphs.get(pos) else {
                return;
            };
            // A 30-bit signed offset added to the glyph id.
            let mut offset = action & 0x3FFF_FFFF;
            if offset & 0x2000_0000 != 0 {
                offset |= 0xC000_0000;
            }
            let component = (glyph as u32).wrapping_add(offset) as usize;
            let Some(value) = be16(self.components, component.wrapping_mul(2)) else {
                return;
            };
            ligature_idx = ligature_idx.wrapping_add(value as u32);
            if action & (STORE | LAST) != 0 {
                let Some(lig) = be16(self.ligatures, ligature_idx as usize * 2) else {
                    return;
                };
                glyphs[pos] = lig;
                // The components after this one are part of it.
                while self.len - 1 > cursor {
                    self.len -= 1;
                    let p = self.stack[self.len % STACK];
                    if let Some(g) = glyphs.get_mut(p) {
                        *g = DELETED;
                    }
                }
            }
            action_at += 4;
            if action & LAST != 0 {
                return;
            }
        }
    }
}

/// Type 5: glyphs inserted before or after the current glyph and a marked
/// earlier one, from the subtable's list of glyphs, as HarfBuzz inserts
/// them: after a glyph unless the entry says before, the "kashida-like"
/// flags (where the glyphs would go in justification) not read. The
/// glyph pointer ends past what was inserted at the current glyph, or, the
/// entry saying not to advance, on the first of it (an insertion after the
/// current glyph: on that glyph).
struct Insertion<'a> {
    /// The subtable's list of glyphs to insert.
    glyphs: &'a [u8],
    mark: usize,
}

impl Insertion<'_> {
    /// `count` glyphs from the list at `index`, put in `glyphs` at `at`, if
    /// the list has them and the run has room: how many went in.
    fn insert(
        &self,
        glyphs: &mut Vec<u16>,
        at: usize,
        index: u16,
        count: usize,
        budget: &mut Budget,
    ) -> usize {
        let start = usize::from(index) * 2;
        let Some(list) = self.glyphs.get(start..start + count * 2) else {
            return 0;
        };
        if count > budget.ops || glyphs.len() + count > budget.max_len || at > glyphs.len() {
            return 0;
        }
        budget.ops -= count;
        let new = list
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| u16::from_be_bytes(b));
        glyphs.splice(at..at, new);
        count
    }
}

impl Machine for Insertion<'_> {
    const ENTRY: usize = 8;
    fn transition(
        &mut self,
        glyphs: &mut Vec<u16>,
        i: &mut usize,
        flags: u16,
        entry: &[u8],
        budget: &mut Budget,
    ) {
        const SET_MARK: u16 = 0x8000;
        const CURRENT_BEFORE: u16 = 0x0800;
        const MARKED_BEFORE: u16 = 0x0400;
        let current = u16::from_be_bytes([entry[4], entry[5]]);
        let marked = u16::from_be_bytes([entry[6], entry[7]]);
        if current == 0xFFFF && marked == 0xFFFF {
            if flags & SET_MARK != 0 {
                self.mark = *i;
            }
            return;
        }
        // Where the current glyph was, which a mark set here points at
        // even when glyphs went in before it.
        let mark_at = *i;
        if marked != 0xFFFF {
            let count = usize::from(flags & 0x1F);
            let end = *i;
            let mark = self.mark.min(glyphs.len());
            let at = match flags & MARKED_BEFORE != 0 || mark == glyphs.len() {
                true => mark,
                false => mark + 1,
            };
            let n = self.insert(glyphs, at, marked, count, budget);
            *i = (end + n).min(glyphs.len());
        }
        if flags & SET_MARK != 0 {
            self.mark = mark_at;
        }
        if current != 0xFFFF {
            let count = usize::from((flags >> 5) & 0x1F);
            let end = *i;
            let at = match flags & CURRENT_BEFORE != 0 || end == glyphs.len() {
                true => end,
                false => end + 1,
            };
            let n = self.insert(glyphs, at, current, count, budget);
            *i = if flags & DONT_ADVANCE != 0 {
                end
            } else {
                end + n
            };
        }
    }
}

/// Apply `morx` table `morx` to `glyphs` (of a font with `num_glyphs`
/// glyphs), in logical order, of a run set right to left or not (`rtl`):
/// the glyphs it makes of them, in logical order, those a ligature took
/// left in as [`DELETED`] (`kerx` and Apple's `kern` see them, as
/// HarfBuzz keeps them for its tables; nothing draws them).
pub(crate) fn apply(morx: &[u8], num_glyphs: u16, glyphs: &[u16], rtl: bool) -> Vec<u16> {
    let mut g = glyphs.to_vec();
    let mut budget = Budget {
        ops: limit(glyphs.len()),
        max_len: limit(glyphs.len()),
    };
    let version = be16(morx, 0).unwrap_or(0);
    if (2..=3).contains(&version)
        && let Some(chains) = be32(morx, 4)
    {
        let mut at = 8usize;
        for _ in 0..chains {
            let Some(len) = apply_chain(morx, at, num_glyphs, &mut g, rtl, &mut budget) else {
                break;
            };
            at += len;
        }
    }
    g
}

/// One chain at `at`: its subtables applied to `glyphs`. The chain's length.
fn apply_chain(
    morx: &[u8],
    at: usize,
    num_glyphs: u16,
    glyphs: &mut Vec<u16>,
    rtl: bool,
    budget: &mut Budget,
) -> Option<usize> {
    let flags = be32(morx, at)?;
    let length = be32(morx, at + 4)? as usize;
    let features = be32(morx, at + 8)? as usize;
    let subtables = be32(morx, at + 12)?;
    let chain = morx.get(at..at.checked_add(length)?)?;
    let mut sub = 16 + features.checked_mul(12)?;
    for _ in 0..subtables {
        let len = be32(chain, sub)? as usize;
        let coverage = be32(chain, sub + 4)?;
        let sub_flags = be32(chain, sub + 8)?;
        if len < 12 {
            break;
        }
        let body = chain.get(sub + 12..sub + len)?;
        let horizontal = coverage & ALL_DIRECTIONS != 0 || coverage & VERTICAL == 0;
        if sub_flags & flags != 0 && horizontal {
            // Layout order is the logical order reversed in a right-to-left
            // run; backwards, the other way.
            let backwards = coverage & BACKWARDS != 0;
            let reverse = match coverage & LOGICAL != 0 {
                true => backwards,
                false => backwards != rtl,
            };
            if reverse {
                glyphs.reverse();
            }
            apply_subtable(coverage & 0xFF, body, num_glyphs, glyphs, budget);
            if reverse {
                glyphs.reverse();
            }
        }
        sub += len;
    }
    Some(length)
}

fn apply_subtable(
    kind: u32,
    body: &[u8],
    num_glyphs: u16,
    glyphs: &mut Vec<u16>,
    budget: &mut Budget,
) {
    let part = |at: usize| be32(body, at).and_then(|o| body.get(o as usize..));
    match kind {
        0 => {
            if let Some(table) = StateTable::new(body, num_glyphs) {
                let mut m = Rearrangement { start: 0, end: 0 };
                drive(&table, glyphs, &mut m, budget);
            }
        }
        1 => {
            let (Some(table), Some(subs)) = (StateTable::new(body, num_glyphs), part(16)) else {
                return;
            };
            let mut m = Contextual {
                subs,
                num_glyphs,
                mark: 0,
                mark_set: false,
            };
            drive(&table, glyphs, &mut m, budget);
        }
        2 => {
            let Some(table) = StateTable::new(body, num_glyphs) else {
                return;
            };
            let (Some(actions), Some(components), Some(ligatures)) = (part(16), part(20), part(24))
            else {
                return;
            };
            let mut m = Ligature {
                actions,
                components,
                ligatures,
                stack: [0; STACK],
                len: 0,
            };
            drive(&table, glyphs, &mut m, budget);
        }
        4 => {
            for g in glyphs.iter_mut() {
                if *g != DELETED
                    && let Some(n) = lookup(body, *g, num_glyphs)
                {
                    *g = n;
                }
            }
        }
        5 => {
            let (Some(table), Some(list)) = (StateTable::new(body, num_glyphs), part(16)) else {
                return;
            };
            let mut m = Insertion {
                glyphs: list,
                mark: 0,
            };
            drive(&table, glyphs, &mut m, budget);
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "morx_tests.rs"]
mod tests;
