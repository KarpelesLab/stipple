//! Decoded 4:2:0 pictures in memory (a software decoder's planes, a
//! platform decoder's NV12 read back or locked, its planar output) as
//! images: YUV pictures ([`YuvImage`]) the renderers convert as they draw
//! them, the GPU ones in their shaders, the software one once per frame;
//! with the stream's transfer and primaries, an HDR one tone mapped as it's
//! drawn. A picture lent by a decoder is copied once, into planes of its
//! own: I420 where its chroma planes are planar, NV12 where they're
//! interleaved; P010 where its samples are 16 bits (a 10-bit stream's, its
//! 10 bits at the top of each).

use crate::geometry::PhysicalSize;
use crate::platform::external::YuvColor;
use crate::render::external::{YuvColorSpace, YuvPrimaries, YuvTransfer};
use crate::render::{ExternalImage, YuvFormat, YuvImage};
use std::ffi::CStr;
use std::sync::Arc;

/// The color space a stream that doesn't say is taken to be in: BT.601 up
/// to 576 lines, BT.709 above, limited range (as nearly every video is):
/// [`signaled_color`]'s for a stream that signals nothing.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn default_color(height: u32) -> YuvColorSpace {
    if height > 576 {
        YuvColorSpace::Bt709Limited
    } else {
        YuvColorSpace::Bt601Limited
    }
}

/// A stream's transfer and primaries from its H.273 code points: PQ (16)
/// and HLG (18), any other SDR; BT.2020's primaries (9), BT.709's for
/// BT.709's, BT.601's and the older ones (1, 4 to 8), and for any other
/// (unspecified, or ones the renderers don't map) BT.2020's where the
/// stream is HDR (it always is in them) and BT.709's where it isn't, as
/// it was drawn before.
pub(super) fn transfer_and_primaries(transfer: u8, primaries: u8) -> (YuvTransfer, YuvPrimaries) {
    let transfer = YuvTransfer::from_h273(transfer);
    let primaries = match primaries {
        9 => YuvPrimaries::Bt2020,
        1 | 4..=8 => YuvPrimaries::Bt709,
        _ if transfer != YuvTransfer::Sdr => YuvPrimaries::Bt2020,
        _ => YuvPrimaries::Bt709,
    };
    (transfer, primaries)
}

/// The color of a `height`-line picture of a stream whose container
/// signals `signal`: its matrix (BT.709, BT.601 or BT.2020; else
/// [`default_color`]'s) and range, its transfer and primaries
/// ([`transfer_and_primaries`]).
#[cfg_attr(
    not(any(target_os = "linux", target_os = "windows", target_os = "android")),
    allow(dead_code)
)]
pub(super) fn signaled_color(signal: oxideav_core::ColorSignal, height: u32) -> YuvColor {
    use YuvColorSpace::*;
    let full = signal.range == oxideav_core::ColorRange::Full;
    let (limited, full_range) = match signal.matrix.code_point() {
        1 => (Bt709Limited, Bt709Full),
        5 | 6 => (Bt601Limited, Bt601Full),
        9 | 10 => (Bt2020Limited, Bt2020Full),
        _ if height > 576 => (Bt709Limited, Bt709Full),
        _ => (Bt601Limited, Bt601Full),
    };
    let (transfer, primaries) =
        transfer_and_primaries(signal.transfer.code_point(), signal.primaries.code_point());
    YuvColor {
        space: if full { full_range } else { limited },
        transfer,
        primaries,
        peak: 0,
    }
}

/// The color an Android decoder's output format says (`MediaFormat`'s
/// `color-standard`, `color-range` and `color-transfer`, read by `get`),
/// what it leaves out as in `color`.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
pub(super) fn media_format_color(get: impl Fn(&CStr) -> Option<i32>, color: YuvColor) -> YuvColor {
    use YuvColorSpace::*;
    let (standard, range) = (get(c"color-standard"), get(c"color-range"));
    let transfer = get(c"color-transfer");
    if standard.is_none() && range.is_none() && transfer.is_none() {
        return color;
    }
    // COLOR_RANGE_FULL 1, LIMITED 2.
    let full = range.map_or(color.space.full_range(), |r| r == 1);
    // COLOR_STANDARD_BT709 1, BT601_PAL 2, BT601_NTSC 4, BT2020 6: as an
    // H.273 matrix (else the one it had).
    let matrix = match (standard, color.space) {
        (Some(1), _) | (None, Bt709Limited | Bt709Full) => 1,
        (Some(6), _) | (None, Bt2020Limited | Bt2020Full) => 9,
        _ => 6,
    };
    let space = match (matrix, full) {
        (1, false) => Bt709Limited,
        (1, true) => Bt709Full,
        (9, false) => Bt2020Limited,
        (9, true) => Bt2020Full,
        (_, false) => Bt601Limited,
        (_, true) => Bt601Full,
    };
    // COLOR_TRANSFER_ST2084 6, HLG 7.
    let (transfer, primaries) = transfer_and_primaries(
        match transfer {
            Some(6) => 16,
            Some(7) => 18,
            _ => 2,
        },
        match standard {
            Some(6) => 9,
            Some(1 | 2 | 4) => 1,
            _ => 2,
        },
    );
    YuvColor {
        space,
        transfer,
        primaries,
        peak: color.peak,
    }
}

/// Whether `planes` (each its bytes from its first row and the bytes from
/// a row to the next) hold a `size` picture in `format`: as many as it has,
/// each with the rows its size needs (a last row may stop where its samples
/// do).
pub(super) fn fits(format: YuvFormat, size: PhysicalSize, planes: &[(&[u8], usize)]) -> bool {
    if size.width == 0 || size.height == 0 || planes.len() < format.planes() {
        return false;
    }
    planes
        .iter()
        .enumerate()
        .take(format.planes())
        .all(|(i, &(data, stride))| {
            let row = format.row_bytes(i, size);
            let rows = format.plane_size(i, size).height as usize;
            stride >= row
                && (rows - 1)
                    .checked_mul(stride)
                    .and_then(|n| n.checked_add(row))
                    .is_some_and(|need| data.len() >= need)
        })
}

