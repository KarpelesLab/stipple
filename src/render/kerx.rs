//! Apple's `kerx` extended kerning table (AAT), and Apple's version of the
//! `kern` table, read by hand: the kerning (and, for some, the placing of
//! marks) of fonts that keep it there rather than in `GPOS`.
//!
//! On macOS 26 `kerx` is in Helvetica Neue's bold, italic, light,
//! condensed and ultralight italic faces, Helvetica Light, the interface
//! face of Hiragino Sans W8, and Apple's Indic MN and Sangam MN fonts,
//! Myanmar MN and Arial Hebrew. Its subtables are read as HarfBuzz reads
//! them (`hb-aat-layout-kerx-table.hh`), all of their formats:
//!
//! - 0, a sorted list of glyph pairs;
//! - 2, an array of class pairs, each glyph's class looked up in an AAT
//!   lookup table (the class values are byte offsets into the array; a
//!   glyph a class table leaves out has no kerning);
//! - 6, the same with row and column indices (no font here has it);
//! - 1, a state machine that kerns the glyphs it pushes on a stack with a
//!   list of values (Kannada MN, Arial Hebrew);
//! - 4, a state machine that attaches a glyph to a marked one by anchor
//!   points from the font's `ankr` table, or by coordinates (the vowel
//!   signs and reph of the Indic MN fonts, the points of Arial Hebrew); by
//!   the glyph outline's control points (which needs the outlines), not.
//!
//! Left out: vertical subtables (stipple sets text horizontally), those of
//! a variation font (`tupleCount` above 0, which none here is), a pair
//! subtable (0, 2, 6) marked to run backwards or cross-stream, which
//! HarfBuzz skips too, and where `GPOS` positions the run as well, a state
//! machine or cross-stream subtable ("only simple, in-stream kerning may
//! run alongside `GPOS`"). A state machine runs in layout order, left to
//! right, or backwards where it says so.
//!
//! Apple's `kern` table (version 1.0, its subtables with 32-bit lengths),
//! which `oxideav-ttf` doesn't decode, is read here too: format 0 as
//! `kerx`'s (Helvetica, Times, Optima, Baskerville, Didot, Gill Sans,
//! Hoefler Text, American Typewriter, Zapfino, Baghdad), format 1, the
//! older state machine (Geeza Pro, Farisi, Waseem, whose cross-stream
//! subtables raise and lower the letters of a word, each shift carried on
//! to the letters after it), format 2, classes in 16-bit tables (Apple
//! Chancery), and format 3, classes by index (Skia). It kerns as a `kern`
//! table does, where `GPOS` has no `kern` feature for the run's script (and
//! no `kerx` does).
//!
//! When `kerx` kerns a run is HarfBuzz's rule
//! (`hb_ot_shape_planner_t::compile`): in place of `GPOS` in a font whose
//! `GSUB` doesn't shape it (Helvetica Neue has `morx` alone; a font with
//! `morx` is shaped with it, whatever else it has), and alongside `GPOS`
//! where its `GPOS` has no `kern` feature for the run's script (Hiragino's
//! interface face). The `kern` table is then not read.

use super::morx::{lookup, lookup_sized};
use oxideav_ttf::{Font, ShapedGlyph};

/// Coverage bits of a subtable, and its format.
const VERTICAL: u32 = 0x8000_0000;
const CROSS_STREAM: u32 = 0x4000_0000;
const BACKWARDS: u32 = 0x1000_0000;
const FORMAT: u32 = 0xFF;

/// The kerning feature, which [`Kerx`] stands in for.
const KERN: [u8; 4] = *b"kern";

/// Classes every state table reserves, and the entry flag shared by its
/// machines.
const END_OF_TEXT: u16 = 0;
const OUT_OF_BOUNDS: u16 = 1;
const DELETED_GLYPH: u16 = 2;
const DONT_ADVANCE: u16 = 0x4000;

/// A cross-stream value that puts a glyph back on the baseline.
const RESET: i32 = -0x8000;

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

/// What else a face has that decides when its `kerx` kerns.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Layout {
    /// A `GSUB` table, which shapes the font where it has no `morx`.
    pub(crate) gsub: bool,
    /// A `GPOS` table.
    pub(crate) gpos: bool,
}

/// A face's `kerx` table, or its `kern` table in Apple's format, the
/// subtables stipple reads, parsed once.
#[derive(Debug)]
pub(crate) struct Kerx {
    subtables: Vec<Subtable>,
    /// The font's glyph count, which bounds a format 0 lookup table.
    num_glyphs: u16,
    /// Whether it kerns in place of `GPOS`: the font hasn't both `GSUB`
    /// (that shapes it) and `GPOS`.
    replaces_gpos: bool,
    /// Whether the font has `GPOS`, which positions a run alongside where
    /// this doesn't replace it.
    gpos: bool,
    /// The font's `ankr` table, for format 4's anchor points.
    ankr: Option<Vec<u8>>,
}

#[derive(Debug)]
struct Subtable {
    kind: Kind,
    /// Whether it moves glyphs across the line (up and down) rather than
    /// along it.
    cross: bool,
    /// Whether it runs from the last glyph to the first.
    backwards: bool,
}

