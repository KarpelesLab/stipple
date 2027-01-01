//! A camera frame as the app's callback sees it ([`Frame`]), its conversion
//! to an upright RGBA [`Pixmap`] for the preview, and the mapping between
//! frame and preview coordinates ([`PreviewMapping`]).

// Without a camera backend (Windows, fullrust) only the tests convert frames.
#![cfg_attr(
    not(any(
        target_os = "linux",
        target_os = "ios",
        target_os = "macos",
        target_os = "android",
        target_arch = "wasm32"
    )),
    allow(dead_code)
)]

use crate::geometry::{PhysicalSize, Point, Size};
use crate::render::Pixmap;
use crate::render::external::YuvColorSpace;
use std::time::Duration;

/// How a [`Frame`]'s pixels are laid out.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FrameFormat {
    /// YUV 4:2:0, with the range and matrix in [`Frame::color_space`]. `planes[0]` is luminance (Y), one
    /// byte per pixel; `planes[1]` and `planes[2]` are the blue (U, Cb) and
    /// red (V, Cr) differences at half the width and height. When the two
    /// are interleaved (NV12, as iOS and macOS deliver, and most Android
    /// devices), each has a [`pixel_stride`](Plane::pixel_stride) of 2 and
    /// they overlap in memory. iOS, macOS, Android and Linux.
    Yuv420,
    /// Packed RGBA, 8 bits a channel, in `planes[0]`. The web.
    Rgba,
}

/// One plane of a [`Frame`]: rows of `row_stride` bytes, a pixel every
/// `pixel_stride` bytes along a row.
#[non_exhaustive]
#[derive(Clone, Copy, Debug)]
pub struct Plane<'a> {
    /// The plane's bytes, from its first pixel (borrowed from the camera's
    /// buffer: copy what must outlive the callback).
    pub data: &'a [u8],
    /// Bytes from one row to the next (at least the row's width in bytes).
    pub row_stride: usize,
    /// Bytes from one pixel to the next along a row: 1 for Y, 2 for
    /// interleaved chroma, 4 for RGBA.
    pub pixel_stride: usize,
}

impl<'a> Plane<'a> {
    pub(crate) fn new(data: &'a [u8], row_stride: usize, pixel_stride: usize) -> Self {
        Self {
            data,
            row_stride,
            pixel_stride,
        }
    }

    /// The byte at pixel (`x`, `y`), if inside the data.
    #[inline]
    pub fn at(&self, x: usize, y: usize) -> Option<u8> {
        let row = y.checked_mul(self.row_stride)?;
        self.data
            .get(row.checked_add(x.checked_mul(self.pixel_stride)?)?)
            .copied()
    }
}

/// A frame from the camera, handed to [`Camera::on_frame`](super::Camera::on_frame)'s
/// callback on the capture thread. Its planes borrow the camera's own buffer
/// (no copy is made); the buffer goes back to the camera when the callback
/// returns.
///
/// The pixels are as the sensor delivered them: turn them by
/// [`rotation`](Self::rotation) to see them upright on the screen as it is
/// now. A barcode decoder can ignore the rotation; an overlay drawn over the
/// preview maps the frame's coordinates with
/// [`Camera::preview_mapping`](super::Camera::preview_mapping).
#[non_exhaustive]
#[derive(Clone, Copy, Debug)]
pub struct Frame<'a> {
    /// Width and height in pixels, before rotation.
    pub size: PhysicalSize,
    /// How the planes are laid out.
    pub format: FrameFormat,
    /// Matrix and range of the YUV samples. Ignored for RGBA.
    pub color_space: YuvColorSpace,
    /// The planes: Y, U and V for [`Yuv420`](FrameFormat::Yuv420), one for
    /// [`Rgba`](FrameFormat::Rgba).
    pub planes: &'a [Plane<'a>],
    /// When it was captured, on the camera's clock (only differences between
    /// frames mean anything).
    pub timestamp: Duration,
    /// Degrees (0, 90, 180 or 270) to turn the frame clockwise to see it
    /// upright on the screen as it's turned now.
    pub rotation: u32,
    /// Whether the preview shows it mirrored (after the rotation), as for a
    /// camera facing the user.
    pub mirrored: bool,
}

