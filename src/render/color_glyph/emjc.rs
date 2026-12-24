//! Apple's `emjc` bitmaps: the `sbix` graphic type iOS's Apple Color Emoji
//! keeps every emoji in (the iOS 17.5, 26.3 and 27.1 simulators' fonts have
//! no other; macOS 26's are PNGs).
//!
//! Apple doesn't document the format. It was worked out by cc4966
//! (<https://github.com/cc4966/emjc-decoder>, 2018) and is written up in
//! PoomSmart's EmojiFonts (`EMJC.md` and `emjc.py`,
//! <https://github.com/PoomSmart/EmojiFonts>), which this follows:
//!
//! - A 16-byte header: `emj1`, then little-endian `u16`s: a version, a
//!   constant (`0xa101`), the width, the height, the appendix's length, and
//!   padding.
//! - An LZFSE stream, which decompresses to `w·h` alpha bytes, one filter
//!   byte per row, `3·w·h` residual bytes, and the appendix.
//! - Each residual is zigzag coded (even: `v/2`, odd: `-(v/2)`) and moved
//!   away from zero by the offset the appendix gives its position (128, 256
//!   or 384), for the differences a byte can't hold. Each appendix byte
//!   skips its top six bits' worth of positions, then sets the offset of
//!   the next one to its low two bits times 128.
//! - A row's filter predicts each pixel from those decoded before it, as
//!   PNG's do: 0 nothing, 2 the left pixel, 3 the one above, 4 the sum of
//!   both plus one, halved (toward zero), and 1 the left or the upper pixel,
//!   whichever the first channel's gradient through the upper-left one says
//!   (the upper when the left differs less from the upper-left). The first
//!   row and column predict from the one neighbour they have.
//! - The three channels are a reversible YCoCg-R transform of the color,
//!   which is straight (not premultiplied): Co = R − B, t = B + Co/2,
//!   Cg = G − t, Y = t + Cg/2, the halves truncated toward zero.
//!
//! Both sources write the inverse transform as a table of cases on the
//! signs of Co and Cg, and they differ: emjc.py's halves floor (Python's
//! `//`), the C decoder's truncate (C's `/`), a level off where Co or Cg is
//! negative (in 30% of a thumbs-up's reds). emjc.py's is what Core Text
//! draws: decoded here, each of the 3,955 glyphs drawn from an emjc bitmap
//! in the iOS 26.3 simulator's Apple Color Emoji, at each of its four
//! strikes, was Core Text's drawing of it in the simulator to the bit
//! (`tests/apple_emoji.rs` keeps a few emoji so). Below it is the inverse
//! of the transform above, the halves truncated, which is that table
//! without the cases.

use crate::geometry::PhysicalSize;
use crate::render::Pixmap;
use compcol::lzfse::Lzfse;

/// The most pixels an emjc bitmap may have here (Apple's biggest strike is
/// 160 pixels per em; this keeps a corrupt header from asking for
/// gigabytes).
const MAX_PIXELS: usize = 2048 * 2048;

