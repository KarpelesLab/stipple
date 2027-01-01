//! Downsampling shared by in-memory pictures and remote image loads.

use super::{ImageError, Pixmap, orientation::Orientation};
use crate::geometry::PhysicalSize;

impl Pixmap {
    /// Decode a still preview that fits in `bounds` without upscaling.
    /// The aspect ratio is preserved to the nearest whole pixel. A JPEG
    /// can decode directly at a reduced resolution. EXIF orientation
    /// is applied before fitting the image. A zero side gives an empty
    /// thumbnail.
    pub fn decode_thumbnail(bytes: &[u8], bounds: PhysicalSize) -> Result<Self, ImageError> {
        decode_at(bytes, |size| fit(size, bounds)).map(|d| d.pixmap)
    }

    /// Make a smaller copy that fits in `bounds`, keeping the aspect
    /// ratio and weighting each pixel's contribution by its alpha.
    /// Does not enlarge. A zero side gives an empty thumbnail.
    ///
    /// ```
    /// use stipple::prelude::*;
    /// let large = Pixmap::new(PhysicalSize::new(120, 80));
    /// let small = large.thumbnail(PhysicalSize::new(60, 60));
    /// assert_eq!(small.size(), PhysicalSize::new(60, 40));
    /// ```
    pub fn thumbnail(&self, bounds: PhysicalSize) -> Self {
        let need = fit(self.size(), bounds);
        if self.size() == need {
            self.clone()
        } else {
            shrink(self, need)
        }
    }
}

fn fit(size: PhysicalSize, bounds: PhysicalSize) -> PhysicalSize {
    let (w, h) = (u64::from(size.width), u64::from(size.height));
    let (bw, bh) = (u64::from(bounds.width), u64::from(bounds.height));
    if w == 0 || h == 0 || bw == 0 || bh == 0 {
        PhysicalSize::new(0, 0)
    } else if w <= bw && h <= bh {
        size
    } else if bw * h <= bh * w {
        PhysicalSize::new(bounds.width, ((bw * h + w / 2) / w).max(1) as u32)
    } else {
        PhysicalSize::new(((bh * w + h / 2) / h).max(1) as u32, bounds.height)
    }
}

/// A picture at the requested size plus its oriented natural dimensions.
#[derive(Debug)]
pub(crate) struct Decoded {
    pub(crate) pixmap: Pixmap,
    pub(crate) natural: PhysicalSize,
}

impl Decoded {
    fn new(pixmap: Pixmap, natural: PhysicalSize, need: PhysicalSize) -> Self {
        let pixmap = if need == pixmap.size() {
            pixmap
        } else {
            shrink(&pixmap, need)
        };
        Self { pixmap, natural }
    }
}

pub(crate) fn decode_at(
    bytes: &[u8],
    size_for: impl Fn(PhysicalSize) -> PhysicalSize,
) -> Result<Decoded, ImageError> {
    if let Some(decoded) = jpeg_reduced(bytes, &size_for) {
        return Ok(decoded);
    }
    let pixmap = Pixmap::decode(bytes)?;
    let natural = pixmap.size();
    Ok(Decoded::new(pixmap, natural, size_for(natural)))
}

/// A JPEG decoded at a half, a quarter or an eighth of its size, when that
/// is still at least what `want` needs, then shrunk to it. `None` for other
/// formats, for a JPEG that's needed whole, and for one the reduced decode
/// can't do (12-bit, lossless, hierarchical), which decode whole instead.
fn jpeg_reduced(bytes: &[u8], size_for: &impl Fn(PhysicalSize) -> PhysicalSize) -> Option<Decoded> {
    use oxideav_mjpeg::{DecodeOptions, DecodeScale};
    if !oxideav_mjpeg::probe(bytes) {
        return None;
    }
    let info = oxideav_mjpeg::info(bytes).ok()?;
    // Layout and cache sizes are in display coordinates. The DCT
    // decoder takes a target in the original, stored coordinates.
    let orientation = if info.has_exif {
        Orientation::from_exif(oxideav_mjpeg::read_metadata(bytes).ok()?.exif.as_deref())
    } else {
        Orientation::from_exif(None)
    };
    let natural = orientation.size(PhysicalSize::new(info.width, info.height));
    let need = size_for(natural);
    if need.width == 0 || need.height == 0 {
        return None;
    }
    let stored = orientation.size(need);
    let scale = DecodeScale::for_target(info.width, info.height, stored.width, stored.height);
    if scale == DecodeScale::Full {
        return None;
    }
    let img =
        oxideav_mjpeg::decode_rgba8_with(bytes, &DecodeOptions::new().with_scale(scale)).ok()?;
    if img.data.len() != img.width as usize * img.height as usize * 4 {
        return None;
    }
    let pixmap = Pixmap::from_rgba8(PhysicalSize::new(img.width, img.height), img.data);
    Some(Decoded::new(orientation.apply(pixmap), natural, need))
}