#[derive(Debug)]
enum Kind {
    /// Format 0: each pair as `left << 16 | right`, sorted, and its value
    /// in font units.
    Pairs { keys: Vec<u32>, values: Vec<i16> },
    /// `kerx` format 2: the subtable's bytes, and where in them its left
    /// and right class tables and its array of values start.
    Classes {
        bytes: Vec<u8>,
        left: usize,
        right: usize,
        array: usize,
    },
    /// `kern` format 2: the subtable's bytes and its two class tables
    /// (trimmed arrays of 16-bit values), whose values add up to the
    /// offset of the pair's value from the subtable's start.
    OldClasses {
        bytes: Vec<u8>,
        left: usize,
        right: usize,
        array: usize,
    },
    /// `kern` format 3: each glyph's left and right class, and for each
    /// pair of classes the index of its value.
    Indexed {
        values: Vec<i16>,
        left: Vec<u8>,
        right: Vec<u8>,
        index: Vec<u8>,
        right_classes: usize,
    },
    /// `kerx` format 6: the subtable's bytes, where its row and column
    /// lookup tables and its array start, and whether its values are 32
    /// bits.
    Rows {
        bytes: Vec<u8>,
        rows: usize,
        columns: usize,
        array: usize,
        long: bool,
    },
    /// Format 1: the state machine's bytes (from its header), `kerx`'s
    /// (extended) or `kern`'s.
    Machine { bytes: Vec<u8>, extended: bool },
    /// `kerx` format 4: the state machine's bytes, its kind of action, and
    /// where in the bytes its action data starts.
    Anchors {
        bytes: Vec<u8>,
        action: u32,
        data: usize,
    },
}

impl Kerx {
    /// The subtables of `kerx` stipple reads, for a font of `num_glyphs`
    /// glyphs with the other tables of `layout` and its `ankr` table.
    /// `None` for a table that has none of them or is cut short.
    pub(crate) fn parse(
        kerx: &[u8],
        num_glyphs: u16,
        layout: Layout,
        ankr: Option<&[u8]>,
    ) -> Option<Kerx> {
        if be16(kerx, 0)? < 2 {
            return None; // versions 2, 3 and 4 are the extended table
        }
        let count = be32(kerx, 4)?;
        let mut subtables = Vec::new();
        let mut at = 8usize;
        for i in 0..count {
            let length = be32(kerx, at)? as usize;
            let coverage = be32(kerx, at + 4)?;
            let tuples = be32(kerx, at + 8)?;
            if length < 12 {
                return None;
            }
            // The last subtable runs to the table's end, whatever its
            // length says (HarfBuzz reads it so, for fonts that got it
            // wrong).
            let end = if i + 1 == count {
                kerx.len()
            } else {
                at.checked_add(length)?
            };
            let body = kerx.get(at..end)?;
            let cross = coverage & CROSS_STREAM != 0;
            let backwards = coverage & BACKWARDS != 0;
            let pairs = !cross && !backwards;
            if coverage & VERTICAL == 0 && tuples == 0 {
                let kind = match coverage & FORMAT {
                    0 if pairs => Some(Kind::pairs(be32(body, 12)? as usize, body.get(28..)?)?),
                    2 if pairs => Some(Kind::classes(body)?),
                    6 if pairs => Some(Kind::rows(body)?),
                    1 => Kind::machine(body.get(12..)?, true),
                    4 => {
                        let flags = be32(body, 28)?;
                        let bytes = body.get(12..)?;
                        States::new(bytes, true, num_glyphs).map(|_| Kind::Anchors {
                            bytes: bytes.to_vec(),
                            action: flags >> 30,
                            data: (flags & 0x00FF_FFFF) as usize,
                        })
                    }
                    _ => None,
                };
                subtables.extend(kind.map(|kind| Subtable {
                    kind,
                    cross,
                    backwards,
                }));
            }
            at = end;
        }
        let anchors = subtables
            .iter()
            .any(|s| matches!(s.kind, Kind::Anchors { action: 1, .. }));
        (!subtables.is_empty()).then(|| Kerx {
            subtables,
            num_glyphs,
            replaces_gpos: !(layout.gsub && layout.gpos),
            gpos: layout.gpos,
            ankr: ankr.filter(|_| anchors).map(<[u8]>::to_vec),
        })
    }

