//! YUV pictures in memory: what an app's own video decoder hands over,
//! drawn without converting them to RGBA first.
//!
//! A [`YuvImage`] holds a 4:2:0 picture in its planes (I420's three, NV12's
//! two, or their 10-bit forms), each with its stride, and the color space
//! its values are in. The app writes each new frame into it in place;
//! every write moves the image's [`version`](YuvImage::version) on, and
//! each plane remembers the version it last changed at.
//!
//! The GPU renderers upload the planes as one- and two-channel textures
//! (only the planes that changed since the version they hold) and convert
//! them in the shader with the color space's matrix, the one the external
//! images' NV12 is converted with. The software renderer converts the
//! picture to RGBA on the CPU, once per version, with the same matrix in
//! fixed point.

use crate::geometry::PhysicalSize;
use crate::platform::external::YuvColorSpace;
use crate::render::{ImageError, Pixmap};
use oxideav_core::{PixelFormat, VideoFrame};
use std::borrow::Cow;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// How a [`YuvImage`]'s samples are laid out: 4:2:0 (each chroma plane half
/// the luma's width and height, rounded up), planar or with Cb and Cr
/// interleaved, 8 or 10 bits a sample.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum YuvFormat {
    /// Three 8-bit planes: Y, then Cb (U), then Cr (V). What software
    /// decoders give (`yuv420p`).
    I420,
    /// Two 8-bit planes: Y, then Cb and Cr interleaved (`CbCrCbCr…`). What
    /// hardware decoders give.
    Nv12,
    /// [`I420`](Self::I420) with 16-bit little-endian samples holding 10
    /// bits each, in their low bits (`yuv420p10le`).
    I010,
    /// [`Nv12`](Self::Nv12) with 16-bit little-endian samples holding 10
    /// bits each, in their high bits: hardware decoders' 10-bit output.
    P010,
}

impl YuvFormat {
    /// How many planes the format has: 3 for the planar ones, 2 for the
    /// interleaved ones.
    pub fn planes(self) -> usize {
        if self.planar() { 3 } else { 2 }
    }

    /// Bytes a sample takes: 1, or 2 for the 10-bit formats.
    pub fn bytes_per_sample(self) -> usize {
        match self {
            YuvFormat::I010 | YuvFormat::P010 => 2,
            _ => 1,
        }
    }

    /// The size of plane `plane` of a picture of `size`, in its texels: the
    /// luma's is `size`, a chroma plane's half of it rounded up (an
    /// interleaved chroma texel holding a Cb and a Cr).
    pub fn plane_size(self, plane: usize, size: PhysicalSize) -> PhysicalSize {
        if plane == 0 {
            size
        } else {
            PhysicalSize::new(size.width.div_ceil(2), size.height.div_ceil(2))
        }
    }

    /// The bytes one row of plane `plane` of a picture of `size` takes, the
    /// least its stride can be.
    pub fn row_bytes(self, plane: usize, size: PhysicalSize) -> usize {
        self.plane_size(plane, size).width as usize
            * self.channels(plane) as usize
            * self.bytes_per_sample()
    }

    /// The `oxideav` pixel format's layout, where it's one of these:
    /// `Yuv420P` and `YuvJ420P` are [`I420`](Self::I420), `Nv12` is
    /// [`Nv12`](Self::Nv12), `Yuv420P10Le` is [`I010`](Self::I010).
    pub fn from_pixel_format(format: PixelFormat) -> Option<YuvFormat> {
        match format {
            PixelFormat::Yuv420P | PixelFormat::YuvJ420P => Some(YuvFormat::I420),
            PixelFormat::Nv12 => Some(YuvFormat::Nv12),
            PixelFormat::Yuv420P10Le => Some(YuvFormat::I010),
            _ => None,
        }
    }

    /// Cb and Cr in planes of their own (else interleaved in one).
    pub(crate) fn planar(self) -> bool {
        matches!(self, YuvFormat::I420 | YuvFormat::I010)
    }

    /// Samples a texel of plane `plane` holds: 2 for interleaved chroma.
    pub(crate) fn channels(self, plane: usize) -> u32 {
        if plane > 0 && !self.planar() { 2 } else { 1 }
    }

    /// A sample of value `v` (8-bit scale: 0–255, as `v << 2` at 10 bits)
    /// as stored, little-endian where it takes two bytes.
    fn store(self, v: u8) -> [u8; 2] {
        let s = u16::from(v) << 2;
        match self {
            YuvFormat::I010 => s.to_le_bytes(),
            YuvFormat::P010 => (s << 6).to_le_bytes(),
            _ => [v, 0],
        }
    }

