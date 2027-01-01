//! How a YUV image's values map to RGB: the matrix (BT.601, BT.709 or
//! BT.2020) and the range (full, or the video "limited" range), as one 3×4
//! matrix every converter uses, the shaders and the CPU alike; and for HDR
//! and wide-gamut pictures, the transfer and primaries they're mapped from
//! to the SDR, BT.709 (sRGB) target ([`hdr`]).

pub(crate) mod hdr;

/// The color space of a YUV [`ExternalImage`](super::ExternalImage)
/// ([`Nv12`](super::ExternalFormat::Nv12)) or
/// [`YuvImage`](crate::render::YuvImage): which matrix turns its Y, Cb, Cr
/// into R, G, B, and whether they use the full 0–255 range or the video
/// range (luma 16–235, chroma 16–240). Cameras deliver full range BT.601
/// (the default); video decoders mostly limited range BT.709, and BT.2020
/// for wide-gamut (HDR) streams. The matrix and the range give R′G′B′; a
/// picture's [`YuvTransfer`] and [`YuvPrimaries`] say how those map to the
/// display's (PQ and HLG tone mapped, BT.2020 mapped to BT.709).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum YuvColorSpace {
    /// BT.601, full range (JPEG's, the camera's): the default.
    #[default]
    Bt601Full,
    /// BT.601, limited (video) range: standard-definition video, Core
    /// Video's `420v`.
    Bt601Limited,
    /// BT.709, full range.
    Bt709Full,
    /// BT.709, limited (video) range: HD video.
    Bt709Limited,
    /// BT.2020 (non-constant luminance), full range.
    Bt2020Full,
    /// BT.2020 (non-constant luminance), limited (video) range: UHD and
    /// 10-bit streams.
    Bt2020Limited,
}

/// How a YUV picture's R′G′B′ (what its [`YuvColorSpace`]'s matrix gives)
/// encode light: H.273's transfer characteristics, as far as the renderers
/// tell them apart. A [`Pq`](Self::Pq) or [`Hlg`](Self::Hlg) picture is
/// tone mapped to the SDR range as it's drawn (BT.2390's EETF on the
/// brightest channel, from the picture's peak luminance, a nominal 1000
/// cd/m² where it doesn't say, to SDR white at BT.2408's 203 cd/m²:
/// `docs/video.md` has the steps), or in a window that asked for HDR
/// output ([`WindowAttributes::hdr`](crate::platform::WindowAttributes::hdr))
/// on a display that shows more, to what the display shows; an SDR one is
/// drawn as its values are.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum YuvTransfer {
    /// Standard dynamic range: BT.709's transfer (BT.601's, BT.2020's,
    /// sRGB's and any other gamma), its values drawn as they are. The
    /// default.
    #[default]
    Sdr,
    /// SMPTE ST 2084, BT.2100's perceptual quantization (PQ): HDR10 and
    /// most HDR streams.
    Pq,
    /// ARIB STD-B67, BT.2100's hybrid log-gamma (HLG): broadcast HDR and
    /// phones' HDR video.
    Hlg,
}

/// The primaries (and white) a YUV picture's R′G′B′ are relative to.
/// [`Bt2020`](Self::Bt2020)'s wider gamut is mapped to BT.709's (sRGB's,
/// the renderers' targets') in linear light as it's drawn, a color outside
/// it clipped channel by channel.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum YuvPrimaries {
    /// BT.709's (sRGB's; BT.601's are taken as these): the target's own,
    /// drawn as they are. The default.
    #[default]
    Bt709,
    /// BT.2020's (BT.2100's): UHD, HDR and wide color gamut streams.
    Bt2020,
}

impl YuvTransfer {
    /// The one H.273 transfer characteristics `code` is: 16 PQ, 18 HLG,
    /// any other SDR.
    #[allow(dead_code)] // for the video decoders built in
    pub(crate) fn from_h273(code: u8) -> YuvTransfer {
        match code {
            16 => YuvTransfer::Pq,
            18 => YuvTransfer::Hlg,
            _ => YuvTransfer::Sdr,
        }
    }
}