/// A `size` picture in `format` made of `planes` (each its bytes and the
/// bytes from a row to the next), taken as they are, without a copy, in
/// `color` (a color space, or that with a transfer and primaries); `None`
/// if they don't hold it ([`fits`]).
pub(super) fn from_planes(
    format: YuvFormat,
    size: PhysicalSize,
    planes: Vec<(Vec<u8>, usize)>,
    color: impl Into<YuvColor>,
) -> Option<Arc<ExternalImage>> {
    let refs: Vec<(&[u8], usize)> = planes.iter().map(|(d, s)| (d.as_slice(), *s)).collect();
    if !fits(format, size, &refs) {
        return None;
    }
    let image = YuvImage::from_planes(format, size, planes).ok()?;
    Some(Arc::new(ExternalImage::from_yuv(Arc::new(
        image.with_color(color.into()),
    ))))
}

/// A `size` NV12 or P010 picture (`format`: its luma rows `ys` bytes apart
/// in `y`, its interleaved chroma rows `uvs` apart in `uv`, a buffer lent
/// until this returns; P010's samples two bytes each, little-endian, their
/// 10 bits at the top) as an image of its planes, copied with their rows
/// packed.
#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
pub(super) fn image(
    format: YuvFormat,
    size: PhysicalSize,
    (y, ys): (&[u8], usize),
    (uv, uvs): (&[u8], usize),
    color: impl Into<YuvColor>,
) -> Option<Arc<ExternalImage>> {
    if format.planar() {
        return None;
    }
    let lent = [(y, ys), (uv, uvs)];
    if !fits(format, size, &lent) {
        return None;
    }
    let planes = lent
        .iter()
        .enumerate()
        .map(|(i, &(data, stride))| {
            let row = format.row_bytes(i, size);
            let rows = format.plane_size(i, size).height as usize;
            let mut packed = Vec::with_capacity(row * rows);
            for r in 0..rows {
                packed.extend_from_slice(&data[r * stride..r * stride + row]);
            }
            (packed, row)
        })
        .collect();
    from_planes(format, size, planes, color)
}

/// One chroma plane of a 4:2:0 picture: its bytes from its first sample,
/// the bytes between its rows and between its samples (1 planar, 2 when
/// the two planes are interleaved; twice that for 16-bit samples).
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
#[derive(Clone, Copy)]
pub(super) struct Chroma<'a> {
    pub(super) data: &'a [u8],
    pub(super) row_stride: usize,
    pub(super) pixel_stride: usize,
}

/// A `size` 4:2:0 picture lent by a decoder (its luma rows `ys` bytes
/// apart in `y`, its chroma planes `u` and `v`) as an image of its planes,
/// copied once with their rows packed: I420 where each chroma plane's
/// samples are side by side (a decoder's planar output, the emulator's
/// buffers), NV12 where they're interleaved (Cb, Cr pairs copied row by
/// row; NV21's, or any other spacing, gathered into such pairs). A `deep`
/// one's samples are two bytes each, little-endian, their 10 bits at the
/// top (P010's, a 10-bit stream's): it is P010, its pairs copied or
/// gathered so. `None` if a plane is shorter than its strides say.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
pub(super) fn from_420(
    deep: bool,
    size: PhysicalSize,
    (y, ys): (&[u8], usize),
    u: Chroma<'_>,
    v: Chroma<'_>,
    color: impl Into<YuvColor>,
) -> Option<Arc<ExternalImage>> {
    let (w, h) = (size.width as usize, size.height as usize);
    if w == 0 || h == 0 {
        return None;
    }
    // Bytes a sample.
    let n = if deep { 2 } else { 1 };
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let luma = packed(y, ys, w * n, h)?;
    if !deep && u.pixel_stride == 1 && v.pixel_stride == 1 {
        let (cb, cr) = (
            packed(u.data, u.row_stride, cw, ch)?,
            packed(v.data, v.row_stride, cw, ch)?,
        );
        let planes = vec![(luma, w), (cb, cw), (cr, cw)];
        return from_planes(YuvFormat::I420, size, planes, color);
    }
    // Cb, Cr pairs (Cr a sample after Cb): each row's pairs as they are,
    // the last Cr (past the end of the Cb plane's bytes) from its own.
    let pairs = u.pixel_stride == 2 * n
        && v.pixel_stride == 2 * n
        && u.row_stride == v.row_stride
        && std::ptr::eq(v.data.as_ptr(), u.data.as_ptr().wrapping_add(n));
    let uv = match pairs.then(|| semi_planar(u, v, (cw, ch), n)).flatten() {
        Some(uv) => uv,
        None => interleave(u, v, (w, h), n)?,
    };
    let format = if deep {
        YuvFormat::P010
    } else {
        YuvFormat::Nv12
    };
    from_planes(format, size, vec![(luma, w * n), (uv, cw * 2 * n)], color)
}

/// The `w`×`h` bytes of a plane whose rows are `stride` apart in `data`
/// (its last row may stop at its last byte), packed.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
fn packed(data: &[u8], stride: usize, w: usize, h: usize) -> Option<Vec<u8>> {
    let need = (h - 1).checked_mul(stride)?.checked_add(w)?;
    if stride < w || data.len() < need {
        return None;
    }
    let mut out = Vec::with_capacity(w * h);
    for r in 0..h {
        out.extend_from_slice(&data[r * stride..][..w]);
    }
    Some(out)
}

/// NV12's (or, `n` bytes a sample, P010's) chroma plane (`cw` pairs a
/// row, `ch` rows, packed) from the Cb plane `u` of interleaved pairs,
/// whose Cr plane `v` starts a sample on.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
fn semi_planar(
    u: Chroma<'_>,
    v: Chroma<'_>,
    (cw, ch): (usize, usize),
    n: usize,
) -> Option<Vec<u8>> {
    let (rs, row) = (u.row_stride, cw * 2 * n);
    // Its last pair's Cb: the rest are before it.
    let last = (ch - 1).checked_mul(rs)?.checked_add(row - 2 * n)?;
    if rs < row || u.data.len() < last + n || v.data.len() < last + n {
        return None;
    }
    let mut out = Vec::with_capacity(row * ch);
    for r in 0..ch {
        out.extend_from_slice(u.data.get(r * rs..r * rs + row - n)?);
        out.extend_from_slice(v.data.get(r * rs + row - 2 * n..r * rs + row - n)?);
    }
    Some(out)
}