    /// The subtables of `kern`, a `kern` table in Apple's format, for a
    /// font of `num_glyphs` glyphs, with `GPOS` or not (`gpos`):
    /// horizontal, not a variation's (HarfBuzz skips those too), formats 0,
    /// 1, 2 and 3. `None` for a table in Microsoft's format (`oxideav-ttf`
    /// reads those), one with none of them, or one cut short.
    pub(crate) fn parse_apple_kern(kern: &[u8], num_glyphs: u16, gpos: bool) -> Option<Kerx> {
        /// Coverage bits of an Apple `kern` subtable.
        const VERTICAL: u8 = 0x80;
        const CROSS_STREAM: u8 = 0x40;
        const VARIATION: u8 = 0x20;
        if be32(kern, 0)? != 0x0001_0000 {
            return None;
        }
        let count = be32(kern, 4)?;
        let mut subtables = Vec::new();
        let mut at = 8usize;
        for i in 0..count {
            // Its length (32 bits), coverage, format and tuple index.
            let length = be32(kern, at)? as usize;
            let (coverage, format) = (*kern.get(at + 4)?, *kern.get(at + 5)?);
            if length < 8 {
                return None;
            }
            let end = if i + 1 == count {
                kern.len()
            } else {
                at.checked_add(length)?
            };
            let body = kern.get(at..end)?;
            let cross = coverage & CROSS_STREAM != 0;
            if coverage & (VERTICAL | VARIATION) == 0 {
                let kind = match format {
                    // `nPairs` and three search fields, 16 bits each.
                    0 if !cross => Some(Kind::pairs(usize::from(be16(body, 8)?), body.get(16..)?)?),
                    1 => Kind::machine(body.get(8..)?, false),
                    2 if !cross => Some(Kind::old_classes(body)?),
                    3 if !cross => Some(Kind::indexed(body)?),
                    _ => None,
                };
                subtables.extend(kind.map(|kind| Subtable {
                    kind,
                    cross,
                    backwards: false,
                }));
            }
            at = end;
        }
        (!subtables.is_empty()).then_some(Kerx {
            subtables,
            num_glyphs,
            replaces_gpos: false,
            gpos,
            ankr: None,
        })
    }

    /// Whether a run positioned with `font`'s `GPOS` under `script` is
    /// kerned here: in place of `GPOS`, or where it has no kerning for the
    /// script.
    pub(crate) fn applies(&self, font: &Font<'_>, script: [u8; 4]) -> bool {
        self.replaces_gpos
            || !font
                .gpos_features_for_script(script, None)
                .iter()
                .any(|f| f.tag == KERN)
    }

    /// Whether the positioning `feature` is still asked of the lookup
    /// engine in a run this [kerns](Self::applies): none in place of
    /// `GPOS`, else all but `kern` (which would read the `kern` table).
    pub(crate) fn keeps(&self, feature: [u8; 4]) -> bool {
        !self.replaces_gpos && feature != KERN
    }

    /// The kerning between glyphs `left` and `right`, in font units: each
    /// pair subtable's, summed.
    pub(crate) fn kerning(&self, left: u16, right: u16) -> i32 {
        self.subtables
            .iter()
            .map(|s| s.kind.kerning(left, right, self.num_glyphs))
            .sum()
    }

    /// Kern `glyphs`, as the lookup engine positioned them in font units,
    /// in the order they are drawn (a right-to-left run's last glyph
    /// first).
    ///
    /// The pair subtables kern each glyph but a mark with the next one that
    /// isn't one, their kerning added to the advance before the second's
    /// grapheme, as Core Text adds it. In left-to-right text that is the
    /// advance of the glyph just before the second (the first, or its last
    /// mark); drawn right to left, the second's marks come before it and
    /// move with it, so it is the first's. HarfBuzz splits the kerning
    /// between the pair, the second moved back by its half: each glyph
    /// lands where it does here.
    ///
    /// A mark is a glyph `font`'s `GDEF` classes as one, but where the
    /// classes were made from the characters (`own_classes` false): Core
    /// Text, Apple's tables' own shaper, kerns a pair with a mark in it,
    /// and a pair a mark comes between not (Malayalam MN kerns its vowel
    /// signs, Helvetica's V́A isn't kerned), where HarfBuzz skips the marks.
    ///
    /// The state machines then move the glyphs they name: along the line,
    /// a glyph and those after it (on the advance before it, as above);
    /// across, a glyph and those after it as drawn, each shift adding to
    /// the ones before it until a glyph is put back on the baseline
    /// (HarfBuzz chains the glyphs so); and a glyph attached to a marked
    /// one, put where their anchors meet once every advance is known.
    /// Where `GPOS` doesn't position the run, they see the glyphs `morx`
    /// deleted (`deleted`, by their index in the run's logical order, which
    /// a glyph's `cluster` is too) where they were, as HarfBuzz leaves them
    /// for its tables; what they do to such a glyph itself goes with it.
    ///
    /// A glyph `hidden` says is a default-ignorable character's (one flag
    /// per glyph, or none: a joiner, a variation selector) is in no pair:
    /// the pair subtables kern the glyphs either side of it, as HarfBuzz's
    /// kerning steps over it (`hb_kern_machine_t`). The state machines see
    /// it, as HarfBuzz's do.
    pub(crate) fn kern(
        &self,
        font: &Font<'_>,
        glyphs: &mut [ShapedGlyph],
        rtl: bool,
        own_classes: bool,
        deleted: &[u32],
        hidden: &[bool],
    ) {
        if self.subtables.iter().any(|s| s.kind.is_pairs()) {
            self.kern_pairs(font, glyphs, rtl, own_classes, hidden);
        }
        // Only simple, in-stream kerning alongside `GPOS`.
        let with_gpos = !self.replaces_gpos && self.gpos;
        let machines = self.subtables.iter().filter(|s| {
            !s.kind.is_pairs()
                && !(with_gpos && (s.cross || matches!(s.kind, Kind::Machine { .. })))
        });
        let mut machines = machines.peekable();
        if machines.peek().is_none() {
            return;
        }
        let seq = sequence(glyphs, rtl, if with_gpos { &[] } else { deleted });
        let n = seq.len();
        let mut moves = Moves::new(n);
        for s in machines {
            let ids: Vec<u16> = seq
                .iter()
                .map(|g| g.map_or(DELETED, |g| glyphs[g].glyph_id))
                .collect();
            let ids: Vec<u16> = match s.backwards {
                true => ids.into_iter().rev().collect(),
                false => ids,
            };
            // Where a glyph the machine sees is in `seq`.
            let at = |i: usize| if s.backwards { n - 1 - i } else { i };
            match &s.kind {
                Kind::Machine { bytes, extended } => {
                    if moves.cross.is_none() && s.cross {
                        moves.cross = Some(vec![(0, false); n]);
                    }
                    let Some(table) = States::new(bytes, *extended, self.num_glyphs) else {
                        continue;
                    };
                    let mut machine = Contextual::new(bytes, *extended, n);
                    table.run(&ids, |i, flags, entry| {
                        machine.transition(i, flags, entry, |i, v| match s.cross {
                            true => moves.cross_at(at(i), v),
                            false => moves.along(glyphs, &seq, at(i), v),
                        })
                    });
                }
                Kind::Anchors {
                    bytes,
                    action,
                    data,
                } => {
                    let Some(table) = States::new(bytes, true, self.num_glyphs) else {
                        continue;
                    };
                    let mut mark: Option<usize> = None;
                    table.run(&ids, |i, flags, entry| {
                        const MARK: u16 = 0x8000;
                        let index = be16(entry, 4).unwrap_or(0xFFFF);
                        if let Some(m) = mark.filter(|&m| index != 0xFFFF && i < n && m < n)
                            && let Some((dx, dy)) =
                                self.anchor_offset(bytes, *action, *data, index, ids[m], ids[i])
                        {
                            moves.attached[at(i)] = Some((at(m), dx, dy));
                        }
                        if flags & MARK != 0 {
                            mark = Some(i);
                        }
                    });
                }
                _ => {}
            }
        }
        moves.finish(glyphs, &seq);
    }