    /// The 8-bit value of the two-byte sample `b` (rounded, as the software
    /// video decoder narrows its 10-bit frames).
    #[inline(always)]
    fn narrow(self, b: [u8; 2]) -> u8 {
        let s = u16::from_le_bytes(b);
        let ten = if self == YuvFormat::P010 {
            s >> 6
        } else {
            s & 0x3ff
        };
        ((ten + 2) >> 2).min(255) as u8
    }
}

/// One plane of a [`YuvImage`], handed to [`YuvImage::update`] to write in
/// place: its bytes from its first row, and the bytes from a row to the
/// next.
#[non_exhaustive]
#[derive(Debug)]
pub struct YuvPlaneMut<'a> {
    pub data: &'a mut [u8],
    pub stride: usize,
}

struct Plane {
    data: Vec<u8>,
    stride: usize,
    /// The image's version when it last changed.
    version: u64,
}

struct Inner {
    planes: Vec<Plane>,
    /// The picture converted to RGBA, and the version it was converted at.
    rgba: Option<(u64, Arc<Pixmap>)>,
}

/// A YUV picture in memory, written frame after frame in place: what an
/// app's own video decoder shows, drawn without a CPU conversion on the GPU
/// renderers.
///
/// Keep it in an `Arc` in the app's state; write each decoded frame into it
/// ([`write`](Self::write), [`write_plane`](Self::write_plane),
/// [`update`](Self::update), [`write_video_frame`](Self::write_video_frame),
/// from any thread), then ask for a new view
/// ([`AppHandle::update`](crate::core::AppHandle::update)), which draws it
/// with [`image`](crate::widgets::image) or
/// [`Scene::draw_yuv_image`](crate::render::Scene::draw_yuv_image). A GPU
/// renderer uploads the planes (`R8` and `RG8` textures, only those that
/// changed since it last drew the image) and converts them in its shader;
/// the software renderer converts the picture to RGBA once per version.
///
/// ```
/// use std::sync::Arc;
/// use stipple::geometry::{PhysicalSize, Rect, ScaleFactor, Size};
/// use stipple::render::external::YuvColorSpace;
/// use stipple::render::{Scene, SoftwareRenderer, YuvFormat, YuvImage};
///
/// let size = PhysicalSize::new(4, 2);
/// let frame = Arc::new(YuvImage::new(YuvFormat::I420, size).color_space(YuvColorSpace::Bt709Limited));
/// // A decoded frame: white luma, neutral chroma (2×1 chroma planes).
/// frame.write(&[(&[235; 8], 4), (&[128; 2], 2), (&[128; 2], 2)]).unwrap();
/// let mut scene = Scene::new(Size::new(4.0, 2.0));
/// scene.draw_yuv_image(Rect::from_xywh(0.0, 0.0, 4.0, 2.0), &frame);
/// let out = SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY);
/// assert_eq!(out.pixel(1, 1), Some([255, 255, 255, 255]));
/// ```
pub struct YuvImage {
    format: YuvFormat,
    size: PhysicalSize,
    color: YuvColorSpace,
    version: AtomicU64,
    inner: Mutex<Inner>,
}

impl fmt::Debug for YuvImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("YuvImage")
            .field("format", &self.format)
            .field("size", &self.size)
            .field("color", &self.color)
            .field("version", &self.version())
            .finish()
    }
}

/// Whether `data` with rows `stride` bytes apart holds plane `plane` of a
/// `size` picture in `format`.
fn check_plane(
    format: YuvFormat,
    size: PhysicalSize,
    plane: usize,
    (data, stride): (&[u8], usize),
) -> Result<(), ImageError> {
    let row = format.row_bytes(plane, size);
    let rows = format.plane_size(plane, size).height as usize;
    if rows == 0 || row == 0 {
        return Ok(());
    }
    if stride < row {
        return Err(ImageError::Decode(format!(
            "plane {plane}: a stride of {stride} bytes is under its rows' {row}"
        )));
    }
    let need = (rows - 1) * stride + row;
    if data.len() < need {
        return Err(ImageError::Decode(format!(
            "plane {plane}: {} bytes, where its rows take {need}",
            data.len()
        )));
    }
    Ok(())
}