/// The pixels of an `emjc` bitmap, or `None` if it isn't one or is
/// damaged.
pub(crate) fn decode(data: &[u8]) -> Option<Pixmap> {
    let header = data.get(..16)?;
    if &header[..4] != b"emj1" {
        return None;
    }
    let le = |i: usize| u16::from_le_bytes([header[i], header[i + 1]]) as usize;
    let (w, h, appendix) = (le(8), le(10), le(12));
    let pixels = w * h;
    if pixels == 0 || pixels > MAX_PIXELS {
        return None;
    }
    let len = pixels * 4 + h + appendix;
    let raw = compcol::vec::decompress_to_vec_capped::<Lzfse>(&data[16..], len as u64).ok()?;
    if raw.len() != len {
        return None;
    }
    let (alpha, rest) = raw.split_at(pixels);
    let (filters, rest) = rest.split_at(h);
    let (residuals, appendix) = rest.split_at(pixels * 3);

    // Each component: its offset from the appendix, then its value.
    let mut buf = vec![0i32; pixels * 3];
    let mut at = 0;
    for &b in appendix {
        at += (b >> 2) as usize;
        let Some(slot) = buf.get_mut(at) else { break };
        *slot = 128 * (b & 3) as i32;
        at += 1;
    }
    // Every value is at most 511 (the biggest residual) per pixel of the
    // path it was predicted along from the corner, so no i32 overflows.
    let mut out = vec![0u8; pixels * 4];
    for y in 0..h {
        let filter = filters[y];
        for x in 0..w {
            let i = (y * w + x) * 3;
            for c in 0..3 {
                let v = residuals[i + c] as i32;
                let off = buf[i + c];
                buf[i + c] = if v & 1 == 1 {
                    -(v >> 1) - off
                } else {
                    (v >> 1) + off
                };
            }
            let (left, up) = (i.wrapping_sub(3), i.wrapping_sub(w * 3));
            let at = |j: usize| [buf[j], buf[j + 1], buf[j + 2]];
            let predicted = match (filter, x > 0, y > 0) {
                (1, true, true) => {
                    let corner = buf[up - 3];
                    if (buf[left] - corner).abs() < (buf[up] - corner).abs() {
                        at(up)
                    } else {
                        at(left)
                    }
                }
                (4, true, true) => [0, 1, 2].map(|c| (buf[left + c] + buf[up + c] + 1) / 2),
                (1 | 2 | 4, true, _) => at(left),
                (1 | 3 | 4, false, true) | (3, true, true) => at(up),
                _ => [0; 3],
            };
            for (c, p) in predicted.into_iter().enumerate() {
                buf[i + c] += p;
            }
            let o = (y * w + x) * 4;
            let rgb = rgb(buf[i], buf[i + 1], buf[i + 2]);
            for (c, v) in rgb.into_iter().enumerate() {
                out[o + c] = v.clamp(0, 255) as u8;
            }
            out[o + 3] = alpha[y * w + x];
        }
    }
    Some(Pixmap::from_rgba8(
        PhysicalSize::new(w as u32, h as u32),
        out,
    ))
}

/// The color of a pixel's luma and chroma: the inverse of the YCoCg-R
/// transform, its halves truncated toward zero (Rust's `/`).
fn rgb(luma: i32, co: i32, cg: i32) -> [i32; 3] {
    let t = luma - cg / 2;
    let g = t + cg;
    let b = t - co / 2;
    [b + co, g, b]
}