    /// The pair subtables' kerning of `glyphs` (see [`Self::kern`]).
    fn kern_pairs(
        &self,
        font: &Font<'_>,
        glyphs: &mut [ShapedGlyph],
        rtl: bool,
        own_classes: bool,
        hidden: &[bool],
    ) {
        let hidden = |i: usize| hidden.get(i).copied().unwrap_or(false);
        let mut first: Option<usize> = None;
        // The glyph before the one looked at, but a hidden one.
        let mut before: Option<usize> = None;
        for i in 0..glyphs.len() {
            if hidden(i) {
                continue;
            }
            let gid = glyphs[i].glyph_id;
            if own_classes && font.is_mark_glyph(gid) {
                before = Some(i);
                continue;
            }
            if let Some(f) = first {
                let kerning = self.kerning(glyphs[f].glyph_id, gid);
                if kerning != 0 {
                    let to = if rtl { f } else { before.unwrap_or(f) };
                    glyphs[to].x_advance = glyphs[to].x_advance.saturating_add(kerning);
                }
            }
            first = Some(i);
            before = Some(i);
        }
    }

    /// Where format 4's action `index` puts a glyph `current` attached to
    /// `marked`, from the marked glyph's origin: the marked glyph's anchor
    /// point less the current glyph's (from `ankr`, action 1), or the
    /// coordinates the action gives (action 2). `None` for control points
    /// (action 0), which would need the glyph outlines.
    fn anchor_offset(
        &self,
        bytes: &[u8],
        action: u32,
        data: usize,
        index: u16,
        marked: u16,
        current: u16,
    ) -> Option<(i32, i32)> {
        let word = |at: usize| be16(bytes, data + at).map(|v| i32::from(v as i16));
        match action {
            1 => {
                let at = usize::from(index) * 4;
                let points = (be16(bytes, data + at)?, be16(bytes, data + at + 2)?);
                let ankr = self.ankr.as_deref()?;
                let (mx, my) = anchor(ankr, marked, points.0, self.num_glyphs);
                let (cx, cy) = anchor(ankr, current, points.1, self.num_glyphs);
                Some((mx - cx, my - cy))
            }
            2 => {
                let at = usize::from(index) * 8;
                let (mx, my) = (word(at)?, word(at + 2)?);
                let (cx, cy) = (word(at + 4)?, word(at + 6)?);
                Some((mx - cx, my - cy))
            }
            _ => None,
        }
    }
}