impl YuvImage {
    /// A black `size` picture in `format`, its rows packed (each plane's
    /// stride is its [`row_bytes`](YuvFormat::row_bytes)), in full range
    /// BT.601 until [`color_space`](Self::color_space) says otherwise.
    pub fn new(format: YuvFormat, size: PhysicalSize) -> YuvImage {
        let planes = (0..format.planes())
            .map(|i| {
                let stride = format.row_bytes(i, size);
                let rows = format.plane_size(i, size).height as usize;
                // Luma 0 is black in either range; chroma neutral.
                let [a, b] = format.store(if i == 0 { 0 } else { 128 });
                let data = if format.bytes_per_sample() == 1 {
                    vec![a; stride * rows]
                } else {
                    [a, b].repeat(stride * rows / 2)
                };
                Plane {
                    data,
                    stride,
                    version: 0,
                }
            })
            .collect();
        YuvImage::with_planes(format, size, planes)
    }

    /// A `size` picture in `format` made of the app's own buffers, taken
    /// without a copy: each plane's bytes and the bytes from one of its rows
    /// to the next (I420: Y, Cb, Cr; NV12: Y, CbCr). An error if a plane is
    /// missing or shorter than its rows need.
    pub fn from_planes(
        format: YuvFormat,
        size: PhysicalSize,
        planes: Vec<(Vec<u8>, usize)>,
    ) -> Result<YuvImage, ImageError> {
        if planes.len() < format.planes() {
            return Err(ImageError::Decode(format!(
                "{format:?} has {} planes, {} given",
                format.planes(),
                planes.len()
            )));
        }
        for (i, (data, stride)) in planes.iter().take(format.planes()).enumerate() {
            check_plane(format, size, i, (data, *stride))?;
        }
        let planes = planes
            .into_iter()
            .take(format.planes())
            .map(|(data, stride)| Plane {
                data,
                stride,
                version: 0,
            })
            .collect();
        Ok(YuvImage::with_planes(format, size, planes))
    }

    fn with_planes(format: YuvFormat, size: PhysicalSize, planes: Vec<Plane>) -> YuvImage {
        YuvImage {
            format,
            size,
            color: YuvColorSpace::default(),
            version: AtomicU64::new(0),
            inner: Mutex::new(Inner { planes, rgba: None }),
        }
    }

    /// The color space its values are in (the default: full range BT.601;
    /// video is mostly limited range BT.709, or BT.601 at standard
    /// definition).
    pub fn color_space(mut self, color: YuvColorSpace) -> YuvImage {
        self.color = color;
        self
    }

    /// Its size in pixels (the luma plane's).
    pub fn size(&self) -> PhysicalSize {
        self.size
    }

    /// How its samples are laid out.
    pub fn format(&self) -> YuvFormat {
        self.format
    }

    /// The color space its values are in.
    pub fn yuv_color_space(&self) -> YuvColorSpace {
        self.color
    }