/// The `u` and `v` planes of a `w`×`h` picture (`n` bytes a sample)
/// interleaved as NV12's chroma plane (P010's for 2: `w` rounded up to
/// even samples a row); `None` if a plane is shorter than its strides say.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
pub(super) fn interleave(
    u: Chroma<'_>,
    v: Chroma<'_>,
    (w, h): (usize, usize),
    n: usize,
) -> Option<Vec<u8>> {
    /// Plane `p`'s sample `x` of row `row`.
    fn at<'a>(p: &Chroma<'a>, x: usize, row: usize, n: usize) -> Option<&'a [u8]> {
        let start = row * p.row_stride + x * p.pixel_stride;
        p.data.get(start..start + n)
    }
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let mut out = vec![0u8; cw * 2 * n * ch];
    for row in 0..ch {
        for x in 0..cw {
            let pair = (row * cw + x) * 2 * n;
            out[pair..pair + n].copy_from_slice(at(&u, x, row, n)?);
            out[pair + n..pair + 2 * n].copy_from_slice(at(&v, x, row, n)?);
        }
    }
    Some(out)
}

/// `COLOR_FormatYUV420Planar`, `...SemiPlanar` (the others are taken as
/// semi-planar unless the output format's `image-data` says otherwise:
/// flexible YUV in a buffer is NV12 on every decoder seen).
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
pub(super) const COLOR_FORMAT_PLANAR: i32 = 19;

/// `COLOR_FormatYUVP010` (Android 10): P010, what a decoder is asked for
/// for a 10-bit stream, its samples 16 bits with their 10 at the top.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
pub(super) const COLOR_FORMAT_YUVP010: i32 = 54;

/// Where one plane's samples are in a decoder's buffer: its first sample
/// (bytes from the picture's start), the bytes between its rows and
/// between its samples.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PlaneInfo {
    pub(super) offset: usize,
    pub(super) row_stride: usize,
    pub(super) pixel_stride: usize,
}

/// Where a decoder's own buffer puts a picture (`MediaCodec`'s `ByteBuffer`
/// mode).
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Layout {
    pub(super) stride: usize,
    pub(super) slice_height: usize,
    pub(super) planar: bool,
    pub(super) left: usize,
    pub(super) top: usize,
    pub(super) width: usize,
    pub(super) height: usize,
    /// Its samples are 16 bits (P010's: `COLOR_FormatYUVP010`, or
    /// `image-data` of 10 bits in 16).
    pub(super) deep: bool,
    /// The Y, Cb and Cr planes as the output format's `image-data` lays
    /// them out, where it does (else as the keys above say).
    pub(super) image: Option<[PlaneInfo; 3]>,
}

#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
impl Layout {
    /// The layout of a `w`×`h` picture until the decoder says otherwise.
    pub(super) fn new(w: usize, h: usize) -> Self {
        Self {
            stride: w,
            slice_height: h,
            planar: false,
            left: 0,
            top: 0,
            width: w,
            height: h,
            deep: false,
            image: None,
        }
    }

    /// The decoder's output format's: `get` reads its integer keys,
    /// `image_data` is its `image-data` buffer (empty if it has none).
    pub(super) fn read(&mut self, get: impl Fn(&CStr) -> Option<i32>, image_data: &[u8]) {
        let pos = |k: &CStr| get(k).filter(|&v| v >= 0).map(|v| v as usize);
        if let Some(c) = get(c"color-format") {
            self.planar = c == COLOR_FORMAT_PLANAR;
            self.deep = c == COLOR_FORMAT_YUVP010;
        }
        // Bytes a luma sample.
        let n = if self.deep { 2 } else { 1 };
        let (w, h) = (pos(c"width"), pos(c"height"));
        if let (Some(w), Some(h)) = (w, h) {
            self.width = w;
            self.height = h;
            self.stride = w * n;
            self.slice_height = h;
        }
        // P010's stride is in bytes, or, less than a row's bytes, in
        // samples (the buffer's whole width, before its crop).
        if let Some(s) = pos(c"stride").filter(|&s| s >= self.width) {
            self.stride = if s < self.width * n { s * n } else { s };
        }
        if let Some(s) = pos(c"slice-height").filter(|&s| s >= self.height) {
            self.slice_height = s;
        }
        if let (Some(l), Some(t), Some(r), Some(b)) = (
            pos(c"crop-left"),
            pos(c"crop-top"),
            pos(c"crop-right"),
            pos(c"crop-bottom"),
        ) && r >= l
            && b >= t
        {
            self.left = l;
            self.top = t;
            self.width = r - l + 1;
            self.height = b - t + 1;
        }
        self.image = media_image(image_data).map(|(planes, deep)| {
            self.deep = deep;
            planes
        });
    }

    /// Each plane's place in a buffer: as `image-data` says, else at the
    /// stride (bytes) and slice height, planar or Cb, Cr pairs (P010's two
    /// bytes a sample).
    pub(super) fn planes(&self) -> [PlaneInfo; 3] {
        if let Some(planes) = self.image {
            return planes;
        }
        if self.deep {
            let rs = self.stride;
            let chroma = |offset| PlaneInfo {
                offset,
                row_stride: rs,
                pixel_stride: 4,
            };
            let luma = rs * self.slice_height;
            let y = PlaneInfo {
                offset: 0,
                row_stride: rs,
                pixel_stride: 2,
            };
            return [y, chroma(luma), chroma(luma + 2)];
        }
        let luma = self.stride * self.slice_height;
        let y = PlaneInfo {
            offset: 0,
            row_stride: self.stride,
            pixel_stride: 1,
        };
        if self.planar {
            let cs = self.stride.div_ceil(2);
            let plane = cs * self.slice_height.div_ceil(2);
            let chroma = |offset| PlaneInfo {
                offset,
                row_stride: cs,
                pixel_stride: 1,
            };
            [y, chroma(luma), chroma(luma + plane)]
        } else {
            let chroma = |offset| PlaneInfo {
                offset,
                row_stride: self.stride,
                pixel_stride: 2,
            };
            [y, chroma(luma), chroma(luma + 1)]
        }
    }

    /// The visible picture's size (even: whole chroma samples).
    pub(super) fn size(&self) -> PhysicalSize {
        PhysicalSize::new((self.width & !1) as u32, (self.height & !1) as u32)
    }