impl<'a> Frame<'a> {
    /// An upright, unmirrored YUV frame of `planes`: a YUV buffer read on
    /// the CPU (an `AHardwareBuffer`'s planes, locked).
    #[cfg_attr(not(any(target_os = "android", target_os = "linux")), allow(dead_code))]
    pub(crate) fn yuv(size: PhysicalSize, planes: &'a [Plane<'a>]) -> Self {
        Frame {
            size,
            format: FrameFormat::Yuv420,
            color_space: Default::default(),
            planes,
            timestamp: Duration::ZERO,
            rotation: 0,
            mirrored: false,
        }
    }
}

impl Frame<'_> {
    /// The luminance plane (Y) of a YUV frame: what a barcode decoder reads.
    /// `None` for RGBA frames.
    pub fn luma(&self) -> Option<Plane<'_>> {
        match self.format {
            FrameFormat::Yuv420 => self.planes.first().copied(),
            _ => None,
        }
    }

    /// The frame's size once turned upright.
    pub fn upright_size(&self) -> PhysicalSize {
        upright(self.size, self.rotation)
    }

    /// The frame as an RGBA pixmap, turned upright and mirrored as the
    /// preview shows it, at full size. A copy and a conversion: for a
    /// snapshot, not for every frame.
    pub fn to_pixmap(&self) -> Pixmap {
        let size = self.upright_size();
        self.convert(size)
    }

    /// The frame converted to a pixmap of `out` pixels (upright), sampling
    /// the nearest source pixel.
    pub(crate) fn convert(&self, out: PhysicalSize) -> Pixmap {
        let (ow, oh) = (out.width.max(1) as usize, out.height.max(1) as usize);
        let (w, h) = (self.size.width as usize, self.size.height as usize);
        let up = self.upright_size();
        let (uw, uh) = (up.width as usize, up.height as usize);
        let mut data = vec![0u8; ow * oh * 4];
        if w == 0 || h == 0 || uw == 0 || uh == 0 {
            return Pixmap::from_rgba8(PhysicalSize::new(ow as u32, oh as u32), data);
        }
        // Rotation exchanges the two strides and reverses one or both
        // axes. Compute offsets once per output column and row. The inner
        // loop then works the same way for every orientation, including
        // interleaved chroma with different strides from the luma.
        let sideways = matches!(self.rotation, 90 | 270);
        let reverse_x = self.mirrored ^ matches!(self.rotation, 90 | 180);
        let reverse_y = matches!(self.rotation, 180 | 270);
        let coordinate = |i: usize, n: usize, m: usize, reverse: bool| {
            let pos = (i as u64 * n as u64 / m as u64) as usize;
            if reverse { n - 1 - pos } else { pos }
        };
        let columns = (0..ow).map(|x| coordinate(x, uw, ow, reverse_x));
        let rows = (0..oh).map(|y| coordinate(y, uh, oh, reverse_y));
        let empty = Plane::new(&[], 0, 1);
        let p0 = self.planes.first().copied().unwrap_or(empty);
        let strides = |p: Plane<'_>| {
            if sideways {
                (p.row_stride, p.pixel_stride)
            } else {
                (p.pixel_stride, p.row_stride)
            }
        };
        let (dx, dy) = strides(p0);
        match self.format {
            FrameFormat::Rgba => {
                let cols: Vec<_> = columns.map(|x| x.saturating_mul(dx)).collect();
                for (row, y) in data.chunks_exact_mut(ow * 4).zip(rows) {
                    let src = p0.data.get(y.saturating_mul(dy)..).unwrap_or_default();
                    if dx == 4 && !reverse_x && ow == uw && src.len() >= row.len() {
                        row.copy_from_slice(&src[..row.len()]);
                        for px in row.as_chunks_mut::<4>().0 {
                            px[3] = 255;
                        }
                        continue;
                    }
                    for (px, &x) in row.as_chunks_mut::<4>().0.iter_mut().zip(&cols) {
                        if let Some(s) = src.get(x..).and_then(|s| s.first_chunk::<4>()) {
                            *px = *s;
                            px[3] = 255;
                        }
                    }
                }
            }
            FrameFormat::Yuv420 => {
                let matrix = Conversion::new(self.color_space);
                let pu = self.planes.get(1).copied().unwrap_or(empty);
                let pv = self.planes.get(2).copied().unwrap_or(empty);
                let (ux, uy) = strides(pu);
                let (vx, vy) = strides(pv);
                let cols: Vec<_> = columns
                    .map(|x| {
                        (
                            x.saturating_mul(dx),
                            (x / 2).saturating_mul(ux),
                            (x / 2).saturating_mul(vx),
                        )
                    })
                    .collect();
                for (row, y) in data.chunks_exact_mut(ow * 4).zip(rows) {
                    let luma = p0.data.get(y.saturating_mul(dy)..).unwrap_or_default();
                    let u = pu
                        .data
                        .get((y / 2).saturating_mul(uy)..)
                        .unwrap_or_default();
                    let v = pv
                        .data
                        .get((y / 2).saturating_mul(vy)..)
                        .unwrap_or_default();
                    let samples = (luma, u, v);
                    if self.color_space == YuvColorSpace::Bt601Full {
                        convert_row(row, &cols, samples, yuv_to_rgb);
                    } else {
                        convert_row(row, &cols, samples, |y, u, v| matrix.rgb(y, u, v));
                    }
                }
            }
        }
        Pixmap::from_rgba8(PhysicalSize::new(ow as u32, oh as u32), data)
    }
}