/// Anchor point `point` of `glyph` in `ankr`, (0, 0) where it has none.
fn anchor(ankr: &[u8], glyph: u16, point: u16, num_glyphs: u16) -> (i32, i32) {
    let found = || {
        let table = be32(ankr, 4)? as usize;
        let data = be32(ankr, 8)? as usize;
        let offset = usize::from(lookup(ankr.get(table..)?, glyph, num_glyphs)?);
        let anchors = data.checked_add(offset)?;
        if usize::from(point) >= be32(ankr, anchors)? as usize {
            return None;
        }
        let at = anchors + 4 + usize::from(point) * 4;
        let x = be16(ankr, at)? as i16;
        let y = be16(ankr, at + 2)? as i16;
        Some((i32::from(x), i32::from(y)))
    };
    found().unwrap_or((0, 0))
}

/// The glyph id HarfBuzz gives a glyph `morx` deleted, which a state
/// table classes as such.
const DELETED: u16 = 0xFFFF;

/// The run as the state machines see it, in drawing order: each of
/// `glyphs` by its index, and each glyph `morx` deleted (`deleted`, by its
/// index in the logical order) as `None` where it was.
fn sequence(glyphs: &[ShapedGlyph], rtl: bool, deleted: &[u32]) -> Vec<Option<usize>> {
    if deleted.is_empty() {
        return (0..glyphs.len()).map(Some).collect();
    }
    let logical: Vec<usize> = match rtl {
        true => (0..glyphs.len()).rev().collect(),
        false => (0..glyphs.len()).collect(),
    };
    let mut seq = Vec::with_capacity(glyphs.len() + deleted.len());
    let mut d = deleted.iter().peekable();
    for g in logical {
        while d.next_if(|&&i| i < glyphs[g].cluster).is_some() {
            seq.push(None);
        }
        seq.push(Some(g));
    }
    seq.extend(d.map(|_| None));
    if rtl {
        seq.reverse();
    }
    seq
}

/// What the state machines do to a run's glyphs, by their place in its
/// [sequence], before it is [finished](Moves::finish): each one's own
/// shift across the line and whether it was put back on the baseline, once
/// a cross-stream subtable has run; and the place each is attached to, and
/// where from it.
struct Moves {
    cross: Option<Vec<(i32, bool)>>,
    attached: Vec<Option<(usize, i32, i32)>>,
}

impl Moves {
    fn new(n: usize) -> Moves {
        Moves {
            cross: None,
            attached: vec![None; n],
        }
    }

    /// Move the glyph at place `k` of `seq` and the glyphs after it along
    /// the line by `v`: on the advance of the glyph before it, or the
    /// first glyph's offset and advance. Not a deleted glyph, which goes
    /// with what is done to it.
    fn along(&mut self, glyphs: &mut [ShapedGlyph], seq: &[Option<usize>], k: usize, v: i32) {
        let Some(&Some(g)) = seq.get(k) else {
            return;
        };
        match seq[..k].iter().rev().find_map(|&g| g) {
            Some(before) => {
                let b = &mut glyphs[before];
                b.x_advance = b.x_advance.saturating_add(v);
            }
            None => {
                let g = &mut glyphs[g];
                g.x_offset = g.x_offset.saturating_add(v);
                g.x_advance = g.x_advance.saturating_add(v);
            }
        }
    }

    /// Move the glyph at place `k` across the line by `v`, or put it back
    /// on the baseline ([`RESET`]), where it then stays.
    fn cross_at(&mut self, k: usize, v: i32) {
        let Some((own, reset)) = self.cross.as_mut().and_then(|c| c.get_mut(k)) else {
            return;
        };
        if v == RESET {
            (*own, *reset) = (0, true);
        } else if !*reset {
            *own = own.saturating_add(v);
        }
    }

    /// The shifts across the line, each carried on to the glyphs after it
    /// (as drawn) up to one put back on the baseline; then each attached
    /// glyph put where its anchor meets the anchor of the one it is
    /// attached to.
    fn finish(self, glyphs: &mut [ShapedGlyph], seq: &[Option<usize>]) {
        let n = seq.len();
        // Each place's offset across the line, and its pen position.
        let mut y = vec![0i32; n];
        if let Some(cross) = &self.cross {
            let mut before = 0i32;
            for (k, &(own, reset)) in cross.iter().enumerate() {
                y[k] = if reset {
                    own
                } else {
                    own.saturating_add(before)
                };
                before = y[k];
            }
        }
        for (k, g) in seq.iter().enumerate() {
            if let Some(g) = g {
                let g = &mut glyphs[*g];
                g.y_offset = g.y_offset.saturating_add(y[k]);
            }
        }
        if self.attached.iter().all(Option::is_none) {
            return;
        }
        let mut pen = Vec::with_capacity(n);
        let mut x = 0i32;
        for g in seq {
            pen.push(x);
            x = x.saturating_add(g.map_or(0, |g| glyphs[g].x_advance));
        }
        let mut done = vec![false; n];
        for k in 0..n {
            self.attach(glyphs, seq, &pen, &y, &mut done, k, 0);
        }
    }