    /// How many times it has been written: each write moves it on by one.
    /// A renderer that drew version `n` draws it again from its planes only
    /// once this has moved past `n`.
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }

    /// The bytes from one row of plane `plane` to the next.
    pub fn stride(&self, plane: usize) -> usize {
        self.lock().planes.get(plane).map_or(0, |p| p.stride)
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Mark `planes` as changed: the version moves on.
    fn changed(&self, inner: &mut Inner, planes: impl Iterator<Item = usize>) {
        let v = self.version.load(Ordering::Relaxed) + 1;
        for i in planes {
            if let Some(p) = inner.planes.get_mut(i) {
                p.version = v;
            }
        }
        self.version.store(v, Ordering::Release);
    }

    /// Copy a new picture in: each plane's bytes and the bytes from one of
    /// its rows to the next (I420: Y, Cb, Cr; NV12: Y, CbCr). The rows are
    /// copied into the image's own, which keep their strides. An error, and
    /// nothing written, if a plane is missing or shorter than its rows need.
    pub fn write(&self, planes: &[(&[u8], usize)]) -> Result<(), ImageError> {
        let n = self.format.planes();
        if planes.len() < n {
            return Err(ImageError::Decode(format!(
                "{:?} has {n} planes, {} given",
                self.format,
                planes.len()
            )));
        }
        for (i, &plane) in planes.iter().take(n).enumerate() {
            check_plane(self.format, self.size, i, plane)?;
        }
        let mut inner = self.lock();
        for (i, &plane) in planes.iter().take(n).enumerate() {
            self.copy_rows(&mut inner.planes[i], i, plane);
        }
        self.changed(&mut inner, 0..n);
        Ok(())
    }

    /// Copy one plane in (`plane`: 0 the luma, 1 and 2 the chroma), its
    /// rows `stride` bytes apart in `data`: a GPU renderer uploads only that
    /// plane again.
    pub fn write_plane(&self, plane: usize, data: &[u8], stride: usize) -> Result<(), ImageError> {
        if plane >= self.format.planes() {
            return Err(ImageError::Decode(format!(
                "{:?} has no plane {plane}",
                self.format
            )));
        }
        check_plane(self.format, self.size, plane, (data, stride))?;
        let mut inner = self.lock();
        self.copy_rows(&mut inner.planes[plane], plane, (data, stride));
        self.changed(&mut inner, std::iter::once(plane));
        Ok(())
    }

    /// Copy a decoded `oxideav` frame in: its planes, in the layout of this
    /// image's format (see [`YuvFormat::from_pixel_format`]).
    pub fn write_video_frame(&self, frame: &VideoFrame) -> Result<(), ImageError> {
        let planes: Vec<(&[u8], usize)> = frame
            .planes
            .iter()
            .map(|p| (p.data.as_slice(), p.stride))
            .collect();
        self.write(&planes)
    }

    /// Write the picture in place: `f` gets each plane's bytes and stride
    /// (a decoder can write straight into them). Every plane counts as
    /// changed.
    pub fn update<R>(&self, f: impl FnOnce(&mut [YuvPlaneMut<'_>]) -> R) -> R {
        let mut inner = self.lock();
        let r = {
            let mut planes: Vec<YuvPlaneMut<'_>> = inner
                .planes
                .iter_mut()
                .map(|p| YuvPlaneMut {
                    data: &mut p.data,
                    stride: p.stride,
                })
                .collect();
            f(&mut planes)
        };
        let n = inner.planes.len();
        self.changed(&mut inner, 0..n);
        r
    }

    fn copy_rows(&self, dst: &mut Plane, plane: usize, (src, stride): (&[u8], usize)) {
        let row = self.format.row_bytes(plane, self.size);
        let rows = self.format.plane_size(plane, self.size).height as usize;
        if dst.stride == stride && src.len() >= dst.data.len() {
            let n = dst.data.len();
            dst.data.copy_from_slice(&src[..n]);
            return;
        }
        for r in 0..rows {
            let at = r * dst.stride;
            dst.data[at..at + row].copy_from_slice(&src[r * stride..r * stride + row]);
        }
    }

    /// The picture as straight RGBA (opaque), converted on the CPU once per
    /// version: what the software renderer draws, and a GPU renderer where
    /// it can't take the planes.
    pub fn to_pixmap(&self) -> Arc<Pixmap> {
        let mut inner = self.lock();
        let v = self.version();
        if let Some((at, pm)) = &inner.rgba
            && *at == v
        {
            return pm.clone();
        }
        let pm = Arc::new(convert(
            self.format,
            self.size,
            &inner.planes,
            &Coefficients::of(self.color),
        ));
        inner.rgba = Some((v, pm.clone()));
        pm
    }

    /// Its planes, locked against writes while a renderer reads them.
    #[allow(dead_code)] // for the GPU executors built in
    pub(crate) fn read(&self) -> YuvRead<'_> {
        YuvRead {
            image: self,
            inner: self.lock(),
        }
    }

    /// Whether Cb and Cr are planes of their own (three textures, else two).
    #[allow(dead_code)] // for the GPU executors built in
    pub(crate) fn planar(&self) -> bool {
        self.format.planar()
    }

    /// The textures the GPU renderers draw it from, one a plane: each one's
    /// width and height and its channels (1, or 2 for interleaved chroma),
    /// 8 bits each.
    #[allow(dead_code)] // for the GPU executors built in
    pub(crate) fn textures(&self) -> Vec<(u32, u32, u32)> {
        (0..self.format.planes())
            .map(|i| {
                let s = self.format.plane_size(i, self.size);
                (s.width, s.height, self.format.channels(i))
            })
            .collect()
    }
}

/// A [`YuvImage`]'s planes, read by a renderer (writes wait).
#[allow(dead_code)] // for the GPU executors built in
pub(crate) struct YuvRead<'a> {
    image: &'a YuvImage,
    inner: MutexGuard<'a, Inner>,
}