/// Everything a YUV picture's samples are converted with: the color space
/// (matrix and range), the transfer, the primaries and the peak luminance.
/// What the renderers take from a [`YuvImage`](crate::render::YuvImage) or
/// a YUV [`ExternalImage`](super::ExternalImage).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct YuvColor {
    pub(crate) space: YuvColorSpace,
    pub(crate) transfer: YuvTransfer,
    pub(crate) primaries: YuvPrimaries,
    /// The brightest light a PQ picture holds, in cd/m² (its stream's
    /// MaxCLL, else its mastering display's peak): what its tone curve
    /// takes to white. 0 where it isn't said (a nominal 1000 cd/m²).
    pub(crate) peak: u16,
}

impl From<YuvColorSpace> for YuvColor {
    fn from(space: YuvColorSpace) -> YuvColor {
        YuvColor {
            space,
            ..YuvColor::default()
        }
    }
}

/// What a YUV shader converts the samples it reads with: the matrix's
/// rows (taking `[y, cb, cr, 1]` as the textures hold them to R′G′B′), the
/// HDR parameters ([`YuvColor::hdr`]: all 0 for a picture drawn as the
/// matrix gives it), and the headroom of the target it draws on.
#[allow(dead_code)] // for the GPU executors built in
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct YuvConvert {
    pub(crate) rows: [f32; 12],
    pub(crate) hdr: [f32; 3],
    /// How many times SDR white the target shows: what a PQ or HLG
    /// picture's tone curve takes its peak to ([`hdr::target_peak`]). 1
    /// (what [`YuvColor::convert`] gives) on an SDR target, as every
    /// executor's is but an extended-range one's ([`at`](Self::at)).
    pub(crate) headroom: f32,
}

#[allow(dead_code)] // for the GPU executors built in
impl YuvConvert {
    /// Drawn on a target that shows `headroom` times SDR white (an
    /// extended-range one; 1 or less, or NaN, is an SDR target).
    pub(crate) fn at(self, headroom: f32) -> YuvConvert {
        YuvConvert {
            headroom: if headroom > 1.0 { headroom } else { 1.0 },
            ..self
        }
    }
}

/// How a texture of 10-bit samples holds each one: its code (`0..=1023`)
/// as a half float, exactly. The matrix takes a sample as its 8-bit value
/// over 255, and a 10-bit code is four times that (the 10-bit levels are
/// the 8-bit ones times 4: black 64, white 940, neutral chroma 512), so
/// such a texture's matrix is [`YuvColor::rows`] at this scale.
#[allow(dead_code)] // for the GPU executors built in
pub(crate) const HALF_CODE_SCALE: f32 = 1.0 / 1020.0;

/// How a 16-bit normalized texture of 10-bit samples in their high bits
/// (P010's, an `IOSurface` of `x420` or `xf20`) holds each one: its code
/// times 64, over 65535. The matrix takes the code over 1020 ([`HALF_CODE_SCALE`]),
/// so such a texture's matrix is [`YuvColor::rows`] at this scale.
#[allow(dead_code)] // for the Metal executor
pub(crate) const UNORM_HIGH_TEN_SCALE: f32 = 65535.0 / (64.0 * 1020.0);

#[allow(dead_code)] // for the GPU executors built in
impl YuvColor {
    /// Drawn as its matrix gives it, as an 8-bit SDR BT.709 picture always
    /// was: neither tone mapped nor mapped from BT.2020.
    pub(crate) fn plain(self) -> bool {
        self.transfer == YuvTransfer::Sdr && self.primaries == YuvPrimaries::Bt709
    }

    /// The matrix's rows ([`YuvColorSpace::rows`]) for samples a texture
    /// holds at `scale` times the matrix's (1 for 8-bit textures,
    /// [`HALF_CODE_SCALE`] for 10-bit codes in half floats): Y's, Cb's and
    /// Cr's weights scaled, the offsets as they are.
    pub(crate) fn rows(self, scale: f32) -> [f32; 12] {
        let mut m = self.space.rows();
        for row in m.as_chunks_mut::<4>().0 {
            for w in &mut row[..3] {
                *w *= scale;
            }
        }
        m
    }

