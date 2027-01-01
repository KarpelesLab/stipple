//! Decoding a picture at the size it's shown at: a JPEG through its
//! decoder's DCT scaling (a half, a quarter or an eighth of its size,
//! without ever making the full-size picture), then any format shrunk by
//! averaging the pixels each target pixel covers.

use crate::geometry::PhysicalSize;
pub(crate) use crate::render::thumbnail::Decoded;
use crate::render::thumbnail::decode_at;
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

/// Decode the first picture at the requested display size.
pub(crate) fn decode(bytes: &[u8], want: Want) -> Result<Decoded, String> {
    if want.is_natural() {
        let pixmap = Pixmap::decode(bytes).map_err(|e| e.to_string())?;
        return Ok(Decoded {
            natural: pixmap.size(),
            pixmap,
        });
    }
    decode_at(bytes, |natural| want.size_for(natural)).map_err(|e| e.to_string())
}