#[allow(dead_code)] // for the GPU executors built in
impl YuvRead<'_> {
    /// The version plane `plane` last changed at.
    pub(crate) fn version(&self, plane: usize) -> u64 {
        self.inner.planes.get(plane).map_or(0, |p| p.version)
    }

    /// Plane `plane` as its texture holds it: 8 bits a sample (10-bit ones
    /// narrowed, rounded), rows packed. Borrowed where it already is so.
    pub(crate) fn packed8(&self, plane: usize) -> Cow<'_, [u8]> {
        let f = self.image.format;
        let size = self.image.size;
        let p = &self.inner.planes[plane];
        let rows = f.plane_size(plane, size).height as usize;
        let row8 = f.row_bytes(plane, size) / f.bytes_per_sample();
        if f.bytes_per_sample() == 1 && p.stride == row8 {
            return Cow::Borrowed(&p.data[..row8 * rows]);
        }
        let mut out = vec![0u8; row8 * rows];
        self.copy8(plane, &mut out, row8);
        Cow::Owned(out)
    }

    /// Plane `plane` at 8 bits a sample into `dst`, its rows `pitch` bytes
    /// apart (at least a row's, `width * channels`).
    pub(crate) fn copy8(&self, plane: usize, dst: &mut [u8], pitch: usize) {
        let f = self.image.format;
        let size = self.image.size;
        let p = &self.inner.planes[plane];
        let rows = f.plane_size(plane, size).height as usize;
        let row = f.row_bytes(plane, size);
        let row8 = row / f.bytes_per_sample();
        for r in 0..rows {
            let src = &p.data[r * p.stride..r * p.stride + row];
            let out = &mut dst[r * pitch..r * pitch + row8];
            if f.bytes_per_sample() == 1 {
                out.copy_from_slice(src);
            } else {
                for (o, s) in out.iter_mut().zip(src.as_chunks::<2>().0) {
                    *o = f.narrow(*s);
                }
            }
        }
    }
}

/// A color space's matrix in 16.16 fixed point, for 8-bit samples: the
/// rows of [`YuvColorSpace::matrix`] (luma's weight the same in each, red
/// without Cb, blue without Cr), their offsets scaled to 0–255 with half a
/// step added to round.
#[derive(Clone, Copy, Debug)]
struct Coefficients {
    ys: i32,
    rv: i32,
    gu: i32,
    gv: i32,
    bu: i32,
    off: [i32; 3],
}

impl Coefficients {
    fn of(color: YuvColorSpace) -> Coefficients {
        let m = color.matrix();
        let fixed = |v: f32| (f64::from(v) * 65536.0).round() as i32;
        let off = |r: usize| (f64::from(m[r][3]) * 255.0 * 65536.0).round() as i32 + 32768;
        Coefficients {
            ys: fixed(m[0][0]),
            rv: fixed(m[0][2]),
            gu: fixed(m[1][1]),
            gv: fixed(m[1][2]),
            bu: fixed(m[2][1]),
            off: [off(0), off(1), off(2)],
        }
    }

    #[inline(always)]
    fn rgba(&self, y: u8, cb: u8, cr: u8) -> [u8; 4] {
        let l = self.ys * i32::from(y);
        let (u, v) = (i32::from(cb), i32::from(cr));
        let c = |x: i32| (x >> 16).clamp(0, 255) as u8;
        [
            c(l + self.rv * v + self.off[0]),
            c(l + self.gu * u + self.gv * v + self.off[1]),
            c(l + self.bu * u + self.off[2]),
            255,
        ]
    }
}

/// One row of plane `plane` at 8 bits a sample.
fn row8<'a>(format: YuvFormat, plane: &'a Plane, r: usize, row: usize) -> Cow<'a, [u8]> {
    let src = &plane.data[r * plane.stride..r * plane.stride + row];
    if format.bytes_per_sample() == 1 {
        Cow::Borrowed(src)
    } else {
        Cow::Owned(
            src.as_chunks::<2>()
                .0
                .iter()
                .map(|s| format.narrow(*s))
                .collect(),
        )
    }
}