// Select the matrix once per row so the common full-range camera
// conversion still specializes to constant coefficients.
fn convert_row(
    row: &mut [u8],
    cols: &[(usize, usize, usize)],
    (luma, u, v): (&[u8], &[u8], &[u8]),
    rgb: impl Fn(u8, u8, u8) -> [u8; 3],
) {
    for (px, &(ix, iu, iv)) in row.as_chunks_mut::<4>().0.iter_mut().zip(cols) {
        let [r, g, b] = rgb(
            luma.get(ix).copied().unwrap_or(0),
            u.get(iu).copied().unwrap_or(128),
            v.get(iv).copied().unwrap_or(128),
        );
        *px = [r, g, b, 255];
    }
}

/// The nonzero coefficients of the renderer's YUV matrix in 16.16
/// fixed point. Compute these once, even for limited-range camera frames.
struct Conversion {
    y: i32,
    offset: i32,
    rv: i32,
    gu: i32,
    gv: i32,
    bu: i32,
}

impl Conversion {
    fn new(space: YuvColorSpace) -> Self {
        let [r, g, b] = space.matrix();
        let fixed = |k: f32| (k * 65536.0).round() as i32;
        let y = fixed(r[0]);
        Self {
            y,
            offset: 32768 - if space.full_range() { 0 } else { 16 * y },
            rv: fixed(r[2]),
            gu: fixed(g[1]),
            gv: fixed(g[2]),
            bu: fixed(b[1]),
        }
    }

    #[inline]
    fn rgb(&self, y: u8, u: u8, v: u8) -> [u8; 3] {
        let y = i32::from(y) * self.y + self.offset;
        let u = i32::from(u) - 128;
        let v = i32::from(v) - 128;
        let channel = |c: i32| (c >> 16).clamp(0, 255) as u8;
        [
            channel(y + self.rv * v),
            channel(y + self.gu * u + self.gv * v),
            channel(y + self.bu * u),
        ]
    }
}