/// `src` scaled down to `to` (no side grows): each target pixel the average
/// of the source pixels it covers, weighted by their alpha so transparent
/// pixels don't darken the edges of what's opaque.
fn shrink(src: &Pixmap, to: PhysicalSize) -> Pixmap {
    let from = src.size();
    let (dw, dh) = (to.width.min(from.width), to.height.min(from.height));
    if dw == 0 || dh == 0 {
        return Pixmap::new(PhysicalSize::new(0, 0));
    }
    if u64::from(from.width) == 2 * u64::from(dw) && u64::from(from.height) == 2 * u64::from(dh) {
        return half(src, to);
    }
    average(src, dw, dh)
}

fn average(src: &Pixmap, dw: u32, dh: u32) -> Pixmap {
    let from = src.size();
    let (sw, sh) = (from.width as usize, from.height as usize);
    let (dw, dh) = (dw as usize, dh as usize);
    let px = src.as_bytes();
    let mut out = vec![0u8; dw * dh * 4];
    // The source columns each target column covers.
    let span = |d: usize, s: usize, n: usize| {
        // A single long scanline can overflow the product on 32-bit.
        let edge = |i: usize| (i as u64 * s as u64 / n as u64) as usize;
        edge(d)..edge(d + 1)
    };
    let cols: Vec<_> = (0..dw).map(|x| span(x, sw, dw)).collect();
    for y in 0..dh {
        let rows = span(y, sh, dh);
        for (x, cols) in cols.iter().enumerate() {
            let mut sum = [0u64; 4];
            let mut count = 0u64;
            for sy in rows.clone() {
                let line = &px[sy * sw * 4..(sy + 1) * sw * 4];
                for p in line[cols.start * 4..cols.end * 4].as_chunks::<4>().0 {
                    let a = p[3] as u64;
                    sum[0] += p[0] as u64 * a;
                    sum[1] += p[1] as u64 * a;
                    sum[2] += p[2] as u64 * a;
                    sum[3] += a;
                    count += 1;
                }
            }
            let [r, g, b, a] = sum;
            // Fully transparent: black, as the decoders leave it.
            let color = |c: u64| (c + a / 2).checked_div(a).unwrap_or(0).min(255) as u8;
            let alpha = ((a + count / 2) / count.max(1)) as u8;
            out[(y * dw + x) * 4..(y * dw + x) * 4 + 4].copy_from_slice(&[
                color(r),
                color(g),
                color(b),
                alpha,
            ]);
        }
    }
    Pixmap::from_rgba8(PhysicalSize::new(dw as u32, dh as u32), out)
}