    /// The CPU's conversion of an HDR or wide-gamut picture whose samples'
    /// codes are `per_code` of the matrix's scale (`1 / 255` for 8-bit
    /// ones, [`HALF_CODE_SCALE`] for 10-bit ones).
    pub(crate) fn mapper(self, per_code: f32) -> Mapper {
        Mapper {
            rows: self.rows(per_code),
            sdr: hdr::ToSdr::new(self.transfer, self.primaries, self.peak),
        }
    }

    /// What a shader converts samples read from textures that hold them
    /// at `scale` with (see [`rows`](Self::rows)), on an SDR target.
    pub(crate) fn convert(self, scale: f32) -> YuvConvert {
        YuvConvert {
            rows: self.rows(scale),
            hdr: self.hdr(),
            headroom: 1.0,
        }
    }

    /// The shaders' HDR parameters: the transfer (0 SDR, 1 PQ, 2 HLG),
    /// whether the primaries are BT.2020's (1) to map to BT.709's (else 0),
    /// and the tone curve's source peak in PQ ([`hdr::source_peak`]; 0 for
    /// SDR). All 0: the matrix's R′G′B′ drawn as they are.
    pub(crate) fn hdr(self) -> [f32; 3] {
        let transfer = match self.transfer {
            YuvTransfer::Sdr => 0.0,
            YuvTransfer::Pq => 1.0,
            YuvTransfer::Hlg => 2.0,
        };
        let gamut = match self.primaries {
            YuvPrimaries::Bt709 => 0.0,
            YuvPrimaries::Bt2020 => 1.0,
        };
        [transfer, gamut, hdr::source_peak(self.transfer, self.peak)]
    }
}

/// An HDR or wide-gamut picture's samples to 8-bit sRGB on the CPU: the
/// matrix in floating point (its weights per sample code), then the steps
/// of [`hdr`] through their tables. Made once a picture
/// ([`YuvColor::mapper`]).
pub(crate) struct Mapper {
    rows: [f32; 12],
    sdr: hdr::ToSdr,
}

impl Mapper {
    /// One pixel's Y, Cb and Cr codes as RGB.
    #[inline(always)]
    pub(crate) fn rgb(&self, y: f32, cb: f32, cr: f32) -> [u8; 3] {
        let m = &self.rows;
        let v = |r: usize| {
            let m = &m[r * 4..r * 4 + 4];
            (m[0] * y + m[1] * cb + m[2] * cr + m[3]).clamp(0.0, 1.0)
        };
        self.sdr.map8([v(0), v(1), v(2)])
    }
}

impl YuvColorSpace {
    /// The rows of the matrix taking `[y, cb, cr, 1]` (each `0.0..=1.0`, as a
    /// shader samples them) to `r`, `g` and `b`.
    pub(crate) fn matrix(self) -> [[f32; 4]; 3] {
        let (kr, kb, limited) = match self {
            YuvColorSpace::Bt601Full => (0.299, 0.114, false),
            YuvColorSpace::Bt601Limited => (0.299, 0.114, true),
            YuvColorSpace::Bt709Full => (0.2126, 0.0722, false),
            YuvColorSpace::Bt709Limited => (0.2126, 0.0722, true),
            YuvColorSpace::Bt2020Full => (0.2627, 0.0593, false),
            YuvColorSpace::Bt2020Limited => (0.2627, 0.0593, true),
        };
        let kg = 1.0 - kr - kb;
        // Chroma's coefficients, for values centered on zero.
        let r_cr = 2.0 * (1.0 - kr);
        let b_cb = 2.0 * (1.0 - kb);
        let g_cb = -2.0 * kb * (1.0 - kb) / kg;
        let g_cr = -2.0 * kr * (1.0 - kr) / kg;
        // y' = (y - y0) * ys, c' = (c - c0) * cs.
        let (y0, ys, cs) = if limited {
            (16.0 / 255.0, 255.0 / 219.0, 255.0 / 224.0)
        } else {
            (0.0, 1.0, 1.0)
        };
        let c0 = 128.0 / 255.0;
        let row = |a_cb: f64, a_cr: f64| {
            let (a_cb, a_cr) = (a_cb * cs, a_cr * cs);
            [
                ys as f32,
                a_cb as f32,
                a_cr as f32,
                (-y0 * ys - c0 * (a_cb + a_cr)) as f32,
            ]
        };
        [row(0.0, r_cr), row(g_cb, g_cr), row(b_cb, 0.0)]
    }