/// One full-range BT.601 YUV pixel as RGB.
#[inline]
pub(crate) fn yuv_to_rgb(y: u8, u: u8, v: u8) -> [u8; 3] {
    let (y, u, v) = (i32::from(y), i32::from(u) - 128, i32::from(v) - 128);
    let r = y + ((91_881 * v) >> 16);
    let g = y - ((22_554 * u + 46_802 * v) >> 16);
    let b = y + ((116_130 * u) >> 16);
    [
        r.clamp(0, 255) as u8,
        g.clamp(0, 255) as u8,
        b.clamp(0, 255) as u8,
    ]
}

/// `size` turned by `rotation` degrees.
pub(crate) fn upright(size: PhysicalSize, rotation: u32) -> PhysicalSize {
    if rotation % 180 == 90 {
        PhysicalSize::new(size.height, size.width)
    } else {
        size
    }
}

/// The size of the preview image for an upright frame of `up` pixels shown
/// in `wanted` physical pixels (covering it): no bigger than the frame, nor
/// than [`MAX_PREVIEW`] on its long side.
pub(crate) fn preview_size(up: PhysicalSize, wanted: PhysicalSize) -> PhysicalSize {
    let (uw, uh) = (f64::from(up.width.max(1)), f64::from(up.height.max(1)));
    let cover = (f64::from(wanted.width) / uw).max(f64::from(wanted.height) / uh);
    let k = cover.min(1.0).min(f64::from(MAX_PREVIEW) / uw.max(uh));
    PhysicalSize::new(
        ((uw * k).round() as u32).max(1),
        ((uh * k).round() as u32).max(1),
    )
}

/// The longest side of a preview image, in pixels: the software renderer
/// scales it up to fill the element. Converting each frame costs about this
/// squared (times the aspect) per frame.
pub(crate) const MAX_PREVIEW: u32 = 960;

/// How frame coordinates and a preview's coordinates correspond: the frame
/// turned upright, mirrored if the preview mirrors it, and scaled to cover
/// the preview (centered, the overflow cropped), as
/// [`camera_preview`](super::camera_preview) draws it. From
/// [`Camera::preview_mapping`](super::Camera::preview_mapping).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewMapping {
    /// The frame's size, before rotation.
    pub frame: PhysicalSize,
    /// The frame's [`rotation`](Frame::rotation).
    pub rotation: u32,
    /// Whether the preview mirrors it.
    pub mirrored: bool,
    /// The preview element's size (logical pixels).
    pub preview: Size,
}

impl PreviewMapping {
    /// The mapping for frames of `frame` pixels turned by `rotation` degrees
    /// (and `mirrored`) into a preview of `preview`.
    pub fn new(frame: PhysicalSize, rotation: u32, mirrored: bool, preview: Size) -> Self {
        Self {
            frame,
            rotation: rotation % 360,
            mirrored,
            preview,
        }
    }

    /// The upright size, the scale and the offset of the frame in the
    /// preview.
    fn fit(&self) -> (f64, f64, f64, f64, f64) {
        let up = upright(self.frame, self.rotation);
        let (uw, uh) = (f64::from(up.width.max(1)), f64::from(up.height.max(1)));
        let (pw, ph) = (self.preview.width, self.preview.height);
        let k = (pw / uw).max(ph / uh);
        (uw, uh, k, (pw - uw * k) / 2.0, (ph - uh * k) / 2.0)
    }

    /// Where the frame's pixel `point` (in its own, unrotated coordinates)
    /// shows in the preview. May fall outside it, in the cropped overflow.
    pub fn to_preview(&self, point: Point) -> Point {
        let (w, h) = (f64::from(self.frame.width), f64::from(self.frame.height));
        let (uw, _, k, ox, oy) = self.fit();
        let (x, y) = (point.x, point.y);
        let (mut ux, uy) = match self.rotation {
            90 => (h - y, x),
            180 => (w - x, h - y),
            270 => (y, w - x),
            _ => (x, y),
        };
        if self.mirrored {
            ux = uw - ux;
        }
        Point::new(ux * k + ox, uy * k + oy)
    }