    /// The glyph at place `k` put where it is attached, the glyph it is
    /// attached to first (to a depth HarfBuzz allows chains of attachments).
    #[allow(clippy::too_many_arguments)]
    fn attach(
        &self,
        glyphs: &mut [ShapedGlyph],
        seq: &[Option<usize>],
        pen: &[i32],
        y: &[i32],
        done: &mut [bool],
        k: usize,
        depth: usize,
    ) {
        if done[k] || depth > 6 {
            return;
        }
        done[k] = true;
        let Some((to, dx, dy)) = self.attached[k].filter(|a| a.0 != k && a.0 < seq.len()) else {
            return;
        };
        self.attach(glyphs, seq, pen, y, done, to, depth + 1);
        let Some(g) = seq[k] else {
            return;
        };
        // The origin of the glyph it is attached to (a deleted one's, its
        // pen position).
        let (x_to, y_to) = match seq[to] {
            Some(t) => (glyphs[t].x_offset, glyphs[t].y_offset),
            None => (0, y[to]),
        };
        let origin = pen[to].saturating_add(x_to);
        glyphs[g].x_offset = origin.saturating_add(dx).saturating_sub(pen[k]);
        glyphs[g].y_offset = y_to.saturating_add(dy);
    }
}

/// A state table, `kerx`'s (extended: 32-bit header fields, states by
/// index, classes from an AAT lookup table) or the older `kern` one's
/// (16-bit fields, a state named by where its row starts, classes from a
/// trimmed array of bytes). `t` starts at its header.
struct States<'a> {
    t: &'a [u8],
    extended: bool,
    classes: usize,
    class_table: usize,
    states: usize,
    entries: usize,
    num_glyphs: u16,
}

impl<'a> States<'a> {
    fn new(t: &'a [u8], extended: bool, num_glyphs: u16) -> Option<States<'a>> {
        let field = |i: usize| match extended {
            true => be32(t, i * 4).map(|v| v as usize),
            false => be16(t, i * 2).map(usize::from),
        };
        let classes = field(0)?;
        let (class_table, states, entries) = (field(1)?, field(2)?, field(3)?);
        let inside = [class_table, states, entries]
            .iter()
            .all(|&at| at < t.len());
        (classes >= 4 && inside).then_some(States {
            t,
            extended,
            classes,
            class_table,
            states,
            entries,
            num_glyphs,
        })
    }

    fn class(&self, glyph: u16) -> u16 {
        if glyph == DELETED {
            return DELETED_GLYPH;
        }
        if self.extended {
            return self
                .t
                .get(self.class_table..)
                .and_then(|t| lookup(t, glyph, self.num_glyphs))
                .unwrap_or(OUT_OF_BOUNDS);
        }
        let at = self.class_table;
        let (Some(first), Some(count)) = (be16(self.t, at), be16(self.t, at + 2)) else {
            return OUT_OF_BOUNDS;
        };
        match glyph.checked_sub(first).filter(|&i| i < count) {
            Some(i) => self
                .t
                .get(at + 4 + usize::from(i))
                .map_or(OUT_OF_BOUNDS, |&c| u16::from(c)),
            None => OUT_OF_BOUNDS,
        }
    }

    /// The state the machine starts in: the first, or where the first row
    /// starts.
    fn start(&self) -> usize {
        if self.extended { 0 } else { self.states }
    }

    /// The entry for `state` and `class`, of `size` bytes: the state it
    /// goes to, its flags and its bytes.
    fn entry(&self, state: usize, class: u16, size: usize) -> Option<(usize, u16, &'a [u8])> {
        let class = match usize::from(class) < self.classes {
            true => usize::from(class),
            false => usize::from(OUT_OF_BOUNDS),
        };
        let index = match self.extended {
            true => usize::from(be16(
                self.t,
                self.states + state.checked_mul(self.classes)?.checked_add(class)? * 2,
            )?),
            false => usize::from(*self.t.get(state.checked_add(class)?)?),
        };
        let at = self.entries + index * size;
        let entry = self.t.get(at..at + size)?;
        let next = usize::from(be16(entry, 0)?);
        Some((next, be16(entry, 2)?, entry))
    }

    /// Run the machine over `glyphs`, `act` seeing each glyph's index (and
    /// the end of text, at `glyphs.len()`), its entry's flags and its
    /// bytes. Entries are 6 bytes in `kerx`, 4 in `kern`.
    fn run(&self, glyphs: &[u16], mut act: impl FnMut(usize, u16, &[u8])) {
        let size = if self.extended { 6 } else { 4 };
        let len = glyphs.len();
        let mut state = self.start();
        let mut i = 0usize;
        // A guard against tables that never advance.
        let mut budget = len * 16 + 64;
        loop {
            let class = if i < len {
                self.class(glyphs[i])
            } else {
                END_OF_TEXT
            };
            let Some((next, flags, entry)) = self.entry(state, class, size) else {
                return;
            };
            act(i, flags, entry);
            state = next;
            if i >= len {
                return;
            }
            if flags & DONT_ADVANCE == 0 || budget == 0 {
                i += 1;
            } else {
                budget -= 1;
            }
        }
    }
}

/// Format 1's actions: glyphs pushed on a stack, then kerned by a list of
/// values, the last pushed first, as HarfBuzz (after Core Text) reads it.
/// `kern`'s pops its stack of eight, a value's low bit ending the list;
/// `kerx`'s keeps the last eight glyphs pushed and walks back through
/// them anew for each list, which a value of 0xFFFF ends.
struct Contextual<'a> {
    bytes: &'a [u8],
    extended: bool,
    stack: [usize; 8],
    depth: usize,
    /// Where `kerx`'s next push goes.
    top: usize,
    /// How many glyphs the run has: one pushed at the end of text is
    /// skipped.
    len: usize,
}

