//! YUV pictures in memory: what an app's own video decoder hands over,
//! drawn without converting them to RGBA first.
//!
//! A [`YuvImage`] holds a 4:2:0 picture in its planes (I420's three, NV12's
//! two, or their 10-bit forms), each with its stride, and the color space
//! its values are in, with the transfer and primaries of an HDR or
//! wide-gamut one. The app writes each new frame into it in place; every
//! write moves the image's [`version`](YuvImage::version) on, and each
//! plane remembers the version it last changed at.
//!
//! The GPU renderers upload the planes as one- and two-channel textures
//! (only the planes that changed since the version they hold; 10-bit ones
//! as half floats holding each sample's code, where the API has them) and
//! convert them in the shader with the color space's matrix, the one the
//! external images' NV12 is converted with, then a PQ or HLG picture's
//! tone mapping (from its peak luminance) and BT.2020's primaries' mapping
//! ([`hdr`](crate::platform::external::hdr)). The software renderer
//! converts the picture to RGBA on the CPU, once per version, with the same
//! matrix in fixed point (at the samples' own depth), and the same mapping
//! through tables.

use crate::geometry::PhysicalSize;
use crate::platform::external::{
    HALF_CODE_SCALE, YuvColor, YuvColorSpace, YuvPrimaries, YuvTransfer,
};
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

    /// The 10-bit code of the two-byte sample `b`.
    #[inline(always)]
    fn code(self, b: [u8; 2]) -> u16 {
        let s = u16::from_le_bytes(b);
        if self == YuvFormat::P010 {
            s >> 6
        } else {
            s & 0x3ff
        }
    }

    /// The 8-bit value of the two-byte sample `b` (rounded, as the software
    /// video decoder narrows its 10-bit frames).
    #[inline(always)]
    fn narrow(self, b: [u8; 2]) -> u8 {
        ((self.code(b) + 2) >> 2).min(255) as u8
    }
}

/// Half floats of the integers 0 to 1023, exactly: a 10-bit sample's code
/// as a half-float texture holds it.
const HALF: [u16; 1024] = {
    let mut t = [0u16; 1024];
    let mut n = 1u32;
    while n < 1024 {
        // n = 2^e × (1 + m / 1024).
        let e = 31 - n.leading_zeros();
        let m = (n << (10 - e)) & 0x3ff;
        t[n as usize] = (((e + 15) << 10) | m) as u16;
        n += 1;
    }
    t
};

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
/// renderer uploads the planes (`R8` and `RG8` textures, `R16F` and
/// `RG16F` holding 10-bit samples' codes; only those that changed since it
/// last drew the image) and converts them in its shader; the software
/// renderer converts the picture to RGBA once per version.
///
/// An HDR picture says its [`transfer`](Self::transfer) (PQ or HLG): it is
/// tone mapped to the SDR range as it's drawn, a PQ one from its
/// [`peak_luminance`](Self::peak_luminance) where it says it. A wide-gamut
/// one says its [`primaries`](Self::primaries) (BT.2020): they're mapped to
/// BT.709's. Both default to SDR, BT.709: drawn as the matrix gives them.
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
    color: YuvColor,
    version: AtomicU64,
    inner: Mutex<Inner>,
}