/// An encoder for tests: `rgba` (straight) as an emjc bitmap, each row
/// with the filter `filter(row)` asks for, compressed by compcol's LZFSE
/// encoder (which writes what Apple's reference encoder does).
#[cfg(test)]
pub(crate) fn encode(w: usize, h: usize, rgba: &[u8], filter: impl Fn(usize) -> u8) -> Vec<u8> {
    assert_eq!(rgba.len(), w * h * 4);
    let pixels = w * h;
    // The forward transform, halves truncated toward zero.
    let ycocg: Vec<[i32; 3]> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| {
            let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
            let co = r - b;
            let t = b + co / 2;
            let cg = g - t;
            [t + cg / 2, co, cg]
        })
        .collect();
    let filters: Vec<u8> = (0..h).map(filter).collect();
    let mut residuals = vec![0u8; pixels * 3];
    let mut offsets = vec![0u8; pixels * 3];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let at = |dx: usize, dy: usize| ycocg[(y - dy) * w + x - dx];
            let predicted: [i32; 3] = match (filters[y], x > 0, y > 0) {
                (1, true, true) => {
                    let (l, u, c) = (at(1, 0), at(0, 1), at(1, 1));
                    if (l[0] - c[0]).abs() < (u[0] - c[0]).abs() {
                        u
                    } else {
                        l
                    }
                }
                (4, true, true) => {
                    let (l, u) = (at(1, 0), at(0, 1));
                    [0, 1, 2].map(|c| (l[c] + u[c] + 1) / 2)
                }
                (1 | 2 | 4, true, _) => at(1, 0),
                (1 | 3 | 4, false, true) | (3, true, true) => at(0, 1),
                _ => [0; 3],
            };
            for c in 0..3 {
                let d = ycocg[i][c] - predicted[c];
                // The least offset that brings the difference into a byte.
                let m = ((d.abs() - 127).max(0) + 127) / 128;
                assert!(m <= 3, "a difference of {d} can't be coded");
                let v = d.abs() - 128 * m;
                residuals[i * 3 + c] = if d < 0 { v * 2 + 1 } else { v * 2 } as u8;
                offsets[i * 3 + c] = m as u8;
            }
        }
    }
    let mut appendix = Vec::new();
    let mut last = 0;
    for (at, &m) in offsets.iter().enumerate().filter(|(_, m)| **m > 0) {
        let mut skip = at - last;
        while skip > 63 {
            appendix.push(63 << 2);
            skip -= 64;
        }
        appendix.push((skip as u8) << 2 | m);
        last = at + 1;
    }
    let alpha: Vec<u8> = rgba.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
    let raw = [&alpha[..], &filters, &residuals, &appendix].concat();
    let mut out = b"emj1".to_vec();
    for v in [0x0100, 0xa101, w, h, appendix.len(), 0] {
        out.extend_from_slice(&(v as u16).to_le_bytes());
    }
    out.extend(compcol::vec::compress_to_vec::<Lzfse>(&raw).unwrap());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bitmap of `w`×`h` from its decompressed sections.
    fn bitmap(w: u16, h: u16, sections: &[&[u8]], appendix: &[u8]) -> Vec<u8> {
        let mut out = b"emj1".to_vec();
        for v in [0x0100, 0xa101, w, h, appendix.len() as u16, 0] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        let raw = [sections.concat(), appendix.to_vec()].concat();
        out.extend(compcol::vec::compress_to_vec::<Lzfse>(&raw).unwrap());
        out
    }

    fn pixels(pm: &Pixmap) -> Vec<[u8; 4]> {
        pm.as_bytes().as_chunks::<4>().0.to_vec()
    }

    /// The inverse transform is EMJC.md's table of cases (Python's `//`,
    /// which floors), for every sign of Co and Cg.
    #[test]
    fn the_transform_is_the_published_table() {
        let f = |v: i32| v.div_euclid(2);
        for l in [0, 17, 128, 255] {
            for p in -300..=300 {
                for q in (-300..=300).step_by(7) {
                    let table = match (p < 0, q < 0) {
                        (false, false) => [l + f(p + 1) - f(q), l + f(q + 1), l - f(p) - f(q)],
                        (false, true) => [l + f(p + 1) - f(q + 1), l + f(q), l - f(p) - f(q + 1)],
                        (true, false) => [l + f(p) - f(q), l + f(q + 1), l - f(p + 1) - f(q)],
                        (true, true) => [l + f(p) - f(q + 1), l + f(q), l - f(p + 1) - f(q + 1)],
                    };
                    assert_eq!(rgb(l, p, q), table, "{l} {p} {q}");
                }
            }
        }
    }

    /// Four pixels of a row without prediction, one for each sign of Co
    /// and Cg, decode to the colors worked out by hand from the table.
    #[test]
    fn pixels_decode_as_the_table_says() {
        // Luma 100 each; Co, Cg = (-3, -5), (-3, 5), (3, -5), (3, 5),
        // zigzag coded (-3 → 7, -5 → 11, 3 → 6, 5 → 10).
        let residuals = [200, 7, 11, 200, 7, 10, 200, 6, 11, 200, 6, 10];
        let data = bitmap(4, 1, &[&[255, 128, 64, 0], &[0], &residuals], &[]);
        let pm = decode(&data).unwrap();
        assert_eq!(pm.size(), PhysicalSize::new(4, 1));
        assert_eq!(
            pixels(&pm),
            [
                [100, 97, 103, 255],
                [96, 103, 99, 128],
                [104, 97, 101, 64],
                [100, 103, 97, 0]
            ]
        );
    }

    /// The appendix moves a residual past what a byte holds: a white-ish
    /// pixel without prediction (luma 250 = 128 + 122), then one 200
    /// darker predicted from it (-200 = -128 - 72).
    #[test]
    fn the_appendix_offsets_its_residuals() {
        let residuals = [244, 0, 0, 145, 6, 0];
        // Position 0: 128; skip two, position 3: 128.
        let data = bitmap(2, 1, &[&[255, 255], &[2], &residuals], &[1, 2 << 2 | 1]);
        let pm = decode(&data).unwrap();
        // Luma 50, Co 3: (50 - 1 + 3, 50, 50 - 1).
        assert_eq!(pixels(&pm), [[250, 250, 250, 255], [52, 50, 49, 255]]);
    }

    /// Each filter predicts from the neighbours it names, in a 2×2 gray
    /// square: lumas 10 and 20 over the row's first pixel, then a residual
    /// of 5.
    #[test]
    fn filters_predict_from_their_neighbours() {
        // Row 0, unpredicted: lumas 10 and 20 (zigzag 20, 40).
        let row0 = [20, 0, 0, 40, 0, 0];
        // Row 1's filter, its first pixel's residual, and the luma its
        // second decodes to.
        for (filter, first, second) in [
            (0, 60, 5),  // 30; 5 unpredicted
            (1, 40, 35), // 10 + 20; from the left, |30 - 10| ≥ |20 - 10|
            (1, 4, 25),  // 10 + 2; from above, |12 - 10| < |20 - 10|
            (2, 60, 35), // 30 (nothing to its left); 30 + 5
            (3, 40, 25), // 10 + 20; 20 + 5
            (4, 40, 30), // 10 + 20; (30 + 20 + 1) / 2 + 5
        ] {
            let residuals = [&row0[..], &[first, 0, 0, 10, 0, 0]].concat();
            let data = bitmap(2, 2, &[&[255; 4], &[0, filter], &residuals], &[]);
            let px = pixels(&decode(&data).unwrap());
            assert_eq!(px[3], [second, second, second, 255], "filter {filter}");
        }
    }

    /// The average filter halves toward zero: a Co of -4 to the left and -2
    /// above predict (-4 - 2 + 1) / 2 = -2, not -3.
    #[test]
    fn the_average_filter_rounds_toward_zero() {
        // Luma 100 throughout; Co 0, -2 (zigzag 5) / -4 (9 from 0 above),
        // then predicted alone.
        let residuals = [200, 0, 0, 200, 5, 0, 0, 9, 0, 0, 0, 0];
        let data = bitmap(2, 2, &[&[255; 4], &[0, 4], &residuals], &[]);
        let px = pixels(&decode(&data).unwrap());
        // Luma 100, Co -2: B = 100 + 1, R = B - 2.
        assert_eq!(px[3], [99, 100, 101, 255]);
    }

    /// Whatever the filters, an image comes back as it went in, the big
    /// differences of hard edges through the appendix (up to 3 × 128).
    #[test]
    fn bitmaps_round_trip() {
        let (w, h) = (37, 23);
        let mut seed = 0x1234_5678u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as u8
        };
        // Smooth areas, noise, and black next to white and pure colors.
        let rgba: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                let n = next();
                match (x / 8 + y / 6) % 4 {
                    0 => [(x * 6) as u8, (y * 10) as u8, 128, 255],
                    1 => [n, n.wrapping_mul(7), n.wrapping_add(90), n | 1],
                    2 if (x + y) % 2 == 0 => [255, 0, 255, 255],
                    2 => [0, 255, 0, 0],
                    _ => [255, 255, 255, 200],
                }
            })
            .collect();
        let filters: [fn(usize) -> u8; 6] = [|_| 0, |_| 1, |_| 2, |_| 3, |_| 4, |y| (y % 5) as u8];
        for filter in filters {
            let data = encode(w, h, &rgba, filter);
            let pm = decode(&data).unwrap();
            assert_eq!(pm.size(), PhysicalSize::new(w as u32, h as u32));
            assert!(
                pm.as_bytes() == rgba,
                "filter {:?}",
                (0..5).map(filter).collect::<Vec<_>>()
            );
        }
    }

    /// Damage is no bitmap: another magic, a header alone, no pixels, and a
    /// stream that decompresses to more or less than the header says.
    #[test]
    fn damaged_bitmaps_decode_to_nothing() {
        let good = bitmap(1, 1, &[&[255], &[0], &[200, 0, 0]], &[]);
        assert!(decode(&good).is_some());
        let mut magic = good.clone();
        magic[3] = b'2';
        assert!(decode(&magic).is_none());
        assert!(decode(&good[..16]).is_none());
        assert!(decode(&good[..10]).is_none());
        assert!(decode(&bitmap(0, 1, &[&[0]], &[])).is_none());
        assert!(decode(&bitmap(1, 1, &[&[255], &[0], &[200, 0]], &[])).is_none());
        assert!(decode(&bitmap(1, 1, &[&[255], &[0], &[200, 0, 0, 0]], &[])).is_none());
        let mut huge = good.clone();
        huge[8..12].copy_from_slice(&[0xff; 4]);
        assert!(decode(&huge).is_none());
    }
}