    /// The frame pixel shown at the preview's `point`: the inverse of
    /// [`to_preview`](Self::to_preview).
    pub fn to_frame(&self, point: Point) -> Point {
        let (w, h) = (f64::from(self.frame.width), f64::from(self.frame.height));
        let (uw, _, k, ox, oy) = self.fit();
        let mut ux = (point.x - ox) / k;
        let uy = (point.y - oy) / k;
        if self.mirrored {
            ux = uw - ux;
        }
        let (x, y) = match self.rotation {
            90 => (uy, h - ux),
            180 => (w - ux, h - uy),
            270 => (w - uy, ux),
            _ => (ux, uy),
        };
        Point::new(x, y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 4×2 YUV frame whose luminance is 10·x + 100·y.
    fn luma_frame<'a>(planes: &'a [Plane<'a>], rotation: u32, mirrored: bool) -> Frame<'a> {
        Frame {
            size: PhysicalSize::new(4, 2),
            format: FrameFormat::Yuv420,
            color_space: Default::default(),
            planes,
            timestamp: Duration::ZERO,
            rotation,
            mirrored,
        }
    }

    fn grays(p: &Pixmap) -> Vec<u8> {
        p.as_bytes()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|px| px[0])
            .collect()
    }

    #[test]
    fn frames_turn_upright() {
        let y = [0u8, 10, 20, 30, 100, 110, 120, 130];
        let uv = [128u8; 4];
        let planes = [
            Plane::new(&y, 4, 1),
            Plane::new(&uv, 4, 2),
            Plane::new(&uv[1..], 4, 2),
        ];
        let f = luma_frame(&planes, 0, false);
        assert_eq!(grays(&f.to_pixmap()), y.to_vec());
        // Clockwise: the bottom-left comes to the top-left.
        let f = luma_frame(&planes, 90, false);
        assert_eq!(f.upright_size(), PhysicalSize::new(2, 4));
        assert_eq!(
            grays(&f.to_pixmap()),
            vec![100, 0, 110, 10, 120, 20, 130, 30]
        );
        let f = luma_frame(&planes, 270, false);
        assert_eq!(
            grays(&f.to_pixmap()),
            vec![30, 130, 20, 120, 10, 110, 0, 100]
        );
        let f = luma_frame(&planes, 180, true);
        assert_eq!(
            grays(&f.to_pixmap()),
            vec![100, 110, 120, 130, 0, 10, 20, 30]
        );
        assert_eq!(f.luma().unwrap().at(3, 1), Some(130));
    }

    #[test]
    fn plane_coordinates_outside_the_address_space_are_absent() {
        let p = Plane::new(&[1, 2, 3, 4], 2, 2);
        assert_eq!(p.at(usize::MAX / 2 + 1, 0), None);
        assert_eq!(p.at(0, usize::MAX / 2 + 1), None);
        assert_eq!(p.at(1, usize::MAX / 2), None);
    }

    #[test]
    fn converted_pixels_match_frame_coordinates_with_padding_and_odd_sizes() {
        let bytes = (0..192).map(|x| (x * 17 + x / 3) as u8).collect::<Vec<_>>();
        let yuv = [
            Plane::new(&bytes, 9, 1),
            Plane::new(&bytes[32..], 7, 2),
            Plane::new(&bytes[64..], 5, 1),
        ];
        let rgba = [Plane::new(&bytes, 24, 4)];
        for (format, planes) in [
            (FrameFormat::Yuv420, &yuv[..]),
            (FrameFormat::Rgba, &rgba[..]),
        ] {
            for rotation in [0, 90, 180, 270] {
                for mirrored in [false, true] {
                    let f = Frame {
                        size: PhysicalSize::new(5, 3),
                        format,
                        color_space: Default::default(),
                        planes,
                        timestamp: Duration::ZERO,
                        rotation,
                        mirrored,
                    };
                    let up = f.upright_size();
                    for out in [up, PhysicalSize::new(3, 2), PhysicalSize::new(8, 7)] {
                        let pix = f.convert(out);
                        for (i, px) in pix.as_bytes().as_chunks::<4>().0.iter().enumerate() {
                            let (w, h) = (out.width as usize, out.height as usize);
                            let x = (i % w) * up.width as usize / w;
                            let y = (i / w) * up.height as usize / h;
                            let x = if mirrored {
                                up.width as usize - 1 - x
                            } else {
                                x
                            };
                            let (x, y) = match rotation {
                                90 => (y, 2 - x),
                                180 => (4 - x, 2 - y),
                                270 => (4 - y, x),
                                _ => (x, y),
                            };
                            let [r, g, b] = match format {
                                FrameFormat::Yuv420 => yuv_to_rgb(
                                    yuv[0].at(x, y).unwrap(),
                                    yuv[1].at(x / 2, y / 2).unwrap(),
                                    yuv[2].at(x / 2, y / 2).unwrap(),
                                ),
                                FrameFormat::Rgba => {
                                    let i = 24 * y + 4 * x;
                                    [bytes[i], bytes[i + 1], bytes[i + 2]]
                                }
                            };
                            assert_eq!(*px, [r, g, b, 255]);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn camera_colors_match_the_renderer_for_each_matrix_and_range() {
        use YuvColorSpace::*;
        for space in [
            Bt601Full,
            Bt601Limited,
            Bt709Full,
            Bt709Limited,
            Bt2020Full,
            Bt2020Limited,
        ] {
            let matrix = Conversion::new(space);
            for y in (0..=255).step_by(17) {
                for u in (0..=255).step_by(5) {
                    for v in (0..=255).step_by(15) {
                        let actual = matrix.rgb(y, u, v);
                        let expected = space.to_rgb(y, u, v);
                        for (a, b) in actual.into_iter().zip(expected) {
                            assert!(a.abs_diff(b) <= 1, "{space:?} {y} {u} {v}: {a} vs {b}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn colors_convert() {
        assert_eq!(yuv_to_rgb(128, 128, 128), [128, 128, 128]);
        assert_eq!(yuv_to_rgb(255, 128, 128), [255, 255, 255]);
        let [r, g, b] = yuv_to_rgb(76, 85, 255);
        assert!(r > 250 && g < 5 && b < 5, "{r} {g} {b}");
    }

    #[test]
    fn previews_are_small() {
        let up = PhysicalSize::new(1080, 1920);
        assert_eq!(
            preview_size(up, PhysicalSize::new(540, 960)),
            PhysicalSize::new(540, 960)
        );
        // Never above the frame or the cap.
        let s = preview_size(up, PhysicalSize::new(3000, 3000));
        assert_eq!(s.height, MAX_PREVIEW);
        assert_eq!(s.width, 540);
    }

    #[test]
    fn mappings_round_trip() {
        for rotation in [0, 90, 180, 270] {
            for mirrored in [false, true] {
                let m = PreviewMapping::new(
                    PhysicalSize::new(1920, 1080),
                    rotation,
                    mirrored,
                    Size::new(400.0, 800.0),
                );
                let p = Point::new(300.0, 200.0);
                let back = m.to_frame(m.to_preview(p));
                assert!((back.x - p.x).abs() < 1e-6 && (back.y - p.y).abs() < 1e-6);
            }
        }
        // Turned upright (1080×1920 into 400×800, covering: scale 0.4167,
        // 25 px cropped off each side), the frame's top-left is at the top
        // right.
        let m = PreviewMapping::new(
            PhysicalSize::new(1920, 1080),
            90,
            false,
            Size::new(400.0, 800.0),
        );
        let p = m.to_preview(Point::new(0.0, 0.0));
        assert!((p.x - 425.0).abs() < 1e-6 && p.y.abs() < 1e-6, "{p:?}");
    }
}
