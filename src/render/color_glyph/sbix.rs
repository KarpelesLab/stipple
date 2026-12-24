//! The `sbix` table read here, to know which strike a bitmap comes from.
//!
//! oxideav-ttf finds a glyph's bitmap in the strike nearest the size asked
//! for that has one, without saying which, and a bitmap is scaled by its
//! strike's size: drawn as one of another strike, it comes out too big or
//! too small. Apple Color Emoji lacks some of its glyphs in most strikes
//! (macOS 26's, 20 to 154 of 3,708 in each but 64 and 160 ppem). This reads
//! the table's header and offsets (OpenType's `sbix`: a version, flags, the
//! strikes' offsets; each strike its ppem, ppi and `numGlyphs + 1` offsets
//! to its glyphs' data, a glyph without one an empty range) and picks the
//! strike as Core Text does: the smallest strike at least as big as the
//! size asked for that has the glyph (🇮🇳 at 40 ppem comes from 64, not
//! from 32, the nearer), else the biggest that has it. Of the 693 times a
//! strike of macOS 26's font lacks a glyph, Core Text draws the glyph at
//! the strike's size (from the font's file) as the PNG of the strike picked
//! so, scaled by Core Graphics, to the pixel each time; for 194 of them the
//! nearest strike is another.

/// How many `dupe` and `flip` links a glyph's bitmap is followed through
/// (Apple Color Emoji's are one deep).
const MAX_LINKS: usize = 8;

/// A bitmap of a strike, as its glyph data says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bitmap<'a> {
    /// The strike's pixels per em.
    pub ppem: u16,
    /// The graphic type (`png `, `jpg `, `emjc` …; from
    /// [`Sbix::bitmap`], never `dupe` or `flip`).
    pub kind: [u8; 4],
    /// The graphic's bytes.
    pub data: &'a [u8],
    /// The bitmap's bottom-left corner from the pen, in strike pixels, y
    /// up.
    pub origin: (i16, i16),
    /// Drawn mirrored left to right (reached through a `flip`).
    pub flip: bool,
}

/// An `sbix` table's strikes.
pub(crate) struct Sbix<'a> {
    table: &'a [u8],
    glyphs: u16,
    /// Each strike's ppem and offset in the table, smallest first.
    strikes: Vec<(u16, usize)>,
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

impl<'a> Sbix<'a> {
    /// The table `table` of a font of `glyphs` glyphs (`maxp`), or `None`
    /// if it isn't one.
    pub(crate) fn parse(table: &'a [u8], glyphs: u16) -> Option<Self> {
        if be16(table, 0)? != 1 {
            return None;
        }
        let count = be32(table, 4)? as usize;
        // Each strike's offset takes 4 bytes: more than the table holds is
        // damage.
        if count > table.len() / 4 {
            return None;
        }
        let mut strikes = (0..count)
            .filter_map(|i| {
                let at = be32(table, 8 + i * 4)? as usize;
                // The strike's header and offsets must be in the table.
                let end = at.checked_add(4 + (glyphs as usize + 1) * 4)?;
                (end <= table.len()).then_some((be16(table, at)?, at))
            })
            .filter(|&(ppem, _)| ppem > 0)
            .collect::<Vec<_>>();
        strikes.sort_by_key(|&(ppem, _)| ppem);
        Some(Self {
            table,
            glyphs,
            strikes,
        })
    }