/// Two source rows at a time, with the same rounding as `average`.
fn half(src: &Pixmap, to: PhysicalSize) -> Pixmap {
    let stride = src.stride();
    let mut output = Pixmap::new(to);
    let row_len = output.stride();
    let rows = src.as_bytes().chunks_exact(2 * stride);
    for (pair, dst) in rows.zip(output.as_bytes_mut().chunks_exact_mut(row_len)) {
        let (top, bottom) = pair.split_at(stride);
        let a = top.as_chunks::<8>().0;
        let b = bottom.as_chunks::<8>().0;
        for ((p, q), out) in a.iter().zip(b).zip(dst.as_chunks_mut::<4>().0) {
            if p[3] & p[7] & q[3] & q[7] == 255 {
                for c in 0..3 {
                    let sum = p[c] as u16 + p[c + 4] as u16 + q[c] as u16 + q[c + 4] as u16;
                    out[c] = ((sum + 2) >> 2) as u8;
                }
                out[3] = 255;
            } else {
                let alpha = p[3] as u32 + p[7] as u32 + q[3] as u32 + q[7] as u32;
                if let Some(divisor) = std::num::NonZeroU32::new(alpha) {
                    for c in 0..3 {
                        let sum = p[c] as u32 * p[3] as u32
                            + p[c + 4] as u32 * p[7] as u32
                            + q[c] as u32 * q[3] as u32
                            + q[c + 4] as u32 * q[7] as u32;
                        out[c] = ((sum + alpha / 2) / divisor) as u8;
                    }
                    out[3] = ((alpha + 2) >> 2) as u8;
                }
            }
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_keep_aspect_and_never_enlarge() {
        let size = PhysicalSize::new;
        let image = Pixmap::new(size(17, 13));
        for (bounds, expected) in [
            (size(17, 13), size(17, 13)),
            (size(200, 100), size(17, 13)),
            (size(9, 12), size(9, 7)),
            (size(100, 4), size(5, 4)),
            (size(1, 1), size(1, 1)),
            (size(0, 12), size(0, 0)),
        ] {
            assert_eq!(image.thumbnail(bounds).size(), expected);
        }
        assert_eq!(fit(size(1, 1000), size(1, 2)), size(1, 2));
        assert_eq!(
            fit(size(u32::MAX, u32::MAX), size(u32::MAX - 1, u32::MAX)),
            size(u32::MAX - 1, u32::MAX - 1)
        );
        assert_eq!(
            Pixmap::new(size(0, 0)).thumbnail(size(8, 8)).size(),
            size(0, 0)
        );
    }

    #[test]
    fn half_matches_area_averaging_for_every_alpha() {
        let mut seed = 37u32;
        let mut image = Pixmap::new(PhysicalSize::new(258, 130));
        for mode in 0..4 {
            for (i, p) in image
                .as_bytes_mut()
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .enumerate()
            {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                *p = seed.to_le_bytes();
                p[3] = match mode {
                    0 => 255,
                    1 => 0,
                    2 => i as u8,
                    _ => p[3],
                };
            }
            assert_eq!(
                image.thumbnail(PhysicalSize::new(129, 65)),
                average(&image, 129, 65)
            );
        }
    }

    #[test]
    fn still_preview_and_decode_share_the_first_frame() {
        let gif = include_bytes!("../../tests/fixtures/animation/pixels.gif");
        let image = Pixmap::decode(gif).unwrap();
        for size in [
            PhysicalSize::new(2, 1),
            PhysicalSize::new(8, 8),
            PhysicalSize::new(0, 1),
        ] {
            assert_eq!(
                Pixmap::decode_thumbnail(gif, size).unwrap(),
                image.thumbnail(size)
            );
        }
        assert!(Pixmap::decode_thumbnail(b"unknown", PhysicalSize::new(1, 1)).is_err());
    }

    #[test]
    fn jpeg_decoder_reduces_before_resampling() {
        let (w, h) = (257, 129);
        let rgba = [44u8, 132, 210, 255].repeat(w * h);
        let encoded =
            oxideav_mjpeg::encode_rgba8(w as u32, h as u32, &rgba, &Default::default()).unwrap();
        let bounds = PhysicalSize::new(55, 55);
        let result = Pixmap::decode_thumbnail(&encoded, bounds).unwrap();
        assert_eq!(result.size(), PhysicalSize::new(55, 28));
        assert_eq!(
            result,
            jpeg_reduced(&encoded, &|s| fit(s, bounds)).unwrap().pixmap
        );
        let [r, g, b, a] = result.pixel(24, 12).unwrap();
        assert!(r.abs_diff(44) < 10 && g.abs_diff(132) < 10 && b.abs_diff(210) < 10 && a == 255);
    }
}
