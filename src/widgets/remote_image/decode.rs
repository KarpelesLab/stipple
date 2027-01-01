//! Decoding a picture at the size it's shown at: a JPEG through its
//! decoder's DCT scaling (a half, a quarter or an eighth of its size,
//! without ever making the full-size picture), then any format shrunk by
//! averaging the pixels each target pixel covers.

use crate::geometry::PhysicalSize;
use crate::render::orientation::Orientation;
use crate::render::{ImageFit, Pixmap};

/// The size a picture is wanted at, in physical pixels: a box, one side of
/// one, or nothing (its own size). Never more than its own size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Want {
    width: Option<u32>,
    height: Option<u32>,
    /// Both sides at least the box's (a picture covering its box, or
    /// stretched to it); otherwise one side fits in it.
    cover: bool,
}

impl Want {
    /// Shown `width` × `height` logical pixels (either unknown) at `scale`
    /// physical pixels per logical one, placed by `fit`.
    pub(crate) fn new(width: Option<f64>, height: Option<f64>, scale: f64, fit: ImageFit) -> Self {
        let px = |v: Option<f64>| {
            v.filter(|v| v.is_finite() && *v > 0.0)
                .map(|v| (v * scale).ceil().clamp(1.0, u32::MAX as f64) as u32)
        };
        Want {
            width: px(width),
            height: px(height),
            cover: fit != ImageFit::Contain,
        }
    }

    /// Its own size.
    pub(crate) fn is_natural(self) -> bool {
        self.width.is_none() && self.height.is_none()
    }

    /// A size that serves both `self` and `other`: the bigger of each side,
    /// both sides kept whole where one of them asked for only one.
    pub(crate) fn merge(self, other: Want) -> Want {
        if self.is_natural() || other.is_natural() {
            return Want::default();
        }
        let max = |a: Option<u32>, b: Option<u32>| match (a, b) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        Want {
            width: max(self.width, other.width),
            height: max(self.height, other.height),
            cover: self.cover
                || other.cover
                || self.width.is_some() != other.width.is_some()
                || self.height.is_some() != other.height.is_some(),
        }
    }

    /// The size to decode a `natural`-sized picture at: scaled down
    /// evenly until the box is just met, never up.
    pub(crate) fn size_for(self, natural: PhysicalSize) -> PhysicalSize {
        let (nw, nh) = (natural.width.max(1) as f64, natural.height.max(1) as f64);
        let sx = self.width.map(|w| w as f64 / nw);
        let sy = self.height.map(|h| h as f64 / nh);
        let s = match (sx, sy) {
            (None, None) => 1.0,
            (Some(s), None) | (None, Some(s)) => s,
            (Some(x), Some(y)) if self.cover => x.max(y),
            (Some(x), Some(y)) => x.min(y),
        }
        .min(1.0);
        if s >= 1.0 {
            return natural;
        }
        // Rounded up (a pixel short shows), but not for a rounding error.
        let side = |n: f64, full: u32| ((n * s - 1e-6).ceil() as u32).clamp(1, full.max(1));
        PhysicalSize::new(side(nw, natural.width), side(nh, natural.height))
    }

    /// Whether a picture decoded at `have` (of a `natural` one) is too small
    /// for `self`: a side short by more than a pixel or two, where the
    /// picture has more to give.
    pub(crate) fn wants_more(self, have: PhysicalSize, natural: PhysicalSize) -> bool {
        let need = self.size_for(natural);
        let short = |need: u32, have: u32, full: u32| have < full && need > have + have / 32 + 1;
        short(need.width, have.width, natural.width)
            || short(need.height, have.height, natural.height)
    }
}

/// A decoded picture, and the size of the picture in the file.
#[derive(Debug)]
pub(crate) struct Decoded {
    pub(crate) pixmap: Pixmap,
    pub(crate) natural: PhysicalSize,
}

/// Decode `bytes` (a PNG, JPEG, WebP, GIF or BMP) at the size `want` asks
/// for.
pub(crate) fn decode(bytes: &[u8], want: Want) -> Result<Decoded, String> {
    if !want.is_natural()
        && let Some(decoded) = jpeg_reduced(bytes, want)
    {
        return Ok(decoded);
    }
    let pixmap = Pixmap::decode(bytes).map_err(|e| e.to_string())?;
    let natural = pixmap.size();
    Ok(Decoded {
        pixmap: shrink(pixmap, want.size_for(natural)),
        natural,
    })
}

/// A JPEG decoded at a half, a quarter or an eighth of its size, when that
/// is still at least what `want` needs, then shrunk to it. `None` for other
/// formats, for a JPEG that's needed whole, and for one the reduced decode
/// can't do (12-bit, lossless, hierarchical), which decode whole instead.
fn jpeg_reduced(bytes: &[u8], want: Want) -> Option<Decoded> {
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
    let need = want.size_for(natural);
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
    Some(Decoded {
        pixmap: shrink(orientation.apply(pixmap), need),
        natural,
    })
}

/// `src` scaled down to `to` (no side grows): each target pixel the average
/// of the source pixels it covers, weighted by their alpha so transparent
/// pixels don't darken the edges of what's opaque.
pub(crate) fn shrink(src: Pixmap, to: PhysicalSize) -> Pixmap {
    let from = src.size();
    let (dw, dh) = (to.width.min(from.width), to.height.min(from.height));
    if (dw, dh) == (from.width, from.height) || dw == 0 || dh == 0 {
        return src;
    }
    let (sw, sh) = (from.width as usize, from.height as usize);
    let (dw, dh) = (dw as usize, dh as usize);
    let px = src.as_bytes();
    let mut out = vec![0u8; dw * dh * 4];
    // The source columns each target column covers.
    let span = |d: usize, s: usize, n: usize| {
        let a = d * s / n;
        let b = ((d + 1) * s / n).max(a + 1).min(s);
        a..b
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