    /// Glyph `glyph`'s data in strike `(ppem, offset)`, as it is there (a
    /// `dupe` or `flip` too, not followed), if it has any.
    fn entry(&self, (ppem, strike): (u16, usize), glyph: u16) -> Option<Bitmap<'a>> {
        if glyph >= self.glyphs {
            return None;
        }
        let at = strike + 4 + glyph as usize * 4;
        let (start, end) = (
            be32(self.table, at)? as usize,
            be32(self.table, at + 4)? as usize,
        );
        // Offsets are from the strike's start; an empty range is no data,
        // and data has at least its 8-byte header.
        if end < start.checked_add(8)? {
            return None;
        }
        let data = self
            .table
            .get(strike.checked_add(start)?..strike.checked_add(end)?)?;
        Some(Bitmap {
            ppem,
            kind: data[4..8].try_into().ok()?,
            data: &data[8..],
            origin: (be16(data, 0)? as i16, be16(data, 2)? as i16),
            flip: false,
        })
    }

    /// The bitmap glyph `glyph` draws in strike `index` (of
    /// [`Self::strikes`]): its `dupe`s followed (another glyph's bitmap),
    /// and `flip`s (another glyph's bitmap, mirrored, placed as it is).
    fn in_strike(&self, index: usize, glyph: u16) -> Option<Bitmap<'a>> {
        let strike = *self.strikes.get(index)?;
        let (mut glyph, mut flip) = (glyph, false);
        for _ in 0..=MAX_LINKS {
            let entry = self.entry(strike, glyph)?;
            match &entry.kind {
                b"dupe" | b"flip" => {
                    flip ^= &entry.kind == b"flip";
                    glyph = be16(entry.data, 0)?;
                }
                _ => return Some(Bitmap { flip, ..entry }),
            }
        }
        None
    }

    /// The bitmap glyph `glyph` draws at `ppem` pixels per em: from the
    /// smallest strike at least that big that has one, else from the
    /// biggest that has one.
    pub(crate) fn bitmap(&self, glyph: u16, ppem: f64) -> Option<Bitmap<'a>> {
        let first = self
            .strikes
            .iter()
            .position(|&(p, _)| p as f64 >= ppem)
            .unwrap_or(self.strikes.len());
        (first..self.strikes.len())
            .chain((0..first).rev())
            .find_map(|i| self.in_strike(i, glyph))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each of 3 glyphs' `(type, data)` in a strike, or nothing.
    type Glyphs<'a> = [Option<(&'a [u8; 4], &'a [u8])>; 3];

    /// An `sbix` table of 3 glyphs, a strike for each `(ppem, glyphs)`.
    fn table(strikes: &[(u16, Glyphs)]) -> Vec<u8> {
        let head = 8 + 4 * strikes.len();
        let mut out = vec![0, 1, 0, 1];
        out.extend_from_slice(&(strikes.len() as u32).to_be_bytes());
        let mut body = Vec::new();
        for (ppem, glyphs) in strikes {
            out.extend_from_slice(&((head + body.len()) as u32).to_be_bytes());
            let mut strike = [ppem.to_be_bytes(), 72u16.to_be_bytes()].concat();
            let mut data = Vec::new();
            for glyph in glyphs.iter().map(Some).chain([None]) {
                strike.extend_from_slice(&((4 + 4 * 4 + data.len()) as u32).to_be_bytes());
                if let Some(Some((kind, bytes))) = glyph {
                    data.extend_from_slice(&[0, 1, 0xFF, 0xFE]); // origin (1, -2)
                    data.extend_from_slice(*kind);
                    data.extend_from_slice(bytes);
                }
            }
            body.extend(strike);
            body.extend(data);
        }
        out.extend(body);
        out
    }

    /// A strike lacking a glyph gives way to the smallest bigger one that
    /// has it, even when a smaller one is nearer; past the biggest, the
    /// biggest that has it. The bitmap says which strike it is from.
    #[test]
    fn a_glyph_comes_from_the_strike_that_has_it() {
        let t = table(&[
            (
                64,
                [Some((b"png ", b"64-0")), Some((b"png ", b"64-1")), None],
            ),
            (
                20,
                [Some((b"png ", b"20-0")), None, Some((b"png ", b"20-2"))],
            ),
            (40, [Some((b"png ", b"40-0")), None, None]),
            (
                32,
                [Some((b"png ", b"32-0")), Some((b"png ", b"32-1")), None],
            ),
        ]);
        let sbix = Sbix::parse(&t, 3).unwrap();
        let from = |glyph, ppem| sbix.bitmap(glyph, ppem).map(|b| (b.ppem, b.data));
        assert_eq!(from(0, 40.0), Some((40, &b"40-0"[..])));
        assert_eq!(from(0, 33.0), Some((40, &b"40-0"[..])));
        assert_eq!(from(0, 100.0), Some((64, &b"64-0"[..])));
        assert_eq!(from(0, 1.0), Some((20, &b"20-0"[..])));
        // 32 is nearer 40 than 64 is, but smaller.
        assert_eq!(from(1, 40.0), Some((64, &b"64-1"[..])));
        assert_eq!(from(1, 20.0), Some((32, &b"32-1"[..])));
        assert_eq!(from(2, 64.0), Some((20, &b"20-2"[..])));
        let b = sbix.bitmap(2, 20.0).unwrap();
        assert_eq!((b.kind, b.origin, b.flip), (*b"png ", (1, -2), false));
    }

    /// `dupe` and `flip` are followed within the strike, a strike whose
    /// link leads nowhere giving way to the next; a loop or a glyph past
    /// the font's last leads nowhere.
    #[test]
    fn dupes_and_flips_are_followed_in_their_strike() {
        let t = table(&[
            (
                20,
                [
                    Some((b"dupe", &[0, 2])),
                    Some((b"flip", &[0, 0])),
                    Some((b"dupe", &[0, 2])),
                ],
            ),
            (
                40,
                [
                    Some((b"png ", b"40-0")),
                    Some((b"flip", &[0, 0])),
                    Some((b"dupe", &[0, 9])),
                ],
            ),
        ]);
        let sbix = Sbix::parse(&t, 3).unwrap();
        let b = sbix.bitmap(1, 20.0).unwrap();
        assert_eq!((b.ppem, b.data, b.flip), (40, &b"40-0"[..], true));
        assert_eq!(sbix.bitmap(2, 1.0), None);
        assert_eq!(sbix.bitmap(0, 1.0).map(|b| b.ppem), Some(40));
    }

    /// A damaged table is no table, or has no glyph's data.
    #[test]
    fn damage_is_no_bitmap() {
        let t = table(&[(20, [Some((b"png ", b"20-0")), None, None])]);
        assert!(Sbix::parse(&t[..6], 3).is_none());
        let mut v2 = t.clone();
        v2[1] = 2;
        assert!(Sbix::parse(&v2, 3).is_none());
        // A strike whose offsets run past the end isn't one.
        let sbix = Sbix::parse(&t[..20], 3).unwrap();
        assert_eq!(sbix.bitmap(0, 20.0), None);
        // A glyph whose data runs past the end has none.
        let sbix = Sbix::parse(&t[..t.len() - 1], 3).unwrap();
        assert_eq!(sbix.bitmap(0, 20.0), None);
        let sbix = Sbix::parse(&t, 3).unwrap();
        assert_eq!(sbix.bitmap(3, 20.0), None);
    }
}
