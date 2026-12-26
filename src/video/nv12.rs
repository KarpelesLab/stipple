//! Decoded 4:2:0 pictures in memory (a software decoder's planes, a
//! platform decoder's NV12 read back or locked) as images: YUV pictures
//! ([`YuvImage`]) the renderers convert as they draw them, the GPU ones in
//! their shaders, the software one once per frame; with the stream's
//! transfer and primaries, an HDR one tone mapped as it's drawn.

use crate::geometry::PhysicalSize;
use crate::platform::external::YuvColor;
use crate::render::external::{YuvColorSpace, YuvPrimaries, YuvTransfer};
use crate::render::{ExternalImage, YuvFormat, YuvImage};
use std::ffi::CStr;
use std::sync::Arc;

/// The color space a stream that doesn't say is taken to be in: BT.601 up
/// to 576 lines, BT.709 above, limited range (as nearly every video is).
#[cfg_attr(
    not(any(target_os = "windows", target_os = "android")),
    allow(dead_code)
)]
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
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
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
    let color = color.into();
    let image = YuvImage::from_planes(format, size, planes).ok()?;
    Some(Arc::new(ExternalImage::from_yuv(Arc::new(
        image
            .color_space(color.space)
            .transfer(color.transfer)
            .primaries(color.primaries),
    ))))
}

/// A `size` NV12 picture (its luma rows `ys` bytes apart in `y`, its
/// interleaved chroma rows `uvs` apart in `uv`: a buffer lent until this
/// returns) as an image of its planes, copied with their rows packed.
#[cfg_attr(
    not(any(target_os = "windows", target_os = "android", test)),
    allow(dead_code)
)]
pub(super) fn image(
    size: PhysicalSize,
    (y, ys): (&[u8], usize),
    (uv, uvs): (&[u8], usize),
    color: impl Into<YuvColor>,
) -> Option<Arc<ExternalImage>> {
    let format = YuvFormat::Nv12;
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
/// the two planes are interleaved).
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
#[derive(Clone, Copy)]
pub(super) struct Chroma<'a> {
    pub(super) data: &'a [u8],
    pub(super) row_stride: usize,
    pub(super) pixel_stride: usize,
}

/// The `u` and `v` planes of a `w`×`h` picture interleaved as NV12's
/// chroma plane (`w` rounded up to even bytes a row); `None` if a plane is
/// shorter than its strides say.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
pub(super) fn interleave(u: Chroma<'_>, v: Chroma<'_>, w: usize, h: usize) -> Option<Vec<u8>> {
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let mut out = vec![0u8; cw * 2 * ch];
    for row in 0..ch {
        for x in 0..cw {
            let at = |p: &Chroma<'_>| p.data.get(row * p.row_stride + x * p.pixel_stride).copied();
            out[row * cw * 2 + x * 2] = at(&u)?;
            out[row * cw * 2 + x * 2 + 1] = at(&v)?;
        }
    }
    Some(out)
}

/// `COLOR_FormatYUV420Planar`, `...SemiPlanar` (the others are taken as
/// semi-planar: flexible YUV in a buffer is NV12 on every decoder seen).
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
pub(super) const COLOR_FORMAT_PLANAR: i32 = 19;

/// NV12 planes: the luma and its stride, the chroma (borrowed, or gathered
/// from planar) and its.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
pub(super) type Nv12Planes<'a> = (&'a [u8], usize, std::borrow::Cow<'a, [u8]>, usize);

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
        }
    }

    /// The decoder's output format's: `get` reads its integer keys.
    pub(super) fn read(&mut self, get: impl Fn(&CStr) -> Option<i32>) {
        let pos = |k: &CStr| get(k).filter(|&v| v >= 0).map(|v| v as usize);
        let (w, h) = (pos(c"width"), pos(c"height"));
        if let (Some(w), Some(h)) = (w, h) {
            self.width = w;
            self.height = h;
            self.stride = w;
            self.slice_height = h;
        }
        if let Some(s) = pos(c"stride").filter(|&s| s >= self.width) {
            self.stride = s;
        }
        if let Some(s) = pos(c"slice-height").filter(|&s| s >= self.height) {
            self.slice_height = s;
        }
        if let Some(c) = get(c"color-format") {
            self.planar = c == COLOR_FORMAT_PLANAR;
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
    }

    /// The visible picture in `data` (one output buffer) as NV12 planes:
    /// the luma and its stride, the chroma and its.
    pub(super) fn nv12<'a>(&self, data: &'a [u8]) -> Option<Nv12Planes<'a>> {
        let (w, h) = (self.width & !1, self.height & !1);
        let luma_len = self.stride * self.slice_height;
        let y = data.get(self.top * self.stride + self.left..)?;
        let chroma = data.get(luma_len..)?;
        let (ct, cl) = (self.top / 2, self.left / 2);
        if self.planar {
            let cs = self.stride.div_ceil(2);
            let plane = cs * self.slice_height.div_ceil(2);
            let u = chroma.get(ct * cs + cl..)?;
            let v = chroma.get(plane + ct * cs + cl..)?;
            let plane = |data| Chroma {
                data,
                row_stride: cs,
                pixel_stride: 1,
            };
            let uv = interleave(plane(u), plane(v), w, h)?;
            Some((y, self.stride, uv.into(), w.div_ceil(2) * 2))
        } else {
            let uv = chroma.get(ct * self.stride + cl * 2..)?;
            Some((y, self.stride, uv.into(), self.stride))
        }
    }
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
            4,
            2,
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
            4,
            2,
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
                4,
                2
            )
            .is_none()
        );
    }

    #[test]
    fn nv12_becomes_a_yuv_picture() {
        // 2×2 of mid gray: Y 126, chroma neutral.
        let img = image(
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
            let img = image(size, (&y, 5), (&uv, 6), color).unwrap();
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
        assert!(image(size, (&y[..12], 5), (&uv, 6), YuvColorSpace::Bt601Limited).is_none());
        assert!(image(size, (&y, 2), (&uv, 6), YuvColorSpace::Bt601Limited).is_none());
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
        l.read(|k| keys.iter().find(|(n, _)| *n == k).map(|(_, v)| *v));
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
            }
        );
    }

    #[test]
    fn planar_and_semi_planar_buffers_give_nv12() {
        // 4×2, stride 4: luma 0..8, then the chroma.
        let mut semi = Layout::new(4, 2);
        let data: Vec<u8> = (0..8).chain([10, 20, 11, 21]).collect();
        let (y, ys, uv, uvs) = semi.nv12(&data).unwrap();
        assert_eq!(
            (&y[..8], ys, &uv[..4], uvs),
            (&data[..8], 4, &[10, 20, 11, 21][..], 4)
        );
        semi.planar = true;
        let data: Vec<u8> = (0..8).chain([10, 11, 20, 21]).collect();
        let (_, _, uv, uvs) = semi.nv12(&data).unwrap();
        assert_eq!((&uv[..], uvs), (&[10, 20, 11, 21][..], 4));
    }
}