impl<'a> Contextual<'a> {
    fn new(bytes: &'a [u8], extended: bool, len: usize) -> Contextual<'a> {
        Contextual {
            bytes,
            extended,
            stack: [0; 8],
            depth: 0,
            top: 0,
            len,
        }
    }

    /// The entry with `flags` and bytes `entry` for glyph `i`: `kern(i, v)`
    /// for each value of its list.
    fn transition(&mut self, i: usize, flags: u16, entry: &[u8], mut kern: impl FnMut(usize, i32)) {
        const PUSH: u16 = 0x8000;
        if flags & PUSH != 0 {
            if self.extended {
                self.stack[self.top] = i;
                self.top = (self.top + 1) % 8;
                self.depth = (self.depth + 1).min(8);
            } else if self.depth < 8 {
                self.stack[self.depth] = i;
                self.depth += 1;
            } else {
                self.depth = 0;
            }
        }
        if self.depth == 0 {
            return;
        }
        if self.extended {
            // The values: a list in the subtable's array of them, at the
            // index the entry gives.
            let Some(index) = be16(entry, 4).filter(|&x| x != 0xFFFF) else {
                return;
            };
            let Some(base) = be32(self.bytes, 16) else {
                return;
            };
            let mut at = base as usize + usize::from(index) * 2;
            let mut cursor = self.top;
            loop {
                let Some(v) = be16(self.bytes, at) else {
                    self.depth = 0;
                    return;
                };
                if v == 0xFFFF {
                    return;
                }
                cursor = (cursor + 7) % 8;
                if self.stack[cursor] < self.len {
                    kern(self.stack[cursor], i32::from(v as i16));
                }
                at += 2;
            }
        } else {
            // The values at the offset the flags give, from the state
            // table's start.
            let offset = usize::from(flags & 0x3FFF);
            if offset == 0 {
                return;
            }
            let mut at = offset;
            while self.depth > 0 {
                let Some(v) = be16(self.bytes, at) else {
                    self.depth = 0;
                    return;
                };
                self.depth -= 1;
                at += 2;
                let glyph = self.stack[self.depth];
                if glyph >= self.len {
                    continue;
                }
                let v = i32::from(v as i16);
                kern(glyph, v & !1);
                if v & 1 != 0 {
                    return;
                }
            }
        }
    }
}

impl Kind {
    fn is_pairs(&self) -> bool {
        !matches!(self, Kind::Machine { .. } | Kind::Anchors { .. })
    }

    /// Format 1 from its state table's bytes, if they start with one.
    fn machine(bytes: &[u8], extended: bool) -> Option<Kind> {
        States::new(bytes, extended, 0)?;
        Some(Kind::Machine {
            bytes: bytes.to_vec(),
            extended,
        })
    }

    /// Format 0: its `n` pairs from `records`, each its left and right
    /// glyph and its value. In `kerx` they follow `nPairs` and three search
    /// fields of 32 bits each, in Apple's `kern` of 16.
    fn pairs(n: usize, records: &[u8]) -> Option<Kind> {
        let (records, _) = records.get(..n.checked_mul(6)?)?.as_chunks::<6>();
        let mut pairs: Vec<(u32, i16)> = records
            .iter()
            .map(|r| {
                let key = u32::from_be_bytes([r[0], r[1], r[2], r[3]]);
                (key, i16::from_be_bytes([r[4], r[5]]))
            })
            .collect();
        pairs.sort_by_key(|p| p.0);
        let (keys, values) = pairs.into_iter().unzip();
        Some(Kind::Pairs { keys, values })
    }

    /// `kerx` format 2 from `body`: `rowWidth`, then the offsets of the
    /// left and right class tables and of the array (32 bits each).
    fn classes(body: &[u8]) -> Option<Kind> {
        // Past the subtable's header and these fields.
        let offset = |at: usize| {
            let at = be32(body, at)? as usize;
            (28..body.len()).contains(&at).then_some(at)
        };
        Some(Kind::Classes {
            left: offset(16)?,
            right: offset(20)?,
            array: offset(24)?,
            bytes: body.to_vec(),
        })
    }

    /// `kern` format 2 from `body`: after its 8-byte header, `rowWidth`,
    /// then the offsets of the left and right class tables and of the
    /// array (16 bits each).
    fn old_classes(body: &[u8]) -> Option<Kind> {
        let offset = |at: usize| {
            let at = usize::from(be16(body, at)?);
            (16..body.len()).contains(&at).then_some(at)
        };
        Some(Kind::OldClasses {
            left: offset(10)?,
            right: offset(12)?,
            array: offset(14)?,
            bytes: body.to_vec(),
        })
    }