/// The picture in `planes` as RGBA: each pixel's chroma that of the 2×2
/// block it is in, as the video decoders' frames are converted.
fn convert(format: YuvFormat, size: PhysicalSize, planes: &[Plane], m: &Coefficients) -> Pixmap {
    let (w, h) = (size.width as usize, size.height as usize);
    let mut out = vec![0u8; w * h * 4];
    if w == 0 || h == 0 || planes.len() < format.planes() {
        return Pixmap::from_rgba8(size, out);
    }
    let luma = format.row_bytes(0, size);
    let chroma = format.row_bytes(1, size);
    for (y, line) in out.chunks_exact_mut(w * 4).enumerate() {
        let lr = row8(format, &planes[0], y, luma);
        let px = line.as_chunks_mut::<4>().0;
        if format.planar() {
            let cb = row8(format, &planes[1], y / 2, chroma);
            let cr = row8(format, &planes[2], y / 2, chroma);
            for (x, p) in px.iter_mut().enumerate() {
                *p = m.rgba(lr[x], cb[x / 2], cr[x / 2]);
            }
        } else {
            let c = row8(format, &planes[1], y / 2, chroma);
            for (x, p) in px.iter_mut().enumerate() {
                let i = (x / 2) * 2;
                *p = m.rgba(lr[x], c[i], c[i + 1]);
            }
        }
    }
    Pixmap::from_rgba8(size, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPACES: [YuvColorSpace; 6] = [
        YuvColorSpace::Bt601Full,
        YuvColorSpace::Bt601Limited,
        YuvColorSpace::Bt709Full,
        YuvColorSpace::Bt709Limited,
        YuvColorSpace::Bt2020Full,
        YuvColorSpace::Bt2020Limited,
    ];

    /// `rgb` as 8-bit Y, Cb, Cr in `color`, by the standard's forward
    /// transform.
    fn encode(color: YuvColorSpace, rgb: [u8; 3]) -> [u8; 3] {
        let (kr, kb) = match color {
            YuvColorSpace::Bt601Full | YuvColorSpace::Bt601Limited => (0.299, 0.114),
            YuvColorSpace::Bt709Full | YuvColorSpace::Bt709Limited => (0.2126, 0.0722),
            _ => (0.2627, 0.0593),
        };
        let [r, g, b] = rgb.map(|c| c as f64 / 255.0);
        let y = kr * r + (1.0 - kr - kb) * g + kb * b;
        let cb = (b - y) / (2.0 * (1.0 - kb));
        let cr = (r - y) / (2.0 * (1.0 - kr));
        let (y, c) = if color.full_range() {
            (y * 255.0, 255.0)
        } else {
            (16.0 + y * 219.0, 224.0)
        };
        [y, 128.0 + cb * c, 128.0 + cr * c].map(|v| v.round().clamp(0.0, 255.0) as u8)
    }

    /// A 1×1 picture of `ycbcr` in `format` and `color`, as RGBA.
    fn one(format: YuvFormat, color: YuvColorSpace, [y, cb, cr]: [u8; 3]) -> [u8; 4] {
        let s = |v: u8| format.store(v)[..format.bytes_per_sample()].to_vec();
        let planes = if format.planar() {
            vec![(s(y), 2), (s(cb), 2), (s(cr), 2)]
        } else {
            vec![(s(y), 2), ([s(cb), s(cr)].concat(), 4)]
        };
        let image = YuvImage::from_planes(format, PhysicalSize::new(1, 1), planes)
            .unwrap()
            .color_space(color);
        image.to_pixmap().pixel(0, 0).unwrap()
    }

    #[test]
    fn known_colors_come_back_in_every_matrix_and_range() {
        let colors = [
            [0, 0, 0],
            [255, 255, 255],
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [128, 128, 128],
            [200, 120, 40],
        ];
        for color in SPACES {
            for rgb in colors {
                let yuv = encode(color, rgb);
                for format in [
                    YuvFormat::I420,
                    YuvFormat::Nv12,
                    YuvFormat::I010,
                    YuvFormat::P010,
                ] {
                    let got = one(format, color, yuv);
                    for c in 0..3 {
                        // Within the 8-bit quantization of Y, Cb and Cr.
                        assert!(
                            got[c].abs_diff(rgb[c]) <= 3,
                            "{color:?} {format:?}: {rgb:?} as {yuv:?} came back {got:?}"
                        );
                    }
                    assert_eq!(got[3], 255);
                }
            }
        }
    }

    #[test]
    fn the_standards_reference_values_convert_exactly() {
        // Limited range: 16 black, 235 white, chroma 128 gray; BT.709's and
        // BT.601's pure red as their encoders round it.
        for color in SPACES.into_iter().filter(|c| !c.full_range()) {
            assert_eq!(one(YuvFormat::I420, color, [16, 128, 128]), [0, 0, 0, 255]);
            assert_eq!(
                one(YuvFormat::Nv12, color, [235, 128, 128]),
                [255, 255, 255, 255]
            );
            // Below black and above white clamp.
            assert_eq!(one(YuvFormat::I420, color, [0, 128, 128]), [0, 0, 0, 255]);
            assert_eq!(
                one(YuvFormat::I420, color, [255, 128, 128]),
                [255, 255, 255, 255]
            );
        }
        for color in SPACES.into_iter().filter(|c| c.full_range()) {
            assert_eq!(one(YuvFormat::I420, color, [0, 128, 128]), [0, 0, 0, 255]);
            assert_eq!(
                one(YuvFormat::I420, color, [255, 128, 128]),
                [255, 255, 255, 255]
            );
            assert_eq!(
                one(YuvFormat::I420, color, [128, 128, 128]),
                [128, 128, 128, 255]
            );
        }
        let red = |c, yuv| one(YuvFormat::I420, c, yuv);
        for (color, yuv) in [
            (YuvColorSpace::Bt709Limited, [63, 102, 240]),
            (YuvColorSpace::Bt601Limited, [81, 90, 240]),
            (YuvColorSpace::Bt2020Limited, [74, 97, 240]),
        ] {
            let [r, g, b, _] = red(color, yuv);
            assert!(r >= 253 && g <= 2 && b <= 2, "{color:?}: {r} {g} {b}");
        }
    }

    #[test]
    fn the_fixed_point_agrees_with_the_matrix_the_shaders_use() {
        for color in SPACES {
            let m = Coefficients::of(color);
            for (y, cb, cr) in [
                (16u8, 128u8, 128u8),
                (81, 90, 240),
                (200, 30, 90),
                (255, 0, 255),
            ] {
                let v = [y, cb, cr].map(|c| c as f32 / 255.0);
                let float = color.matrix().map(|r| {
                    let c = r[0] * v[0] + r[1] * v[1] + r[2] * v[2] + r[3];
                    (c * 255.0).round().clamp(0.0, 255.0) as u8
                });
                let fixed = m.rgba(y, cb, cr);
                for c in 0..3 {
                    assert!(
                        fixed[c].abs_diff(float[c]) <= 1,
                        "{color:?} {y} {cb} {cr}: {fixed:?} vs {float:?}"
                    );
                }
            }
        }
    }

    /// A 5×3 picture (chroma 3×2) of a luma ramp over a white row and
    /// three chroma columns, its rows padded.
    fn quadrants(format: YuvFormat) -> YuvImage {
        let size = PhysicalSize::new(5, 3);
        let bps = format.bytes_per_sample();
        let put = |row: &mut Vec<u8>, v: u8| row.extend_from_slice(&format.store(v)[..bps]);
        let mut y = Vec::new();
        for r in 0..3 {
            for x in 0..5 {
                put(&mut y, if r < 2 { 50 + x as u8 * 10 } else { 200 });
            }
            y.extend([0xee; 3]); // padding
        }
        let ys = 5 * bps + 3;
        let (cb, cr) = ([90u8, 128, 240], [240u8, 128, 110]);
        let mut planes: Vec<(Vec<u8>, usize)> = vec![(y, ys)];
        if format.planar() {
            for c in [cb, cr] {
                let mut p = Vec::new();
                for _ in 0..2 {
                    for v in c {
                        put(&mut p, v);
                    }
                    p.push(0xee); // padding
                }
                planes.push((p, 3 * bps + 1));
            }
        } else {
            let mut p = Vec::new();
            for _ in 0..2 {
                for i in 0..3 {
                    put(&mut p, cb[i]);
                    put(&mut p, cr[i]);
                }
                p.extend([0xee; 2]); // padding
            }
            planes.push((p, 6 * bps + 2));
        }
        YuvImage::from_planes(format, size, planes)
            .unwrap()
            .color_space(YuvColorSpace::Bt709Limited)
    }

    #[test]
    fn strides_odd_sizes_and_layouts_agree() {
        let want = quadrants(YuvFormat::I420).to_pixmap();
        assert_eq!(want.size(), PhysicalSize::new(5, 3));
        for format in [YuvFormat::Nv12, YuvFormat::I010, YuvFormat::P010] {
            let image = quadrants(format);
            assert_eq!(*image.to_pixmap(), *want, "{format:?}");
            // Written into packed planes, the same picture.
            let copy = YuvImage::new(format, image.size()).color_space(image.yuv_color_space());
            let read = image.read();
            let planes: Vec<(Vec<u8>, usize)> = (0..format.planes())
                .map(|i| {
                    let p = &read.inner.planes[i];
                    (p.data.clone(), p.stride)
                })
                .collect();
            drop(read);
            let refs: Vec<(&[u8], usize)> =
                planes.iter().map(|(d, s)| (d.as_slice(), *s)).collect();
            copy.write(&refs).unwrap();
            assert_eq!(copy.stride(0), format.row_bytes(0, image.size()));
            assert_eq!(*copy.to_pixmap(), *want, "{format:?} written");
        }
        // The last column and row take the chroma of the block they're in.
        let m = Coefficients::of(YuvColorSpace::Bt709Limited);
        assert_eq!(want.pixel(4, 0), Some(m.rgba(90, 240, 110)));
        assert_eq!(want.pixel(0, 2), Some(m.rgba(200, 90, 240)));
        assert_eq!(want.pixel(3, 1), Some(m.rgba(80, 128, 128)));
    }

    #[test]
    fn writes_move_the_version_and_the_conversion_follows() {
        let image = quadrants(YuvFormat::I420);
        let v = image.version();
        let first = image.to_pixmap();
        assert!(Arc::ptr_eq(&first, &image.to_pixmap()), "converted once");
        image.write_plane(0, &[235; 15], 5).unwrap();
        assert_eq!(image.version(), v + 1);
        let read = image.read();
        assert_eq!(read.version(0), v + 1);
        assert_eq!(read.version(1), v, "the chroma didn't change");
        drop(read);
        let second = image.to_pixmap();
        assert!(!Arc::ptr_eq(&first, &second));
        image.update(|planes| {
            assert_eq!(planes.len(), 3);
            assert_eq!(planes[1].stride, 4, "the strides it was made with");
            planes[1].data.fill(128);
            planes[2].data.fill(128);
        });
        assert_eq!(image.version(), v + 2);
        assert_eq!(image.read().version(2), v + 2);
        assert_eq!(image.to_pixmap().pixel(2, 2), Some([255, 255, 255, 255]));
    }

    #[test]
    fn planes_too_short_are_refused_and_change_nothing() {
        let image = YuvImage::new(YuvFormat::Nv12, PhysicalSize::new(4, 4));
        assert!(image.write(&[(&[0; 16], 4)]).is_err(), "a plane missing");
        assert!(image.write(&[(&[0; 15], 4), (&[0; 8], 4)]).is_err());
        assert!(image.write(&[(&[0; 16], 3), (&[0; 8], 4)]).is_err());
        assert!(image.write_plane(2, &[0; 8], 4).is_err(), "NV12 has two");
        assert_eq!(image.version(), 0);
        // A last row that stops where its samples do is enough.
        assert!(image.write(&[(&[0; 4 * 6 + 4], 6), (&[128; 8], 4)]).is_ok());
        assert_eq!(image.version(), 1);
        assert!(YuvImage::from_planes(YuvFormat::I420, PhysicalSize::new(2, 2), vec![]).is_err());
    }

    #[test]
    fn the_planes_go_to_the_gpu_at_8_bits_packed() {
        let image = quadrants(YuvFormat::P010);
        assert_eq!(image.textures(), [(5, 3, 1), (3, 2, 2)]);
        let read = image.read();
        let y = read.packed8(0);
        assert_eq!(y.len(), 15);
        assert_eq!(&y[..5], &[50, 60, 70, 80, 90]);
        assert_eq!(&read.packed8(1)[..6], &[90, 240, 128, 128, 240, 110]);
        drop(read);
        let i420 = quadrants(YuvFormat::I420);
        assert_eq!(i420.textures(), [(5, 3, 1), (3, 2, 1), (3, 2, 1)]);
        assert!(i420.planar());
        // Packed planes are lent as they are.
        let packed = YuvImage::new(YuvFormat::I420, PhysicalSize::new(4, 2));
        assert!(matches!(packed.read().packed8(0), Cow::Borrowed(_)));
        assert!(matches!(i420.read().packed8(0), Cow::Owned(_)));
    }

    #[test]
    fn a_new_image_is_black() {
        for format in [
            YuvFormat::I420,
            YuvFormat::Nv12,
            YuvFormat::I010,
            YuvFormat::P010,
        ] {
            let image = YuvImage::new(format, PhysicalSize::new(3, 3))
                .color_space(YuvColorSpace::Bt709Limited);
            assert_eq!(
                image.to_pixmap().pixel(2, 2),
                Some([0, 0, 0, 255]),
                "{format:?}"
            );
            assert_eq!(image.stride(0), 3 * format.bytes_per_sample());
        }
    }

    #[test]
    fn oxideav_formats_and_frames() {
        assert_eq!(
            YuvFormat::from_pixel_format(PixelFormat::Yuv420P),
            Some(YuvFormat::I420)
        );
        assert_eq!(
            YuvFormat::from_pixel_format(PixelFormat::Yuv420P10Le),
            Some(YuvFormat::I010)
        );
        assert_eq!(YuvFormat::from_pixel_format(PixelFormat::Rgba), None);
        let image = YuvImage::new(YuvFormat::Nv12, PhysicalSize::new(2, 2));
        let frame = VideoFrame {
            pts: None,
            planes: vec![
                oxideav_core::VideoPlane {
                    stride: 2,
                    data: vec![255; 4],
                },
                oxideav_core::VideoPlane {
                    stride: 2,
                    data: vec![128; 2],
                },
            ],
        };
        image.write_video_frame(&frame).unwrap();
        assert_eq!(image.to_pixmap().pixel(1, 1), Some([255, 255, 255, 255]));
    }
}