    /// The visible picture in `data` (one output buffer) as an image, its
    /// planes copied once ([`from_420`]: I420 from planar output, NV12 from
    /// semi-planar, P010 from 16-bit samples).
    pub(super) fn picture(
        &self,
        data: &[u8],
        color: impl Into<YuvColor>,
    ) -> Option<Arc<ExternalImage>> {
        let [y, u, v] = self.planes();
        let (l, t) = (self.left, self.top);
        let at = |p: PlaneInfo, x: usize, row: usize| {
            let start = row
                .checked_mul(p.row_stride)?
                .checked_add(x.checked_mul(p.pixel_stride)?)?
                .checked_add(p.offset)?;
            data.get(start..)
        };
        let chroma = |p: PlaneInfo| {
            Some(Chroma {
                data: at(p, l / 2, t / 2)?,
                row_stride: p.row_stride,
                pixel_stride: p.pixel_stride,
            })
        };
        from_420(
            self.deep,
            self.size(),
            (at(y, l, t)?, y.row_stride),
            chroma(u)?,
            chroma(v)?,
            color,
        )
    }
}

/// The Y, Cb and Cr planes a `MediaImage2` (or the older `MediaImage`,
/// four bytes shorter: no allocated bit depth) describes, and whether its
/// samples are 16 bits: how a decoder lays out flexible YUV in its buffers,
/// given as its output format's `image-data`. Only YUV with its chroma at
/// half its resolution both ways: 8-bit, its luma a byte a sample; or 10
/// bits in 16 (a `MediaImage2`'s), its luma two bytes a sample and its Cb
/// and Cr interleaved, Cr two bytes after Cb (P010, its bits at the top; a
/// planar one's are at the bottom). `None` for anything else.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
fn media_image(b: &[u8]) -> Option<([PlaneInfo; 3], bool)> {
    // mType, mNumPlanes, mWidth, mHeight, mBitDepth (and
    // mBitDepthAllocated), then four planes of mOffset, mColInc, mRowInc,
    // mHorizSubsampling and mVertSubsampling: 32-bit words.
    const V2: usize = 104;
    const V1: usize = 100;
    let word = |i: usize| {
        b.get(i * 4..i * 4 + 4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
    };
    let header = match b.len() {
        V2.. => 6,
        V1.. => 5,
        _ => return None,
    };
    const YUV: u32 = 1;
    if word(0)? != YUV || word(1)? != 3 {
        return None;
    }
    let allocated = if header == 6 { word(5)? } else { 8 };
    let deep = match (word(4)?, allocated) {
        (8, 8) => false,
        (10, 16) => true,
        _ => return None,
    };
    let plane = |i: usize, sub: u32| {
        let at = header + i * 5;
        let (offset, col, row) = (word(at)?, word(at + 1)? as i32, word(at + 2)? as i32);
        (col > 0 && row > 0 && word(at + 3)? == sub && word(at + 4)? == sub).then_some(PlaneInfo {
            offset: offset as usize,
            row_stride: row as usize,
            pixel_stride: col as usize,
        })
    };
    let n = if deep { 2 } else { 1 };
    let y = plane(0, 1).filter(|y| y.pixel_stride == n)?;
    let (u, v) = (plane(1, 2)?, plane(2, 2)?);
    if deep && (u.pixel_stride != 4 || v.pixel_stride != 4 || v.offset != u.offset + 2) {
        return None;
    }
    Some(([y, u, v], deep))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planar_and_semi_planar_chroma_interleave() {
        // 4×2 luma: a 2×1 chroma, planar.
        let (u, v) = ([10, 11], [20, 21]);
        let out = interleave(
            Chroma {
                data: &u,
                row_stride: 2,
                pixel_stride: 1,
            },
            Chroma {
                data: &v,
                row_stride: 2,
                pixel_stride: 1,
            },
            (4, 2),
            1,
        )
        .unwrap();
        assert_eq!(out, [10, 20, 11, 21]);
        // NV21 (V first), as a camera or codec may lay it out.
        let vu = [20u8, 10, 21, 11];
        let out = interleave(
            Chroma {
                data: &vu[1..],
                row_stride: 4,
                pixel_stride: 2,
            },
            Chroma {
                data: &vu,
                row_stride: 4,
                pixel_stride: 2,
            },
            (4, 2),
            1,
        )
        .unwrap();
        assert_eq!(out, [10, 20, 11, 21]);
        assert!(
            interleave(
                Chroma {
                    data: &u[..1],
                    row_stride: 2,
                    pixel_stride: 1
                },
                Chroma {
                    data: &v,
                    row_stride: 2,
                    pixel_stride: 1
                },
                (4, 2),
                1
            )
            .is_none()
        );
        // 16-bit samples, planar: gathered into pairs of samples.
        let (u16s, v16s) = ([1, 0, 2, 0], [3, 0, 4, 0]);
        let chroma = |data| Chroma {
            data,
            row_stride: 4,
            pixel_stride: 2,
        };
        let out = interleave(chroma(&u16s), chroma(&v16s), (4, 2), 2).unwrap();
        assert_eq!(out, [1, 0, 3, 0, 2, 0, 4, 0]);
    }

    #[test]
    fn nv12_becomes_a_yuv_picture() {
        // 2×2 of mid gray: Y 126, chroma neutral.
        let img = image(
            YuvFormat::Nv12,
            PhysicalSize::new(2, 2),
            (&[126; 4], 2),
            (&[128, 128], 2),
            YuvColorSpace::Bt601Limited,
        )
        .unwrap();
        let yuv = img.yuv_image().expect("a YUV picture");
        assert_eq!(yuv.format(), YuvFormat::Nv12);
        assert_eq!(yuv.yuv_color_space(), YuvColorSpace::Bt601Limited);
        assert_eq!(img.yuv_color_space(), YuvColorSpace::Bt601Limited);
        // The software renderer's pixels: the picture converted.
        let px = img.pixmap().unwrap();
        let p = px.pixel(1, 1).unwrap();
        assert!(
            p[0].abs_diff(128) <= 2 && p[0] == p[1] && p[1] == p[2],
            "{p:?}"
        );
        assert_eq!(default_color(1080), YuvColorSpace::Bt709Limited);
        assert_eq!(default_color(480), YuvColorSpace::Bt601Limited);
    }

    /// A lent picture's padded rows are copied packed, and convert as the
    /// CPU converted NV12 before (within a step of rounding); one shorter
    /// than its size is no image.
    #[test]
    fn padded_nv12_is_copied_packed_and_converts_as_before() {
        let size = PhysicalSize::new(3, 3);
        // Rows of 3 luma samples padded to 5; chroma 2×2 pairs padded to 6.
        let y: Vec<u8> = [
            [16, 126, 235, 9, 9],
            [81, 63, 200, 9, 9],
            [40, 90, 140, 9, 9],
        ]
        .concat();
        let uv: Vec<u8> = [[90, 240, 128, 128, 7, 7], [102, 240, 30, 200, 7, 7]].concat();
        for color in [YuvColorSpace::Bt601Limited, YuvColorSpace::Bt709Limited] {
            let img = image(YuvFormat::Nv12, size, (&y, 5), (&uv, 6), color).unwrap();
            let yuv = img.yuv_image().unwrap();
            assert_eq!((yuv.stride(0), yuv.stride(1)), (3, 4), "packed");
            let before = crate::platform::external::to_rgba(
                crate::render::ExternalFormat::Nv12,
                size,
                &[(&y, 5), (&uv, 6)],
                color,
            )
            .unwrap();
            let now = img.pixmap().unwrap();
            for (a, b) in now.as_bytes().iter().zip(before.as_bytes()) {
                assert!(a.abs_diff(*b) <= 1, "{color:?}: {a} vs {b}");
            }
        }
        let color = YuvColorSpace::Bt601Limited;
        let nv12 = |y: &[u8], ys| image(YuvFormat::Nv12, size, (y, ys), (&uv, 6), color);
        assert!(nv12(&y[..12], 5).is_none());
        assert!(nv12(&y, 2).is_none());
    }

    /// A lent P010 picture (Media Foundation's, its rows padded) is copied
    /// with its rows packed, its samples as they are: a P010 picture that
    /// converts as the CPU converts the buffer, at its 10 bits.
    #[test]
    fn padded_p010_is_copied_packed_at_ten_bits() {
        let size = PhysicalSize::new(3, 2);
        let le = |codes: &[u16]| -> Vec<u8> {
            codes.iter().flat_map(|c| (c << 6).to_le_bytes()).collect()
        };
        // Rows of 3 samples (6 bytes) padded to 10; one chroma row of 2
        // pairs (8 bytes) padded to 10. Codes a step apart.
        let y = [
            le(&[64, 65, 940]),
            vec![0xAA; 4],
            le(&[502, 503, 504]),
            vec![0xAA; 4],
        ]
        .concat();
        let uv = [le(&[512, 513, 300, 700]), vec![0xAA; 2]].concat();
        let color = YuvColor {
            space: YuvColorSpace::Bt2020Limited,
            transfer: YuvTransfer::Pq,
            primaries: YuvPrimaries::Bt2020,
            peak: 600,
        };
        let img = image(YuvFormat::P010, size, (&y, 10), (&uv, 10), color).unwrap();
        let yuv = img.yuv_image().unwrap();
        assert_eq!(yuv.format(), YuvFormat::P010);
        assert_eq!((yuv.stride(0), yuv.stride(1)), (6, 8), "packed");
        assert_eq!(img.yuv_color(), color);
        let (luma, chroma) = yuv.update(|p| (p[0].data.to_vec(), p[1].data.to_vec()));
        assert_eq!(luma, [&y[..6], &y[10..16]].concat());
        assert_eq!(chroma, &uv[..8]);
        let cpu = crate::platform::external::to_rgba(
            crate::render::ExternalFormat::P010,
            size,
            &[(&y, 10), (&uv, 10)],
            color,
        )
        .unwrap();
        assert_eq!(img.pixmap().unwrap().as_bytes(), cpu.as_bytes());
        // A planar layout, or a luma plane a sample short, is no picture.
        assert!(image(YuvFormat::I010, size, (&y, 10), (&uv, 10), color).is_none());
        assert!(image(YuvFormat::P010, size, (&y[..14], 10), (&uv, 10), color).is_none());
    }

    /// Planes handed over whole are the picture's, not copies; ones too
    /// short for the size are refused.
    #[test]
    fn owned_planes_are_taken_without_a_copy() {
        let size = PhysicalSize::new(4, 2);
        let (y, uv) = (vec![235u8; 8], vec![128u8; 4]);
        let at = (y.as_ptr(), uv.as_ptr());
        let img = from_planes(
            YuvFormat::Nv12,
            size,
            vec![(y, 4), (uv, 4)],
            YuvColorSpace::Bt709Limited,
        )
        .unwrap();
        let read = img.yuv_image().unwrap().read();
        assert_eq!((read.packed8(0).as_ptr(), read.packed8(1).as_ptr()), at);
        drop(read);
        assert_eq!(
            img.pixmap().unwrap().pixel(3, 1),
            Some([255, 255, 255, 255])
        );
        let p010 = from_planes(
            YuvFormat::P010,
            size,
            vec![(vec![0; 15], 8), (vec![0; 8], 8)],
            YuvColorSpace::Bt709Limited,
        );
        assert!(p010.is_none(), "a luma plane a byte short");
        assert!(!fits(YuvFormat::I420, size, &[(&[0; 8], 4), (&[0; 2], 2)]));
        assert!(fits(
            YuvFormat::I420,
            size,
            &[(&[0; 8], 4), (&[0; 2], 2), (&[0; 2], 2)]
        ));
        assert!(!fits(YuvFormat::I420, PhysicalSize::new(0, 2), &[]));
    }

    /// The streams' color signals: H.273's code points as the renderers
    /// take them, a container's (a stream that says nothing by its height,
    /// as before), and an Android decoder's output format's keys.
    #[test]
    fn signals_say_the_transfer_and_primaries() {
        use YuvColorSpace::*;
        use YuvPrimaries::*;
        use YuvTransfer::*;
        use oxideav_core::ColorSignal;
        assert_eq!(transfer_and_primaries(16, 9), (Pq, Bt2020));
        assert_eq!(
            transfer_and_primaries(18, 2),
            (Hlg, Bt2020),
            "HDR: BT.2020's"
        );
        assert_eq!(transfer_and_primaries(16, 6), (Pq, Bt709));
        assert_eq!(transfer_and_primaries(14, 9), (Sdr, Bt2020));
        assert_eq!(transfer_and_primaries(1, 2), (Sdr, Bt709), "SDR: as before");
        let color = |space, transfer, primaries| YuvColor {
            space,
            transfer,
            primaries,
            peak: 0,
        };
        let hdr10 = ColorSignal::from_code_points(9, 16, 9, false);
        assert_eq!(
            signaled_color(hdr10, 2160),
            color(Bt2020Limited, Pq, Bt2020)
        );
        for h in [480, 1080] {
            let none = signaled_color(ColorSignal::default(), h);
            assert_eq!(none, default_color(h).into(), "{h} lines");
        }
        let full = ColorSignal::from_code_points(1, 1, 1, true);
        assert_eq!(signaled_color(full, 720), color(Bt709Full, Sdr, Bt709));

        fn keys<'a>(list: &'a [(&CStr, i32)]) -> impl Fn(&CStr) -> Option<i32> + Copy + 'a {
            move |k| list.iter().find(|(n, _)| *n == k).map(|(_, v)| *v)
        }
        let sdr = YuvColor::from(Bt709Limited);
        assert_eq!(media_format_color(keys(&[]), sdr), sdr, "nothing said");
        let hlg = [
            (c"color-standard", 6),
            (c"color-range", 2),
            (c"color-transfer", 7),
        ];
        assert_eq!(
            media_format_color(keys(&hlg), sdr),
            color(Bt2020Limited, Hlg, Bt2020)
        );
        let pq = [(c"color-standard", 6), (c"color-transfer", 6)];
        assert_eq!(
            media_format_color(keys(&pq), sdr),
            color(Bt2020Limited, Pq, Bt2020)
        );
        let sd = [
            (c"color-standard", 4),
            (c"color-range", 1),
            (c"color-transfer", 3),
        ];
        assert_eq!(media_format_color(keys(&sd), sdr), Bt601Full.into());
        // A range alone keeps the matrix it had.
        let full = [(c"color-range", 1)];
        assert_eq!(media_format_color(keys(&full), sdr), Bt709Full.into());
    }

    #[test]
    fn a_buffer_layout_follows_the_output_format() {
        let mut l = Layout::new(160, 120);
        let keys = [
            (c"width", 160),
            (c"height", 128),
            (c"stride", 176),
            (c"slice-height", 128),
            (c"color-format", COLOR_FORMAT_PLANAR),
            (c"crop-left", 0),
            (c"crop-top", 0),
            (c"crop-right", 159),
            (c"crop-bottom", 119),
        ];
        l.read(|k| keys.iter().find(|(n, _)| *n == k).map(|(_, v)| *v), &[]);
        assert_eq!(
            l,
            Layout {
                stride: 176,
                slice_height: 128,
                planar: true,
                left: 0,
                top: 0,
                width: 160,
                height: 120,
                deep: false,
                image: None,
            }
        );
        let plane = |offset, row_stride, pixel_stride| PlaneInfo {
            offset,
            row_stride,
            pixel_stride,
        };
        // The Cb plane after the luma's 128 rows of 176, the Cr one after
        // its 64 rows of 88.
        assert_eq!(
            l.planes(),
            [
                plane(0, 176, 1),
                plane(176 * 128, 88, 1),
                plane(176 * 128 + 88 * 64, 88, 1)
            ]
        );
        l.planar = false;
        assert_eq!(
            l.planes()[1..],
            [plane(176 * 128, 176, 2), plane(176 * 128 + 1, 176, 2)]
        );
    }

    /// The planes of `image` (a YUV picture in memory), packed.
    fn planes_of(image: &ExternalImage) -> (YuvFormat, Vec<Vec<u8>>) {
        let yuv = image.yuv_image().expect("a YUV picture");
        let read = yuv.read();
        let planes = (0..yuv.format().planes())
            .map(|i| read.packed8(i).into_owned())
            .collect();
        (yuv.format(), planes)
    }

    /// A planar buffer's picture is I420, each plane copied once from the
    /// buffer (its crop's rows, packed); a semi-planar one's is NV12, its
    /// pairs' rows copied as they are.
    #[test]
    fn planar_buffers_give_i420_and_semi_planar_ones_nv12() {
        // 4×2 shown of a 6×4 buffer (stride 6, slice height 4), from (2, 2).
        let mut l = Layout::new(6, 4);
        l.planar = true;
        (l.left, l.top, l.width, l.height) = (2, 2, 4, 2);
        // Luma 0..24; Cb rows [100 101 102] [103 104 105]; Cr likewise 200..
        let data: Vec<u8> = (0..24).chain(100..106).chain(200..206).collect();
        let img = l.picture(&data, YuvColorSpace::Bt709Limited).unwrap();
        assert_eq!(img.size(), PhysicalSize::new(4, 2));
        let (format, planes) = planes_of(&img);
        assert_eq!(format, YuvFormat::I420);
        assert_eq!(planes[0], [14, 15, 16, 17, 20, 21, 22, 23]);
        assert_eq!(
            (&planes[1][..], &planes[2][..]),
            (&[104, 105][..], &[204, 205][..])
        );
        // Semi-planar, the whole 4×2 buffer: Cb, Cr pairs after the luma.
        let semi = Layout::new(4, 2);
        let data: Vec<u8> = (0..8).chain([10, 20, 11, 21]).collect();
        let (format, planes) =
            planes_of(&semi.picture(&data, YuvColorSpace::Bt601Limited).unwrap());
        assert_eq!(format, YuvFormat::Nv12);
        assert_eq!((&planes[0][..], &planes[1][..]), (&data[..8], &data[8..]));
        // A buffer too short for its layout: no picture.
        assert!(
            semi.picture(&data[..11], YuvColorSpace::Bt601Limited)
                .is_none()
        );
    }

    /// An image's planes as an Android image lends them: Cb and Cr
    /// interleaved, each plane's bytes ending at its own last sample (the
    /// last Cr past the Cb plane's end), or NV21's order, or planar.
    #[test]
    fn lent_planes_are_copied_once_into_nv12_or_i420() {
        let size = PhysicalSize::new(4, 4);
        let y: Vec<u8> = (0..16).collect();
        // Rows of 6 bytes: Cb Cr Cb Cr, then 2 of padding.
        let uv = [10, 20, 11, 21, 0, 0, 12, 22, 13, 23];
        fn chroma(data: &[u8], row_stride: usize, pixel_stride: usize) -> Chroma<'_> {
            Chroma {
                data,
                row_stride,
                pixel_stride,
            }
        }
        let (cb, cr) = (chroma(&uv[..9], 6, 2), chroma(&uv[1..], 6, 2));
        let img = from_420(false, size, (&y, 4), cb, cr, YuvColorSpace::Bt601Full).unwrap();
        let (format, planes) = planes_of(&img);
        assert_eq!(format, YuvFormat::Nv12);
        assert_eq!(planes[0], y);
        assert_eq!(planes[1], [10, 20, 11, 21, 12, 22, 13, 23]);
        // NV21: Cr first, gathered into Cb, Cr pairs.
        let (cr, cb) = (chroma(&uv[..9], 6, 2), chroma(&uv[1..], 6, 2));
        let (_, planes) =
            planes_of(&from_420(false, size, (&y, 4), cb, cr, YuvColorSpace::Bt601Full).unwrap());
        assert_eq!(planes[1], [20, 10, 21, 11, 22, 12, 23, 13]);
        // Planar, rows 3 apart.
        let (u, v) = ([1, 2, 0, 3, 4], [5, 6, 0, 7, 8]);
        let img = from_420(
            false,
            size,
            (&y, 4),
            chroma(&u, 3, 1),
            chroma(&v, 3, 1),
            YuvColorSpace::Bt601Full,
        );
        let (format, planes) = planes_of(&img.unwrap());
        assert_eq!(format, YuvFormat::I420);
        assert_eq!(
            (&planes[1][..], &planes[2][..]),
            (&[1, 2, 3, 4][..], &[5, 6, 7, 8][..])
        );
        // A luma plane a byte short.
        assert!(
            from_420(
                false,
                size,
                (&y[..15], 4),
                chroma(&u, 3, 1),
                chroma(&v, 3, 1),
                YuvColorSpace::Bt601Full
            )
            .is_none()
        );
    }

    /// A `MediaImage2` (as `image-data`) of `planes` (offset, column and
    /// row increments) and `subsampling` each, YUV of `depth` bits in
    /// `allocated`.
    fn media_image2(
        planes: [(u32, u32, u32); 3],
        subsampling: [u32; 3],
        (depth, allocated): (u32, u32),
    ) -> Vec<u8> {
        let mut words = vec![1, 3, 6, 4, depth, allocated];
        for ((offset, col, row), sub) in planes.into_iter().zip(subsampling) {
            words.extend([offset, col, row, sub, sub]);
        }
        words.extend([0; 5]);
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    /// A flexible buffer's planes are where its output format's
    /// `image-data` says: planar there, a picture in I420, whatever its
    /// color format says.
    #[test]
    fn a_flexible_buffer_is_laid_out_as_its_image_data_says() {
        let planar = media_image2([(0, 1, 8), (32, 1, 4), (40, 1, 4)], [1, 2, 2], (8, 8));
        assert_eq!(planar.len(), 104);
        let mut l = Layout::new(6, 4);
        let keys = [
            (c"width", 6),
            (c"height", 4),
            (c"color-format", 0x7F42_0888),
        ];
        l.read(
            |k| keys.iter().find(|(n, _)| *n == k).map(|(_, v)| *v),
            &planar,
        );
        let plane = |offset, row_stride, pixel_stride| PlaneInfo {
            offset,
            row_stride,
            pixel_stride,
        };
        assert_eq!(
            l.planes(),
            [plane(0, 8, 1), plane(32, 4, 1), plane(40, 4, 1)]
        );
        let data: Vec<u8> = (0..32).chain(100..108).chain(200..208).collect();
        let (format, planes) = planes_of(&l.picture(&data, YuvColorSpace::Bt601Limited).unwrap());
        assert_eq!(format, YuvFormat::I420);
        assert_eq!(
            planes[0],
            [
                0, 1, 2, 3, 4, 5, 8, 9, 10, 11, 12, 13, 16, 17, 18, 19, 20, 21, 24, 25, 26, 27, 28,
                29
            ]
        );
        assert_eq!(planes[1], [100, 101, 102, 104, 105, 106]);
        // The older MediaImage (no allocated depth word) says as much.
        let mut v1 = planar.clone();
        v1.drain(20..24);
        assert_eq!(media_image(&v1[..100]), Some((l.planes(), false)));
        // 10 bits in 10, 10 bits in 16 planar (their bits at the bottom),
        // chroma not subsampled, or nothing: the keys' layout.
        for bad in [
            media_image2([(0, 2, 16), (64, 2, 8), (80, 2, 8)], [1, 2, 2], (10, 10)),
            media_image2([(0, 2, 16), (64, 2, 8), (80, 2, 8)], [1, 2, 2], (10, 16)),
            media_image2([(0, 1, 8), (32, 1, 8), (64, 1, 8)], [1, 1, 1], (8, 8)),
            Vec::new(),
        ] {
            l.read(
                |k| keys.iter().find(|(n, _)| *n == k).map(|(_, v)| *v),
                &bad,
            );
            assert_eq!(l.image, None);
            assert_eq!(l.planes()[1], plane(24, 6, 2));
        }
    }

    /// The planes of `image` (a YUV picture in memory) as it holds them:
    /// a 10-bit one's 16-bit samples as they are.
    fn raw_planes(image: &ExternalImage) -> (YuvFormat, Vec<Vec<u8>>) {
        let yuv = image.yuv_image().expect("a YUV picture");
        let planes = yuv.update(|p| p.iter().map(|p| p.data.to_vec()).collect());
        (yuv.format(), planes)
    }

    /// Little-endian 16-bit samples of 10-bit `codes`, at the top.
    fn p010(codes: &[u16]) -> Vec<u8> {
        codes.iter().flat_map(|c| (c << 6).to_le_bytes()).collect()
    }

    /// A buffer of P010 (`COLOR_FormatYUVP010`, a 10-bit stream's decoder
    /// asked for it) is laid out as its keys say, its stride in bytes (or
    /// in samples, where it's less than a row's bytes), or as its
    /// `MediaImage2` of 10 bits in 16 says; its visible part is copied once
    /// into a P010 picture, samples as they are.
    #[test]
    fn a_p010_buffer_is_copied_into_a_p010_picture() {
        // 4×2 shown from (2, 0) of a 6×2 buffer: luma codes 0..12, one row
        // of chroma pairs (500, 600), (510, 610), (520, 620).
        let luma = p010(&(0..12).map(|c| 64 + c).collect::<Vec<_>>());
        let chroma = p010(&[500, 600, 510, 610, 520, 620]);
        let data = [luma.clone(), chroma.clone()].concat();
        let keys = |stride, left| {
            [
                (c"width", 6),
                (c"height", 2),
                (c"stride", stride),
                (c"slice-height", 2),
                (c"color-format", COLOR_FORMAT_YUVP010),
                (c"crop-left", left),
                (c"crop-top", 0),
                (c"crop-right", 5),
                (c"crop-bottom", 1),
            ]
        };
        let plane = |offset, row_stride, pixel_stride| PlaneInfo {
            offset,
            row_stride,
            pixel_stride,
        };
        for stride in [12, 6] {
            let mut l = Layout::new(6, 2);
            let k = keys(stride, 2);
            l.read(|n| k.iter().find(|(m, _)| *m == n).map(|(_, v)| *v), &[]);
            assert!(l.deep, "stride {stride}");
            assert_eq!(
                l.planes(),
                [plane(0, 12, 2), plane(24, 12, 4), plane(26, 12, 4)],
                "stride {stride}"
            );
            let img = l.picture(&data, YuvColorSpace::Bt2020Limited).unwrap();
            assert_eq!(img.size(), PhysicalSize::new(4, 2));
            let (format, planes) = raw_planes(&img);
            assert_eq!(format, YuvFormat::P010);
            assert_eq!(planes[0], [&luma[4..12], &luma[16..24]].concat());
            assert_eq!(planes[1], chroma[4..]);
        }
        // A crop narrower than half the buffer (2 of 6): its stride in
        // samples is still taken as the buffer's.
        let mut l = Layout::new(6, 2);
        let k = keys(6, 4);
        l.read(|n| k.iter().find(|(m, _)| *m == n).map(|(_, v)| *v), &[]);
        assert_eq!(l.planes()[0], plane(0, 12, 2));
        let (_, planes) = raw_planes(&l.picture(&data, YuvColorSpace::Bt709Limited).unwrap());
        assert_eq!(planes[0], [&luma[8..12], &luma[20..24]].concat());
        assert_eq!(planes[1], chroma[8..]);
        // The same as a MediaImage2: 10 bits in 16, Cb and Cr interleaved.
        let image_data = media_image2([(0, 2, 12), (24, 4, 12), (26, 4, 12)], [1, 2, 2], (10, 16));
        let mut l = Layout::new(6, 2);
        let flexible = [
            (c"width", 6),
            (c"height", 2),
            (c"color-format", 0x7F42_0888),
        ];
        l.read(
            |n| flexible.iter().find(|(m, _)| *m == n).map(|(_, v)| *v),
            &image_data,
        );
        assert!(l.deep);
        assert_eq!(media_image(&image_data), Some((l.planes(), true)));
        let (format, planes) = raw_planes(&l.picture(&data, YuvColorSpace::Bt709Limited).unwrap());
        assert_eq!(format, YuvFormat::P010);
        assert_eq!((&planes[0][..], &planes[1][..]), (&luma[..], &chroma[..]));
        // A buffer a sample short: no picture.
        assert!(
            l.picture(&data[..34], YuvColorSpace::Bt709Limited)
                .is_none()
        );
    }

    /// 16-bit planes as an Android image lends them (a P010 reader's, or a
    /// flexible one the decoder rendered P010 into): its luma two bytes a
    /// sample, Cb and Cr interleaved four bytes a pair (the last Cr past
    /// the Cb plane's end), or Cr first, or planar: copied once into P010,
    /// its pairs as they are or gathered.
    #[test]
    fn lent_sixteen_bit_planes_are_copied_once_into_p010() {
        let size = PhysicalSize::new(4, 2);
        // Rows of 4 samples (8 bytes) padded to 10.
        let y = [p010(&[64, 65, 66, 67]), vec![9; 2], p010(&[68, 69, 70, 71])].concat();
        let pairs = p010(&[500, 600, 501, 601]);
        let chroma = |data, row_stride, pixel_stride| Chroma {
            data,
            row_stride,
            pixel_stride,
        };
        // P010: Cr two bytes after Cb, the Cb plane ending at its last Cb.
        let (cb, cr) = (chroma(&pairs[..6], 10, 4), chroma(&pairs[2..], 10, 4));
        let img = from_420(true, size, (&y, 10), cb, cr, YuvColorSpace::Bt709Limited).unwrap();
        let (format, planes) = raw_planes(&img);
        assert_eq!(format, YuvFormat::P010);
        assert_eq!(planes[0], [&y[..8], &y[10..18]].concat());
        assert_eq!(planes[1], pairs);
        // Cr first: gathered into Cb, Cr pairs.
        let crcb = p010(&[600, 500, 601, 501]);
        let (cr, cb) = (chroma(&crcb[..6], 10, 4), chroma(&crcb[2..], 10, 4));
        let img = from_420(true, size, (&y, 10), cb, cr, YuvColorSpace::Bt709Limited);
        assert_eq!(raw_planes(&img.unwrap()).1[1], pairs);
        // Planar 16-bit chroma: gathered so too.
        let (u, v) = (p010(&[500, 501]), p010(&[600, 601]));
        let img = from_420(
            true,
            size,
            (&y, 10),
            chroma(&u, 4, 2),
            chroma(&v, 4, 2),
            YuvColorSpace::Bt709Limited,
        );
        assert_eq!(raw_planes(&img.unwrap()).1[1], pairs);
        // A luma plane a byte short.
        let (cb, cr) = (chroma(&pairs[..6], 10, 4), chroma(&pairs[2..], 10, 4));
        let short = from_420(
            true,
            size,
            (&y[..17], 10),
            cb,
            cr,
            YuvColorSpace::Bt709Limited,
        );
        assert!(short.is_none());
    }
}