    /// `kern` format 3 from `body`: after its 8-byte header, the glyph
    /// count, how many values and left and right classes there are, then
    /// the values, the classes and the index of each pair of classes.
    fn indexed(body: &[u8]) -> Option<Kind> {
        let glyphs = usize::from(be16(body, 8)?);
        let (values, lefts, rights) = (
            usize::from(*body.get(10)?),
            usize::from(*body.get(11)?),
            usize::from(*body.get(12)?),
        );
        let mut at = 14usize;
        let mut take = |n: usize| {
            let part = body.get(at..at.checked_add(n)?)?;
            at += n;
            Some(part)
        };
        let values: Vec<i16> = take(values * 2)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| i16::from_be_bytes(b))
            .collect();
        Some(Kind::Indexed {
            values,
            left: take(glyphs)?.to_vec(),
            right: take(glyphs)?.to_vec(),
            index: take(lefts.checked_mul(rights)?)?.to_vec(),
            right_classes: rights,
        })
    }

    /// `kerx` format 6 from `body`: its flags, row and column counts, then
    /// the offsets of the row and column lookup tables and of the array.
    fn rows(body: &[u8]) -> Option<Kind> {
        let offset = |at: usize| {
            let at = be32(body, at)? as usize;
            (36..body.len()).contains(&at).then_some(at)
        };
        Some(Kind::Rows {
            long: be32(body, 12)? & 1 != 0,
            rows: offset(20)?,
            columns: offset(24)?,
            array: offset(28)?,
            bytes: body.to_vec(),
        })
    }

    /// A pair subtable's kerning between `left` and `right`: 0 for a state
    /// machine.
    fn kerning(&self, left: u16, right: u16, num_glyphs: u16) -> i32 {
        match self {
            Kind::Pairs { keys, values } => {
                let key = u32::from(left) << 16 | u32::from(right);
                keys.binary_search(&key).map_or(0, |i| i32::from(values[i]))
            }
            Kind::Classes {
                bytes,
                left: l,
                right: r,
                array,
            } => {
                let class = |table: usize, glyph: u16| lookup(&bytes[table..], glyph, num_glyphs);
                let (Some(row), Some(column)) = (class(*l, left), class(*r, right)) else {
                    return 0;
                };
                // A row's offset in bytes plus a column's, into the array of
                // 16-bit values.
                let at = (usize::from(row) + usize::from(column)) / 2 * 2;
                be16(bytes, array + at).map_or(0, |v| i32::from(v as i16))
            }
            Kind::OldClasses {
                bytes,
                left: l,
                right: r,
                array,
            } => {
                // Each class table: its first glyph, its count, a 16-bit
                // value per glyph; a glyph it leaves out has no kerning.
                let class = |table: usize, glyph: u16| {
                    let first = be16(bytes, table)?;
                    let i = glyph.checked_sub(first)?;
                    (i < be16(bytes, table + 2)?).then_some(())?;
                    be16(bytes, table + 4 + usize::from(i) * 2)
                };
                let (Some(row), Some(column)) = (class(*l, left), class(*r, right)) else {
                    return 0;
                };
                // The offset of the value from the subtable's start, in
                // its array of 16-bit values.
                let Some(at) = (usize::from(row) + usize::from(column)).checked_sub(*array) else {
                    return 0;
                };
                be16(bytes, array + at / 2 * 2).map_or(0, |v| i32::from(v as i16))
            }
            Kind::Indexed {
                values,
                left: l,
                right: r,
                index,
                right_classes,
            } => {
                let (Some(&lc), Some(&rc)) = (l.get(usize::from(left)), r.get(usize::from(right)))
                else {
                    return 0;
                };
                if usize::from(rc) >= *right_classes {
                    return 0;
                }
                index
                    .get(usize::from(lc) * right_classes + usize::from(rc))
                    .and_then(|&i| values.get(usize::from(i)))
                    .map_or(0, |&v| i32::from(v))
            }
            Kind::Rows {
                bytes,
                rows,
                columns,
                array,
                long,
            } => {
                let size = if *long { 4 } else { 2 };
                let index = |table: usize, glyph: u16| {
                    lookup_sized(&bytes[table..], glyph, num_glyphs, size)
                };
                let (Some(row), Some(column)) = (index(*rows, left), index(*columns, right)) else {
                    return 0;
                };
                let Some(at) = row
                    .checked_add(column)
                    .and_then(|i| (i as usize).checked_mul(size))
                    .and_then(|i| i.checked_add(*array))
                else {
                    return 0;
                };
                match long {
                    true => be32(bytes, at).map_or(0, |v| v as i32),
                    false => be16(bytes, at).map_or(0, |v| i32::from(v as i16)),
                }
            }
            Kind::Machine { .. } | Kind::Anchors { .. } => 0,
        }
    }
}

#[cfg(test)]
#[path = "kerx_tests.rs"]
mod tests;