impl fmt::Debug for YuvImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("YuvImage")
            .field("format", &self.format)
            .field("size", &self.size)
            .field("color", &self.color.space)
            .field("transfer", &self.color.transfer)
            .field("primaries", &self.color.primaries)
            .field("peak", &self.color.peak)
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
    if size.pixel_count() > (isize::MAX / 4) as u64 {
        return Err(ImageError::Decode("RGBA image is too large".into()));
    }
    let rows = format.plane_size(plane, size).height as usize;
    if rows == 0 || size.width == 0 {
        return Ok(());
    }
    let row = format.row_bytes(plane, size);
    if stride < row {
        return Err(ImageError::Decode(format!(
            "plane {plane}: a stride of {stride} bytes is under its rows' {row}"
        )));
    }
    let need = (rows - 1)
        .checked_mul(stride)
        .and_then(|n| n.checked_add(row))
        .ok_or_else(|| ImageError::Decode(format!("plane {plane} is too large")))?;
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
    /// BT.601 until [`color_space`](Self::color_space) says otherwise (and
    /// SDR, BT.709, until [`transfer`](Self::transfer) and
    /// [`primaries`](Self::primaries) do).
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
            color: YuvColor::default(),
            version: AtomicU64::new(0),
            inner: Mutex::new(Inner { planes, rgba: None }),
        }
    }

    /// The color space its values are in (the default: full range BT.601;
    /// video is mostly limited range BT.709, or BT.601 at standard
    /// definition).
    pub fn color_space(mut self, color: YuvColorSpace) -> YuvImage {
        self.color.space = color;
        self
    }

    /// How its R′G′B′ encode light (the default: SDR, drawn as they are).
    /// A PQ or HLG picture (an HDR stream's: H.273 transfer
    /// characteristics 16 and 18) is tone mapped to the SDR range as it's
    /// drawn.
    pub fn transfer(mut self, transfer: YuvTransfer) -> YuvImage {
        self.color.transfer = transfer;
        self
    }

    /// The primaries its R′G′B′ are relative to (the default: BT.709's,
    /// drawn as they are). BT.2020's (H.273 colour primaries 9) are mapped
    /// to BT.709's as it's drawn.
    pub fn primaries(mut self, primaries: YuvPrimaries) -> YuvImage {
        self.color.primaries = primaries;
        self
    }

    /// The brightest light a PQ picture holds, in cd/m²: its stream's
    /// content light level (HDR10's MaxCLL), else its mastering display's
    /// peak luminance. Its tone curve takes that to white, so a picture
    /// mastered dimmer than 1000 cd/m² keeps more of its highlights and a
    /// brighter one compresses them more. Not given (or 0), a nominal 1000
    /// cd/m². An HLG picture is mapped from its nominal display's 1000
    /// cd/m² whatever it says; an SDR one ignores it.
    pub fn peak_luminance(mut self, nits: u16) -> YuvImage {
        self.color.peak = nits;
        self
    }

    /// Its whole color: the color space, transfer, primaries and peak.
    #[cfg(any(test, all(feature = "video", not(target_arch = "wasm32"))))]
    pub(crate) fn with_color(mut self, color: YuvColor) -> YuvImage {
        self.color = color;
        self
    }

    /// Say its peak luminance once made (a stream's, learned as it plays):
    /// for a picture nothing else holds yet.
    pub(crate) fn set_peak_luminance(&mut self, nits: u16) {
        self.color.peak = nits;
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
        self.color.space
    }

    /// How its R′G′B′ encode light ([`transfer`](Self::transfer)).
    pub fn yuv_transfer(&self) -> YuvTransfer {
        self.color.transfer
    }

    /// The primaries its R′G′B′ are relative to
    /// ([`primaries`](Self::primaries)).
    pub fn yuv_primaries(&self) -> YuvPrimaries {
        self.color.primaries
    }

    /// The brightest light it holds, in cd/m², where given
    /// ([`peak_luminance`](Self::peak_luminance)).
    pub fn yuv_peak_luminance(&self) -> Option<u16> {
        (self.color.peak > 0).then_some(self.color.peak)
    }

    /// Its color space, transfer and primaries: what a renderer converts it
    /// with.
    pub(crate) fn yuv_color(&self) -> YuvColor {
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
        check_planes(self.format, self.size, planes)?;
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
        if self.size.pixel_count() == 0 {
            return;
        }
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
        // When no renderer or snapshot holds the previous frame, reuse
        // its pixel buffer. Weak references to that frame expire as usual.
        let mut out = inner
            .rgba
            .take()
            .and_then(|(_, pm)| Arc::try_unwrap(pm).ok())
            .unwrap_or_else(|| Pixmap::new(self.size));
        let mut planes = [(&[][..], 0); 3];
        for (dst, src) in planes.iter_mut().zip(&inner.planes) {
            *dst = (&src.data, src.stride);
        }
        convert(&mut out, self.format, &planes, self.color);
        let pm = Arc::new(out);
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

    /// Whether its samples are 10-bit ones (two bytes each): a GPU renderer
    /// uploads them as half floats ([`YuvRead::copy_half`]) where it can.
    #[allow(dead_code)] // for the GPU executors built in
    pub(crate) fn deep(&self) -> bool {
        self.format.bytes_per_sample() == 2
    }

    /// The textures the GPU renderers draw it from, one a plane: each one's
    /// width and height and its channels (1, or 2 for interleaved chroma),
    /// 8 bits each (or 16, half floats, for a [`deep`](Self::deep) one's
    /// planes uploaded whole).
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

    /// Plane `plane` of a 10-bit picture as a half-float texture holds it:
    /// each sample's code as a half float (little-endian), rows packed.
    pub(crate) fn packed_half(&self, plane: usize) -> Vec<u8> {
        let f = self.image.format;
        let s = f.plane_size(plane, self.image.size);
        let row = s.width as usize * f.channels(plane) as usize * 2;
        let mut out = vec![0u8; row * s.height as usize];
        self.copy_half(plane, &mut out, row);
        out
    }

    /// Plane `plane` of a 10-bit picture into `dst` as half floats (each
    /// sample's code, exactly; little-endian), its rows `pitch` bytes apart
    /// (at least a row's, `width * channels * 2`). An 8-bit picture's
    /// samples are taken as 10-bit codes four times theirs.
    pub(crate) fn copy_half(&self, plane: usize, dst: &mut [u8], pitch: usize) {
        let f = self.image.format;
        let size = self.image.size;
        let p = &self.inner.planes[plane];
        let rows = f.plane_size(plane, size).height as usize;
        let row = f.row_bytes(plane, size);
        let samples = row / f.bytes_per_sample();
        for r in 0..rows {
            let src = &p.data[r * p.stride..r * p.stride + row];
            let out = &mut dst[r * pitch..r * pitch + samples * 2];
            let out = out.as_chunks_mut::<2>().0;
            if f.bytes_per_sample() == 1 {
                for (o, &s) in out.iter_mut().zip(src) {
                    *o = HALF[usize::from(s) << 2].to_le_bytes();
                }
            } else {
                for (o, s) in out.iter_mut().zip(src.as_chunks::<2>().0) {
                    *o = HALF[usize::from(f.code(*s))].to_le_bytes();
                }
            }
        }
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

/// A color space's matrix in 16.16 fixed point, for 8- or 10-bit samples'
/// codes: the rows of [`YuvColorSpace::matrix`] (luma's weight the same in
/// each, red without Cb, blue without Cr; over 4 for 10-bit codes, which
/// are four times the 8-bit values), their offsets scaled to 0–255 with
/// half a step added to round.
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
    fn of(color: YuvColorSpace, ten_bit: bool) -> Coefficients {
        let m = color.matrix();
        let per_code = if ten_bit { 0.25 } else { 1.0 };
        let fixed = |v: f32| (f64::from(v) * per_code * 65536.0).round() as i32;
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
    fn rgba(&self, y: i32, cb: i32, cr: i32) -> [u8; 4] {
        let l = self.ys * y;
        let c = |x: i32| (x >> 16).clamp(0, 255) as u8;
        [
            c(l + self.rv * cr + self.off[0]),
            c(l + self.gu * cb + self.gv * cr + self.off[1]),
            c(l + self.bu * cb + self.off[2]),
            255,
        ]
    }
}

impl Pixmap {
    /// Convert borrowed 4:2:0 planes to an opaque RGBA image in one pass.
    /// Supply (bytes, row stride in bytes) for each plane in `format` order.
    /// Rows may be padded. The last row need only contain its samples.
    ///
    /// Use this for a single SDR frame. For repeated updates, GPU drawing
    /// or tone mapping, use [`YuvImage`].
    ///
    /// ```
    /// use stipple::geometry::PhysicalSize;
    /// use stipple::render::{Pixmap, YuvFormat, external::YuvColorSpace};
    ///
    /// let y = [16, 235];
    /// let uv = [128, 128];
    /// let pixels = Pixmap::from_yuv_planes(
    ///     YuvFormat::Nv12, PhysicalSize::new(2, 1),
    ///     &[(&y, 2), (&uv, 2)], YuvColorSpace::Bt709Limited,
    /// ).unwrap();
    /// assert_eq!(pixels.pixel(1, 0), Some([255; 4]));
    /// ```
    pub fn from_yuv_planes(
        format: YuvFormat,
        size: PhysicalSize,
        planes: &[(&[u8], usize)],
        space: YuvColorSpace,
    ) -> Result<Self, ImageError> {
        check_planes(format, size, planes)?;
        let mut out = Self::new(size);
        convert(&mut out, format, planes, space.into());
        Ok(out)
    }

    /// Replace this pixmap's pixels with a frame of the same size,
    /// keeping its allocation. Plane order and strides are the same as
    /// for [`Self::from_yuv_planes`]. An invalid plane returns an error
    /// and leaves the entire pixmap unchanged.
    pub fn write_yuv_planes(
        &mut self,
        format: YuvFormat,
        planes: &[(&[u8], usize)],
        space: YuvColorSpace,
    ) -> Result<(), ImageError> {
        check_planes(format, self.size(), planes)?;
        convert(self, format, planes, space.into());
        Ok(())
    }

    pub(crate) fn from_external_yuv(
        format: YuvFormat,
        size: PhysicalSize,
        planes: &[(&[u8], usize)],
        color: YuvColor,
    ) -> Result<Self, ImageError> {
        check_planes(format, size, planes)?;
        let mut out = Self::new(size);
        // External camera images have always rounded full-range BT.601
        // exactly like camera previews. Keep that convention for NV12.
        if format == YuvFormat::Nv12 && color.plain() && color.space == YuvColorSpace::Bt601Full {
            draw_rows(&mut out, format, planes, |y, cb, cr| {
                let [r, g, b] = crate::camera::yuv_to_rgb(y as u8, cb as u8, cr as u8);
                [r, g, b, 255]
            });
        } else {
            convert(&mut out, format, planes, color);
        }
        Ok(out)
    }
}

fn check_planes(
    format: YuvFormat,
    size: PhysicalSize,
    planes: &[(&[u8], usize)],
) -> Result<(), ImageError> {
    if planes.len() < format.planes() {
        return Err(ImageError::Decode(format!(
            "{format:?} has {} planes, {} given",
            format.planes(),
            planes.len()
        )));
    }
    for (i, &plane) in planes.iter().take(format.planes()).enumerate() {
        check_plane(format, size, i, plane)?;
    }
    Ok(())
}

/// Read codes directly from the decoder's rows. The plane strides and
/// origins needn't be aligned, even for 16-bit storage.
fn convert(out: &mut Pixmap, format: YuvFormat, planes: &[(&[u8], usize)], color: YuvColor) {
    let ten_bit = format.bytes_per_sample() == 2;
    if color.plain() {
        let m = Coefficients::of(color.space, ten_bit);
        draw_rows(out, format, planes, |y, cb, cr| {
            m.rgba(i32::from(y), i32::from(cb), i32::from(cr))
        });
    } else {
        let m = color.mapper(if ten_bit {
            HALF_CODE_SCALE
        } else {
            1.0 / 255.0
        });
        draw_rows(out, format, planes, |y, cb, cr| {
            let [r, g, b] = m.rgb(f32::from(y), f32::from(cb), f32::from(cr));
            [r, g, b, 255]
        });
    }
}

fn draw_rows(
    out: &mut Pixmap,
    format: YuvFormat,
    planes: &[(&[u8], usize)],
    rgba: impl Fn(u16, u16, u16) -> [u8; 4],
) {
    let size = out.size();
    if size.pixel_count() == 0 {
        return;
    }
    let row = |plane: usize, r: usize| {
        let (data, stride) = planes[plane];
        &data[r * stride..][..format.row_bytes(plane, size)]
    };
    for (r, dst) in out
        .as_bytes_mut()
        .chunks_exact_mut(size.width as usize * 4)
        .enumerate()
    {
        let luma = row(0, r);
        let u = row(1, r / 2);
        match format {
            YuvFormat::I420 => {
                let v = row(2, r / 2);
                pairs(
                    dst,
                    |x| u16::from(luma[x]),
                    |x| (u16::from(u[x]), u16::from(v[x])),
                    &rgba,
                );
            }
            YuvFormat::Nv12 => {
                let uv = u.as_chunks::<2>().0;
                pairs(
                    dst,
                    |x| u16::from(luma[x]),
                    |x| (u16::from(uv[x][0]), u16::from(uv[x][1])),
                    &rgba,
                );
            }
            YuvFormat::I010 => {
                let y = luma.as_chunks::<2>().0;
                let cb = u.as_chunks::<2>().0;
                let cr = row(2, r / 2).as_chunks::<2>().0;
                let code = |s| YuvFormat::I010.code(s);
                pairs(dst, |x| code(y[x]), |x| (code(cb[x]), code(cr[x])), &rgba);
            }
            YuvFormat::P010 => {
                let y = luma.as_chunks::<2>().0;
                let uv = u.as_chunks::<2>().0.as_chunks::<2>().0;
                let code = |s| YuvFormat::P010.code(s);
                pairs(
                    dst,
                    |x| code(y[x]),
                    |x| (code(uv[x][0]), code(uv[x][1])),
                    &rgba,
                );
            }
        }
    }
}

/// One chroma pair for two adjacent luma samples. Only the last
/// column needs a separate path when a picture is odd in width.
#[inline(always)]
fn pairs(
    dst: &mut [u8],
    luma: impl Fn(usize) -> u16,
    chroma: impl Fn(usize) -> (u16, u16),
    rgba: impl Fn(u16, u16, u16) -> [u8; 4],
) {
    let (pairs, tail) = dst.as_chunks_mut::<4>().0.as_chunks_mut::<2>();
    for (x, px) in pairs.iter_mut().enumerate() {
        let (u, v) = chroma(x);
        px[0] = rgba(luma(2 * x), u, v);
        px[1] = rgba(luma(2 * x + 1), u, v);
    }
    if let [last] = tail {
        let (u, v) = chroma(pairs.len());
        *last = rgba(luma(2 * pairs.len()), u, v);
    }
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
            let m = Coefficients::of(color, false);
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
                let fixed = m.rgba(i32::from(y), i32::from(cb), i32::from(cr));
                for c in 0..3 {
                    assert!(
                        fixed[c].abs_diff(float[c]) <= 1,
                        "{color:?} {y} {cb} {cr}: {fixed:?} vs {float:?}"
                    );
                }
            }
            // 10-bit codes: the matrix at a code over 1020 (four times the
            // 8-bit value over 255), as the shaders take half-float codes.
            let m = Coefficients::of(color, true);
            for (y, cb, cr) in [
                (64u16, 512u16, 512u16),
                (325, 361, 960),
                (803, 121, 358),
                (1023, 0, 1023),
                (507, 509, 515),
            ] {
                let float = YuvColor::from(color).rows(HALF_CODE_SCALE);
                let float = [0, 1, 2].map(|r| {
                    let m = &float[r * 4..r * 4 + 4];
                    let c =
                        m[0] * f32::from(y) + m[1] * f32::from(cb) + m[2] * f32::from(cr) + m[3];
                    (c * 255.0).round().clamp(0.0, 255.0) as u8
                });
                let fixed = m.rgba(i32::from(y), i32::from(cb), i32::from(cr));
                for c in 0..3 {
                    assert!(
                        fixed[c].abs_diff(float[c]) <= 1,
                        "{color:?} 10-bit {y} {cb} {cr}: {fixed:?} vs {float:?}"
                    );
                }
            }
        }
    }

    /// 10-bit samples convert at their own depth, not narrowed to 8 bits
    /// first: a gray ramp one code a step (four to an 8-bit value) comes
    /// out as the matrix gives each code, in I010's and P010's layouts.
    #[test]
    fn ten_bit_samples_convert_at_full_precision() {
        let size = PhysicalSize::new(8, 2);
        let codes: Vec<u16> = (0..8).map(|i| 500 + i * 3).collect();
        for format in [YuvFormat::I010, YuvFormat::P010] {
            let at = |v: u16| {
                if format == YuvFormat::P010 {
                    (v << 6).to_le_bytes()
                } else {
                    v.to_le_bytes()
                }
            };
            let luma: Vec<u8> = codes.iter().chain(&codes).flat_map(|&v| at(v)).collect();
            let neutral = |n: usize| at(512).repeat(n);
            let planes = if format.planar() {
                vec![(luma, 16), (neutral(4), 8), (neutral(4), 8)]
            } else {
                vec![(luma, 16), (neutral(8), 16)]
            };
            let image = YuvImage::from_planes(format, size, planes)
                .unwrap()
                .color_space(YuvColorSpace::Bt709Full);
            let out = image.to_pixmap();
            for (x, &code) in codes.iter().enumerate() {
                // Full range: the code over 1020, as 8 bits.
                let want = (f32::from(code) / 1020.0 * 255.0).round() as u8;
                let got = out.pixel(x as u32, 1).unwrap();
                // (Each channel rounds on its own: a gray within 1.)
                for c in 0..3 {
                    assert!(
                        got[c].abs_diff(want) <= 1,
                        "{format:?} {code}: {got:?} vs {want}"
                    );
                }
            }
            let row: Vec<u8> = (0..8).map(|x| out.pixel(x, 0).unwrap()[0]).collect();
            assert!(row.windows(2).all(|w| w[0] <= w[1]), "{row:?}");
            assert_ne!(row[0], row[7], "{row:?}");
        }
    }

    /// A `w`×1 I010 picture of the 10-bit limited-range grays `codes`, in
    /// BT.2020 with `transfer`.
    fn hdr_grays(codes: &[u16], transfer: YuvTransfer) -> YuvImage {
        let w = codes.len();
        let luma: Vec<u8> = codes.iter().flat_map(|v| v.to_le_bytes()).collect();
        let cw = w.div_ceil(2);
        let neutral = 512u16.to_le_bytes().repeat(cw);
        YuvImage::from_planes(
            YuvFormat::I010,
            PhysicalSize::new(w as u32, 1),
            vec![(luma, w * 2), (neutral.clone(), cw * 2), (neutral, cw * 2)],
        )
        .unwrap()
        .color_space(YuvColorSpace::Bt2020Limited)
        .transfer(transfer)
        .primaries(YuvPrimaries::Bt2020)
    }

    /// The 10-bit limited-range code of R′G′B′ gray `e`.
    fn gray_code(e: f64) -> u16 {
        (64.0 + 876.0 * e).round() as u16
    }

    /// A PQ picture drawn by the software renderer: its grays where the
    /// steps put them (sRGB of their light over 203 cd/m², SDR white,
    /// below the tone curve's knee, about 88 cd/m²; tone mapped above it,
    /// 100 cd/m² by less than a step), its peak white.
    #[test]
    fn a_pq_picture_is_tone_mapped_to_srgb() {
        use crate::geometry::{Rect, ScaleFactor, Size};
        use crate::render::{Scene, SoftwareRenderer};
        // 0.1, 10 and 100 cd/m², SDR white (203), 1000 (the peak), 10000.
        let codes = [
            gray_code(0.062_337),
            gray_code(0.299_699),
            gray_code(0.508_078),
            gray_code(0.580_689),
            gray_code(0.751_827),
            1023,
        ];
        let image = Arc::new(hdr_grays(&codes, YuvTransfer::Pq));
        assert_eq!(image.yuv_transfer(), YuvTransfer::Pq);
        assert_eq!(image.yuv_primaries(), YuvPrimaries::Bt2020);
        let mut scene = Scene::new(Size::new(6.0, 1.0));
        scene.draw_yuv_image(Rect::from_xywh(0.0, 0.0, 6.0, 1.0), &image);
        let out = SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY);
        let srgb = |l: f64| {
            let c = if l <= 0.003_130_8 {
                l * 12.92
            } else {
                1.055 * l.powf(1.0 / 2.4) - 0.055
            };
            (c * 255.0).round() as u8
        };
        // Below the knee light is as it was: nits over 203 (100 cd/m², just
        // over it, comes to 99.4: the same 8-bit value).
        let want = [
            srgb(0.1 / 203.0),
            srgb(10.0 / 203.0),
            srgb(99.36 / 203.0),
            // SDR white, through BT.2390's spline: 78% of white.
            srgb(0.7835),
            255,
            255,
        ];
        for (x, w) in want.into_iter().enumerate() {
            let p = out.pixel(x as u32, 0).unwrap();
            for c in 0..3 {
                assert!(p[c].abs_diff(w) <= 2, "{x}: {p:?} vs {w}");
            }
        }
        // As SDR (the default) the same codes are drawn as they are.
        let sdr = hdr_grays(&codes, YuvTransfer::Sdr).primaries(YuvPrimaries::Bt709);
        let px = sdr.to_pixmap();
        assert_eq!(px.pixel(2, 0).unwrap()[0], 130, "0.508 as it is");
    }

    /// A PQ picture tone mapped from the peak its stream says: its light
    /// up to the knee as it is whatever the peak, the rest compressed less
    /// from a dimmer peak and more from a brighter one (400 cd/m² is white
    /// from a 400 cd/m² peak, a little under from the nominal 1000's, well
    /// under from 4000's); the picture says the peak it was given.
    #[test]
    fn a_pq_picture_is_tone_mapped_from_its_peak() {
        // 400 cd/m², SDR white (203), 10 cd/m².
        let codes = [gray_code(0.652_579), gray_code(0.580_689), gray_code(0.3)];
        let grays = |peak: u16| {
            let image = hdr_grays(&codes, YuvTransfer::Pq).peak_luminance(peak);
            let px = image.to_pixmap();
            (
                image.yuv_peak_luminance(),
                [0, 1, 2].map(|x| px.pixel(x, 0).unwrap()),
            )
        };
        for (peak, said, want) in [
            (0, None, [250, 229, 63]),
            (1000, Some(1000), [250, 229, 63]),
            (400, Some(400), [255, 244, 63]),
            (4000, Some(4000), [232, 208, 63]),
        ] {
            let (says, px) = grays(peak);
            assert_eq!(says, said);
            for (p, w) in px.into_iter().zip(want) {
                for c in &p[..3] {
                    assert!(c.abs_diff(w) <= 2, "{peak}: {px:?} vs {want:?}");
                }
            }
        }
        // HLG's curve is its display's: the peak it says changes nothing.
        let hlg = |peak| {
            hdr_grays(&codes, YuvTransfer::Hlg)
                .peak_luminance(peak)
                .to_pixmap()
        };
        assert_eq!(hlg(0).as_bytes(), hlg(400).as_bytes());
    }

    /// An HLG picture: its reference white (75%) is SDR white on the
    /// nominal 1000 cd/m² display, tone mapped as PQ's is; its 50% is a
    /// twelfth of the peak's scene light, 50.7 cd/m², and its peak white.
    #[test]
    fn an_hlg_picture_is_tone_mapped_to_srgb() {
        let codes = [gray_code(0.5), gray_code(0.75), gray_code(1.0)];
        let out = hdr_grays(&codes, YuvTransfer::Hlg).to_pixmap();
        let srgb = |l: f64| ((1.055 * l.powf(1.0 / 2.4) - 0.055) * 255.0).round() as u8;
        let half = 1000.0 * (1.0f64 / 12.0).powf(1.2) / 203.0;
        let want = [srgb(half), srgb(0.7835), 255];
        for (x, w) in want.into_iter().enumerate() {
            let p = out.pixel(x as u32, 0).unwrap();
            assert!(p[0].abs_diff(w) <= 2, "{x}: {p:?} vs {w}");
        }
    }

    /// A wide-gamut SDR picture: BT.2020's grays stay as they are, and a
    /// color is mapped to BT.709's primaries (its saturation as BT.709
    /// shows it, more than drawn as BT.709's would be); an SDR BT.709
    /// picture says so and converts as it always did.
    #[test]
    fn bt2020_primaries_are_mapped_to_bt709() {
        let one = |rgb: [u8; 3], primaries| {
            let image = YuvImage::from_planes(YuvFormat::I420, PhysicalSize::new(1, 1), {
                let [y, cb, cr] = encode(YuvColorSpace::Bt2020Limited, rgb);
                vec![(vec![y], 1), (vec![cb], 1), (vec![cr], 1)]
            })
            .unwrap()
            .color_space(YuvColorSpace::Bt2020Limited)
            .primaries(primaries);
            image.to_pixmap().pixel(0, 0).unwrap()
        };
        let gray = one([128, 128, 128], YuvPrimaries::Bt2020);
        for c in 0..3 {
            assert!(gray[c].abs_diff(128) <= 1, "{gray:?}");
        }
        // BT.2020's (200, 120, 40): more saturated once in BT.709's.
        let wide = one([200, 120, 40], YuvPrimaries::Bt2020);
        let plain = one([200, 120, 40], YuvPrimaries::Bt709);
        assert!(
            plain[0].abs_diff(200) <= 3 && plain[2].abs_diff(40) <= 3,
            "{plain:?}"
        );
        assert!(
            wide[0] > plain[0] && wide[2] < plain[2],
            "{wide:?} vs {plain:?}"
        );
        let default = YuvImage::new(YuvFormat::I420, PhysicalSize::new(1, 1));
        assert_eq!(default.yuv_transfer(), YuvTransfer::Sdr);
        assert_eq!(default.yuv_primaries(), YuvPrimaries::Bt709);
        assert!(default.yuv_color().plain());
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
        for format in [
            YuvFormat::I420,
            YuvFormat::Nv12,
            YuvFormat::I010,
            YuvFormat::P010,
        ] {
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
            let borrowed =
                Pixmap::from_yuv_planes(format, image.size(), &refs, image.yuv_color_space())
                    .unwrap();
            assert_eq!(borrowed, *want, "{format:?} borrowed");
            copy.write(&refs).unwrap();
            assert_eq!(copy.stride(0), format.row_bytes(0, image.size()));
            assert_eq!(*copy.to_pixmap(), *want, "{format:?} written");
        }
        // The last column and row take the chroma of the block they're in.
        let m = Coefficients::of(YuvColorSpace::Bt709Limited, false);
        assert_eq!(want.pixel(4, 0), Some(m.rgba(90, 240, 110)));
        assert_eq!(want.pixel(0, 2), Some(m.rgba(200, 90, 240)));
        assert_eq!(want.pixel(3, 1), Some(m.rgba(80, 128, 128)));
    }

    #[test]
    fn borrowed_rows_need_no_alignment_or_padding_after_the_last_sample() {
        // Three 10-bit luma samples per row, separated by one byte
        // of padding. No padding at the end of either plane.
        let y = [0, 16, 0, 235, 0, 16, 42, 0, 235, 0, 16, 0, 235];
        let uv = [0, 128, 0, 128, 0, 128, 0, 128];
        let size = PhysicalSize::new(3, 2);
        let convert = |planes: &[(&[u8], usize)]| {
            Pixmap::from_yuv_planes(YuvFormat::P010, size, planes, YuvColorSpace::Bt709Limited)
        };
        let pm = convert(&[(&y, 7), (&uv, 9)]).unwrap();
        for i in 0..6 {
            let l = if i % 2 == 0 { 0 } else { 255 };
            assert_eq!(pm.pixel(i % 3, i / 3), Some([l, l, l, 255]));
        }
        assert!(convert(&[(&y, 7)]).is_err());
        assert!(convert(&[(&y, 7), (&uv[..7], 9)]).is_err());
        assert!(convert(&[(&y, 5), (&uv, 9)]).is_err());
        assert!(convert(&[(&y, usize::MAX), (&uv, 9)]).is_err());
    }

    #[test]
    fn empty_and_oversized_yuv_images_are_checked_before_reading_rows() {
        let format = YuvFormat::Nv12;
        let space = YuvColorSpace::Bt601Full;
        let planes: &[(&[u8], usize)] = &[(&[], usize::MAX), (&[], usize::MAX)];
        for size in [PhysicalSize::new(0, 3), PhysicalSize::new(4, 0)] {
            let pm = Pixmap::from_yuv_planes(format, size, planes, space).unwrap();
            assert_eq!(pm.size(), size);
            assert!(pm.as_bytes().is_empty());
            let image = YuvImage::new(format, size);
            image.write(planes).unwrap();
            assert_eq!(pm, *image.to_pixmap());
        }
        let huge = PhysicalSize::new(u32::MAX, u32::MAX);
        assert!(Pixmap::from_yuv_planes(format, huge, planes, space).is_err());
    }

    #[test]
    fn pixmap_updates_reuse_storage_and_preserve_snapshots() {
        let size = PhysicalSize::new(2, 1);
        let format = YuvFormat::Nv12;
        let space = YuvColorSpace::Bt709Limited;
        let mut pm = Pixmap::new(size);
        let storage = pm.as_bytes().as_ptr();
        pm.write_yuv_planes(format, &[(&[16, 235], 2), (&[128; 2], 2)], space)
            .unwrap();
        assert_eq!(pm.as_bytes().as_ptr(), storage);
        let prev = pm.clone();
        assert!(
            pm.write_yuv_planes(format, &[(&[235; 2], 2), (&[128], 2)], space)
                .is_err()
        );
        assert_eq!(pm, prev);

        let image = YuvImage::new(format, size).color_space(space);
        let original = image.to_pixmap();
        image.write_plane(0, &[16, 235], 2).unwrap();
        let next = image.to_pixmap();
        assert_eq!(*next, prev);
        assert_eq!(original.pixel(1, 0), Some([0, 0, 0, 255]));
        let storage = next.as_bytes().as_ptr();
        drop(next);
        image.write_plane(0, &[235; 2], 2).unwrap();
        let updated = image.to_pixmap();
        assert_eq!(updated.as_bytes().as_ptr(), storage);
        assert_eq!(updated.pixel(0, 0), Some([255; 4]));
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
        assert!(!i420.deep() && image.deep());
        // Packed planes are lent as they are.
        let packed = YuvImage::new(YuvFormat::I420, PhysicalSize::new(4, 2));
        assert!(matches!(packed.read().packed8(0), Cow::Borrowed(_)));
        assert!(matches!(i420.read().packed8(0), Cow::Owned(_)));
    }

    /// 10-bit planes go up as half floats of their codes, exactly: P010's
    /// and I010's alike, rows packed (or `pitch` apart).
    #[test]
    fn ten_bit_planes_go_to_the_gpu_as_half_floats() {
        let half = |b: &[u8]| -> Vec<f32> {
            b.as_chunks::<2>()
                .0
                .iter()
                .map(|h| {
                    let h = u16::from_le_bytes(*h);
                    let (e, m) = (i32::from(h >> 10), f32::from(h & 0x3ff));
                    if e == 0 {
                        m / 1024.0 / 16384.0
                    } else {
                        (1.0 + m / 1024.0) * 2f32.powi(e - 15)
                    }
                })
                .collect()
        };
        for format in [YuvFormat::P010, YuvFormat::I010] {
            let image = quadrants(format);
            let read = image.read();
            let y = read.packed_half(0);
            assert_eq!(y.len(), 5 * 3 * 2);
            assert_eq!(
                half(&y[..10]),
                [200.0, 240.0, 280.0, 320.0, 360.0],
                "{format:?}"
            );
            let c = half(&read.packed_half(1));
            if format.planar() {
                assert_eq!(&c[..3], &[360.0, 512.0, 960.0]);
            } else {
                assert_eq!(&c[..6], &[360.0, 960.0, 512.0, 512.0, 960.0, 440.0]);
            }
            let mut wide = vec![0xffu8; 3 * 16];
            read.copy_half(0, &mut wide, 16);
            assert_eq!(half(&wide[16..26]), [200.0, 240.0, 280.0, 320.0, 360.0]);
            assert_eq!(&wide[26..32], &[0xff; 6], "past a row: untouched");
        }
        // Every code, exactly.
        for code in 0..1024u16 {
            let h = HALF[usize::from(code)].to_le_bytes();
            assert_eq!(half(&h), [f32::from(code)], "{code}");
        }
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