    /// Whether its values use the full range (else the video range).
    #[allow(dead_code)] // for the GLES executor and the tests
    pub(crate) fn full_range(self) -> bool {
        matches!(
            self,
            YuvColorSpace::Bt601Full | YuvColorSpace::Bt709Full | YuvColorSpace::Bt2020Full
        )
    }

    /// One pixel's 8-bit Y, Cb, Cr as RGB.
    #[cfg(test)]
    pub(crate) fn to_rgb(self, y: u8, cb: u8, cr: u8) -> [u8; 3] {
        if self == YuvColorSpace::Bt601Full {
            // Exactly as the camera converts its frames.
            return crate::camera::yuv_to_rgb(y, cb, cr);
        }
        let v = [y as f32 / 255.0, cb as f32 / 255.0, cr as f32 / 255.0];
        self.matrix().map(|m| {
            let c = m[0] * v[0] + m[1] * v[1] + m[2] * v[2] + m[3];
            (c * 255.0).round().clamp(0.0, 255.0) as u8
        })
    }

    /// The matrix as 12 floats, row after row (a shader's three `vec4`s).
    #[allow(dead_code)] // for the GPU executors built in
    pub(crate) fn rows(self) -> [f32; 12] {
        let m = self.matrix();
        let mut out = [0.0; 12];
        for (i, r) in m.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(r);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_matrices_agree_with_the_camera_and_the_standards() {
        // Full range BT.601 matches the camera's integer conversion within a
        // step.
        let full = YuvColorSpace::Bt601Full.matrix();
        for (y, cb, cr) in [(128u8, 128u8, 128u8), (76, 85, 255), (200, 30, 90)] {
            let want = crate::camera::yuv_to_rgb(y, cb, cr);
            let v = [y as f32 / 255.0, cb as f32 / 255.0, cr as f32 / 255.0];
            for (m, w) in full.iter().zip(want) {
                let c = (m[0] * v[0] + m[1] * v[1] + m[2] * v[2] + m[3]) * 255.0;
                let c = c.round().clamp(0.0, 255.0);
                assert!((c - w as f32).abs() <= 1.0, "{y} {cb} {cr}: {c} vs {w}");
            }
        }
        // Limited range: 16 is black, 235 white, neutral chroma gray.
        for cs in [YuvColorSpace::Bt601Limited, YuvColorSpace::Bt709Limited] {
            assert_eq!(cs.to_rgb(16, 128, 128), [0, 0, 0]);
            assert_eq!(cs.to_rgb(235, 128, 128), [255, 255, 255]);
            assert_eq!(cs.to_rgb(126, 128, 128), [128, 128, 128]);
        }
        // BT.709's pure red (limited): Y 63, Cb 102, Cr 240.
        let [r, g, b] = YuvColorSpace::Bt709Limited.to_rgb(63, 102, 240);
        assert!(r >= 253 && g <= 2 && b <= 2, "{r} {g} {b}");
        // BT.2020's (limited): Y 74, Cb 97, Cr 240.
        let [r, g, b] = YuvColorSpace::Bt2020Limited.to_rgb(74, 97, 240);
        assert!(r >= 253 && g <= 2 && b <= 2, "{r} {g} {b}");
        assert!(YuvColorSpace::Bt2020Full.full_range());
        assert!(!YuvColorSpace::Bt2020Limited.full_range());
        // The rows are the matrix's.
        assert_eq!(
            YuvColorSpace::Bt709Full.rows()[4..8],
            YuvColorSpace::Bt709Full.matrix()[1]
        );
    }
}
