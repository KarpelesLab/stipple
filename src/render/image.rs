//! Images: decoding bitmaps into a [`Pixmap`], converting to and from
//! `oxideav` frames, rasterizing SVG documents, and the fit math for drawing
//! either into a box.
//!
//! All decoding goes through the `oxideav` stack: bitmaps through the
//! `oxideav-image` gateway over a format registry (see [`image_formats`]), SVG
//! through `oxideav-svg`. Bitmaps decode once ([`Pixmap::decode`]) and are
//! shared by [`Arc`]. An [`Svg`] stays vector: it is rasterized at the physical
//! size it is shown at (so it is sharp at any scale) and the last raster is
//! cached. Both are drawn through [`Scene::draw_image_source`], which places
//! them per an [`ImageFit`].

use crate::geometry::{PhysicalSize, Rect, Size};
use crate::render::{Pixmap, Scene, YuvImage};
use oxideav_core::{PixelFormat, RuntimeContext, VectorFrame, VideoFrame, VideoPlane, ViewBox};
use oxideav_image::OpenOptions;
use oxideav_raster::{AspectRatioAlign, MeetOrSlice, PreserveAspectRatio, Renderer};
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};

/// Why an image couldn't be loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageError {
    /// The bytes aren't a format any registered `oxideav` crate recognizes.
    UnknownFormat,
    /// The format was recognized but the data is malformed or unsupported, or
    /// a frame couldn't be converted to RGBA.
    Decode(String),
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImageError::UnknownFormat => f.write_str("unrecognized image format"),
            ImageError::Decode(e) => write!(f, "image decode failed: {e}"),
        }
    }
}

impl std::error::Error for ImageError {}

impl From<oxideav_image::ImageError> for ImageError {
    fn from(e: oxideav_image::ImageError) -> Self {
        match e {
            oxideav_image::ImageError::UnknownFormat(_) => ImageError::UnknownFormat,
            e => ImageError::Decode(e.to_string()),
        }
    }
}

/// The `oxideav` format registry [`Pixmap::decode`] uses: PNG / APNG
/// (`oxideav-png`), JPEG (`oxideav-mjpeg`), GIF (`oxideav-gif`), WebP
/// (`oxideav-webp`) and BMP (`oxideav-bmp`). Built once, on first use.
///
/// To decode other formats the stack supports (HEIF, AVIF, TIFF, …), build your
/// own [`RuntimeContext`], register those crates into it, and call
/// [`Pixmap::decode_with`].
pub fn image_formats() -> &'static RuntimeContext {
    static FORMATS: OnceLock<RuntimeContext> = OnceLock::new();
    FORMATS.get_or_init(|| {
        let mut ctx = RuntimeContext::new();
        oxideav_png::register(&mut ctx);
        oxideav_mjpeg::register(&mut ctx);
        oxideav_gif::register(&mut ctx);
        oxideav_webp::register(&mut ctx);
        oxideav_bmp::register(&mut ctx);
        ctx
    })
}

/// Row bytes and packed length. The final row needs no padding.
fn rgba_layout(frame: &VideoFrame, size: PhysicalSize) -> Result<(usize, usize), ImageError> {
    let [plane] = frame.image_planes() else {
        return Err(ImageError::Decode("expected one RGBA plane".into()));
    };
    let invalid = || ImageError::Decode("invalid RGBA plane dimensions or stride".into());
    let row = (size.width as usize).checked_mul(4).ok_or_else(invalid)?;
    let rows = size.height as usize;
    if row == 0 || rows == 0 {
        return Ok((row, 0));
    }
    let need = (rows - 1)
        .checked_mul(plane.stride)
        .and_then(|offset| offset.checked_add(row))
        .ok_or_else(invalid)?;
    if plane.stride < row || plane.data.len() < need {
        return Err(invalid());
    }
    Ok((row, row * rows))
}

impl Pixmap {
    /// Decode an image file held in memory into a straight-alpha RGBA pixmap,
    /// sniffing the format through the `oxideav` registry (see
    /// [`image_formats`] for the formats). Animated formats yield their first
    /// frame. Use [`AnimatedImage`](super::AnimatedImage) for playback.
    /// Images without alpha decode fully opaque. The file's EXIF
    /// orientation is applied when present. For stored coordinates,
    /// see [`Self::decode_unoriented`].
    ///
    /// ```
    /// # use stipple::render::{ImageError, Pixmap};
    /// assert_eq!(Pixmap::decode(b"not an image"), Err(ImageError::UnknownFormat));
    /// ```
    pub fn decode(bytes: &[u8]) -> Result<Pixmap, ImageError> {
        Self::decode_with(image_formats(), bytes)
    }

    /// [`decode`](Pixmap::decode) through a caller-built `oxideav` registry, for
    /// formats beyond the built-in set.
    pub fn decode_with(formats: &RuntimeContext, bytes: &[u8]) -> Result<Pixmap, ImageError> {
        Self::decode_primary(formats, bytes, OpenOptions::new())
    }

    /// Decode the first picture with its original pixel order, ignoring
    /// EXIF orientation. Useful for working in stored coordinates or
    /// when the app already rotates and mirrors the image itself.
    pub fn decode_unoriented(bytes: &[u8]) -> Result<Self, ImageError> {
        let options = OpenOptions::new().with_max_frames(1);
        let file = oxideav_image::decode_bytes_with(image_formats(), bytes, &options)?;
        Self::from_stored_pixels(file.into_primary())
    }

    /// Decode only the first picture as in [`Self::decode`], rejecting
    /// an image larger than `max_pixels` (width times height).
    pub fn decode_limited(bytes: &[u8], max_pixels: u64) -> Result<Self, ImageError> {
        Self::decode_primary(
            image_formats(),
            bytes,
            OpenOptions::new().with_max_pixels(max_pixels),
        )
    }

    fn decode_primary(
        formats: &RuntimeContext,
        bytes: &[u8],
        options: OpenOptions,
    ) -> Result<Self, ImageError> {
        let file = oxideav_image::decode_bytes_with(formats, bytes, &options.with_max_frames(1))?;
        Self::from_decoded(file.into_primary())
    }

    pub(super) fn from_decoded(image: oxideav_image::Image) -> Result<Self, ImageError> {
        let orientation = super::orientation::Orientation::from_exif(image.exif());
        Ok(orientation.apply(Self::from_stored_pixels(image)?))
    }

    fn from_stored_pixels(image: oxideav_image::Image) -> Result<Self, ImageError> {
        if image.format() == PixelFormat::Rgba {
            let size = PhysicalSize::new(image.width(), image.height());
            Self::from_owned_video_frame(image.into_video_frame().0, size, PixelFormat::Rgba)
        } else {
            // The original image carries colour and palette metadata.
            Self::from_oxideav_image(&image)
        }
    }

    /// Convert a decoded `oxideav-image` picture (any pixel layout the stack
    /// converts from) to RGBA. This pixel conversion keeps the stored
    /// coordinates regardless of EXIF orientation.
    pub fn from_oxideav_image(image: &oxideav_image::Image) -> Result<Pixmap, ImageError> {
        let (w, h) = (image.width(), image.height());
        let data = image.to_rgba8()?;
        if data.len() != w as usize * h as usize * 4 {
            return Err(ImageError::Decode("converted buffer size mismatch".into()));
        }
        Ok(Pixmap::from_rgba8(PhysicalSize::new(w, h), data))
    }

    /// Convert an `oxideav` [`VideoFrame`] of `size` pixels in `format` to an
    /// RGBA pixmap. Packed RGBA is copied directly, skipping any row
    /// padding. Other layouts use `oxideav`'s pixel-format conversion
    /// (YUV, RGB, gray, palettes, 16-bit, …). Use
    /// [`Self::from_owned_video_frame`] to transfer the original buffer.
    pub fn from_video_frame(
        frame: &VideoFrame,
        size: PhysicalSize,
        format: PixelFormat,
    ) -> Result<Pixmap, ImageError> {
        if format == PixelFormat::Rgba {
            let (row, len) = rgba_layout(frame, size)?;
            let plane = &frame.planes[0];
            if row == plane.stride || len == 0 {
                return Ok(Self::from_rgba8(size, plane.data[..len].to_vec()));
            }
            let mut data = Vec::with_capacity(len);
            for line in plane.data.chunks(plane.stride).take(size.height as usize) {
                data.extend_from_slice(&line[..row]);
            }
            return Ok(Self::from_rgba8(size, data));
        }
        let image = oxideav_image::Image::from_planes(
            size.width,
            size.height,
            format,
            frame.planes.clone(),
        )?;
        Self::from_oxideav_image(&image)
    }

    /// Convert a frame you own. RGBA keeps its allocation, moving rows
    /// together in place if the decoder padded them. Other formats pass
    /// their planes to the converter without first cloning the buffers.
    ///
    /// Use [`Self::from_video_frame`] if the frame is still needed. Both
    /// methods return pixels only, dropping timestamps and metadata.
    pub fn from_owned_video_frame(
        mut frame: VideoFrame,
        size: PhysicalSize,
        format: PixelFormat,
    ) -> Result<Self, ImageError> {
        if format == PixelFormat::Rgba {
            let (row, len) = rgba_layout(&frame, size)?;
            let VideoPlane { mut data, stride } = frame.planes.swap_remove(0);
            if row != stride && len != 0 {
                for y in 1..size.height as usize {
                    data.copy_within(y * stride..y * stride + row, y * row);
                }
            }
            data.truncate(len);
            return Ok(Self::from_rgba8(size, data));
        }
        let image =
            oxideav_image::Image::from_planes(size.width, size.height, format, frame.planes)?;
        Self::from_oxideav_image(&image)
    }

    /// Move this pixmap's storage into a packed RGBA frame without
    /// copying the pixels. As with [`Self::to_video_frame`], the returned
    /// frame has no timestamp.
    pub fn into_video_frame(self) -> VideoFrame {
        VideoFrame {
            pts: None,
            planes: vec![VideoPlane {
                stride: self.stride(),
                data: self.into_rgba8(),
            }],
        }
    }

    /// This pixmap as a single-plane packed RGBA ([`PixelFormat::Rgba`])
    /// `oxideav` [`VideoFrame`], for handing to the rest of the stack.
    pub fn to_video_frame(&self) -> VideoFrame {
        VideoFrame {
            pts: None,
            planes: vec![VideoPlane {
                stride: self.stride(),
                data: self.as_bytes().to_vec(),
            }],
        }
    }
}

/// How an image is placed in a box whose aspect ratio may differ from its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageFit {
    /// Stretch to the box exactly, ignoring the aspect ratio.
    Fill,
    /// Scale uniformly to fit inside the box, centered (letterboxed).
    #[default]
    Contain,
    /// Scale uniformly to cover the box, centered; the overflow is clipped.
    Cover,
}

impl ImageFit {
    /// Where an image of `natural` size lands when fitted into `bounds`. For
    /// [`Cover`](ImageFit::Cover) the result extends past `bounds` (the caller
    /// clips it). A degenerate natural size fills `bounds`.
    pub fn place(self, natural: Size, bounds: Rect) -> Rect {
        if natural.width <= 0.0 || natural.height <= 0.0 || self == ImageFit::Fill {
            return bounds;
        }
        let sx = bounds.width() / natural.width;
        let sy = bounds.height() / natural.height;
        let s = match self {
            ImageFit::Contain => sx.min(sy),
            _ => sx.max(sy),
        };
        let (w, h) = (natural.width * s, natural.height * s);
        Rect::from_xywh(
            bounds.min_x() + (bounds.width() - w) / 2.0,
            bounds.min_y() + (bounds.height() - h) / 2.0,
            w,
            h,
        )
    }

    fn aspect(self) -> PreserveAspectRatio {
        match self {
            ImageFit::Fill => PreserveAspectRatio {
                align: AspectRatioAlign::None,
                meet_or_slice: MeetOrSlice::Meet,
            },
            ImageFit::Contain => PreserveAspectRatio::default(),
            ImageFit::Cover => PreserveAspectRatio {
                align: AspectRatioAlign::XMidYMid,
                meet_or_slice: MeetOrSlice::Slice,
            },
        }
    }
}

/// A parsed SVG document, rasterized on demand at the size it's drawn at.
///
/// Supports the subset `oxideav-svg` parses (shapes, paths, gradients,
/// transforms, `<use>`, clip paths and masks, CSS styling). `<text>` needs a
/// font resolver installed in `oxideav-svg` and is otherwise skipped.
pub struct Svg {
    frame: VectorFrame,
    size: Size,
    /// The last raster, keyed by its physical size and fit, so repainting an
    /// unchanged layout doesn't re-rasterize.
    cache: Mutex<Option<(PhysicalSize, ImageFit, Arc<Pixmap>)>>,
}

impl fmt::Debug for Svg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Svg").field("size", &self.size).finish()
    }
}

impl Svg {
    /// Parse an SVG (or gzip-compressed `.svgz`) document.
    pub fn parse(bytes: &[u8]) -> Result<Svg, ImageError> {
        if !oxideav_svg::probe(bytes) {
            return Err(ImageError::UnknownFormat);
        }
        let doc = oxideav_svg::parse(bytes).map_err(|e| ImageError::Decode(e.to_string()))?;
        let mut frame = VectorFrame::from(doc);
        // Always map an explicit view box onto the raster canvas, so the
        // document scales to whatever size it's drawn at.
        let vb = *frame.view_box.get_or_insert(ViewBox {
            min_x: 0.0,
            min_y: 0.0,
            width: frame.width,
            height: frame.height,
        });
        // The natural size is the document's width/height (CSS px), falling
        // back to the view box when they're missing.
        let (w, h) = if frame.width > 0.0 && frame.height > 0.0 {
            (frame.width, frame.height)
        } else {
            (vb.width, vb.height)
        };
        Ok(Svg {
            frame,
            size: Size::new(w.max(0.0) as f64, h.max(0.0) as f64),
            cache: Mutex::new(None),
        })
    }

    /// The document's natural size in logical pixels (its `width`/`height`, or
    /// its view box when those are absent).
    pub fn size(&self) -> Size {
        self.size
    }

    /// Rasterize the document into a pixmap of exactly `size` physical pixels,
    /// placing it per `fit` (a transparent background shows where it doesn't
    /// cover).
    pub fn rasterize(&self, size: PhysicalSize, fit: ImageFit) -> Pixmap {
        let (w, h) = (size.width.max(1), size.height.max(1));
        let renderer = Renderer::new(w, h).with_preserve_aspect_ratio(fit.aspect());
        let video = renderer.render(&self.frame);
        let plane = &video.planes[0];
        let row = w as usize * 4;
        let mut data = Vec::with_capacity(row * h as usize);
        for y in 0..h as usize {
            data.extend_from_slice(&plane.data[y * plane.stride..y * plane.stride + row]);
        }
        Pixmap::from_rgba8(PhysicalSize::new(w, h), data)
    }

    /// [`rasterize`](Svg::rasterize), reusing the previous raster when the size
    /// and fit match.
    pub fn rasterize_cached(&self, size: PhysicalSize, fit: ImageFit) -> Arc<Pixmap> {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((s, f, pm)) = cache.as_ref()
            && *s == size
            && *f == fit
        {
            return pm.clone();
        }
        let pm = Arc::new(self.rasterize(size, fit));
        *cache = Some((size, fit, pm.clone()));
        pm
    }
}

/// What an image element shows: a decoded bitmap, an SVG document, or a
/// YUV picture an app's own video decoder writes.
///
/// Equality is identity (the same [`Arc`]), not pixels: keep the `Arc` in your
/// state (or a `static`) and hand out clones, so an unchanged view compares
/// equal and a swapped image damages its area. A YUV picture is written in
/// place, so its source also holds the [`version`](YuvImage::version) it had
/// when the source was made: a view built after a new frame was written
/// compares unequal and repaints it.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum ImageSource {
    Bitmap(Arc<Pixmap>),
    Svg(Arc<Svg>),
    /// A [`YuvImage`] as of its `version` (`ImageSource::from(&image)`
    /// takes the one it has).
    #[non_exhaustive]
    Yuv {
        image: Arc<YuvImage>,
        version: u64,
    },
}

impl PartialEq for ImageSource {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (ImageSource::Bitmap(a), ImageSource::Bitmap(b)) => Arc::ptr_eq(a, b),
            (ImageSource::Svg(a), ImageSource::Svg(b)) => Arc::ptr_eq(a, b),
            (
                ImageSource::Yuv {
                    image: a,
                    version: v,
                },
                ImageSource::Yuv {
                    image: b,
                    version: w,
                },
            ) => Arc::ptr_eq(a, b) && v == w,
            _ => false,
        }
    }
}

/// A source rectangle shared by layout, paint and CPU crop.
fn pixel_region(rect: Rect, size: PhysicalSize) -> Rect {
    let [x, y, right, bottom] = [rect.min_x(), rect.min_y(), rect.max_x(), rect.max_y()];
    if ![x, y, right, bottom].into_iter().all(f64::is_finite) {
        return Rect::ZERO;
    }
    let h = |v: f64| v.round().clamp(0.0, size.width as f64);
    let v = |v: f64| v.round().clamp(0.0, size.height as f64);
    let r = Rect::from_xywh(h(x), v(y), h(right) - h(x), v(bottom) - v(y));
    if r.is_empty() { Rect::ZERO } else { r }
}

impl Pixmap {
    /// Copy the pixels in `rect` into a new tightly packed pixmap. Edges
    /// round to whole pixels and clip to this picture. An empty or invalid
    /// rectangle yields a 0 × 0 picture. For display, [`Element::source`](crate::core::Element::source)
    /// uses the same rectangle without copying.
    pub fn crop(&self, rect: Rect) -> Self {
        let rect = pixel_region(rect, self.size());
        let size = PhysicalSize::new(rect.width() as u32, rect.height() as u32);
        let mut pixels = Vec::with_capacity(size.pixel_count() as usize * 4);
        let start = rect.min_y() as usize * self.stride() + rect.min_x() as usize * 4;
        for row in 0..size.height as usize {
            let offset = start + row * self.stride();
            pixels.extend_from_slice(&self.as_bytes()[offset..offset + size.width as usize * 4]);
        }
        Self::from_rgba8(size, pixels)
    }
}

impl ImageSource {
    pub(crate) fn pixel_region(&self, rect: Rect) -> Option<Rect> {
        match self {
            Self::Bitmap(pm) => Some(pixel_region(rect, pm.size())),
            Self::Yuv { image, .. } => Some(pixel_region(rect, image.size())),
            Self::Svg(_) => None,
        }
    }

    /// The natural size in logical pixels: one logical pixel per bitmap pixel,
    /// or the SVG's document size.
    pub fn size(&self) -> Size {
        match self {
            ImageSource::Bitmap(pm) => {
                let s = pm.size();
                Size::new(s.width as f64, s.height as f64)
            }
            ImageSource::Svg(svg) => svg.size(),
            ImageSource::Yuv { image, .. } => {
                let s = image.size();
                Size::new(s.width as f64, s.height as f64)
            }
        }
    }
}

impl ImageSource {
    /// A bitmap source from an `oxideav` [`VideoFrame`] (see
    /// [`Pixmap::from_video_frame`]). The frame is converted once, here: keep
    /// the returned source and clone it into each view build.
    pub fn from_video_frame(
        frame: &VideoFrame,
        size: PhysicalSize,
        format: PixelFormat,
    ) -> Result<ImageSource, ImageError> {
        Pixmap::from_video_frame(frame, size, format).map(|pm| ImageSource::Bitmap(Arc::new(pm)))
    }
}

impl From<&ImageSource> for ImageSource {
    fn from(source: &ImageSource) -> Self {
        source.clone()
    }
}

impl From<Arc<Pixmap>> for ImageSource {
    fn from(pm: Arc<Pixmap>) -> Self {
        ImageSource::Bitmap(pm)
    }
}

impl From<&Arc<Pixmap>> for ImageSource {
    fn from(pm: &Arc<Pixmap>) -> Self {
        ImageSource::Bitmap(pm.clone())
    }
}

impl From<Arc<YuvImage>> for ImageSource {
    fn from(image: Arc<YuvImage>) -> Self {
        let version = image.version();
        ImageSource::Yuv { image, version }
    }
}

impl From<&Arc<YuvImage>> for ImageSource {
    fn from(image: &Arc<YuvImage>) -> Self {
        ImageSource::from(image.clone())
    }
}

impl From<Arc<Svg>> for ImageSource {
    fn from(svg: Arc<Svg>) -> Self {
        ImageSource::Svg(svg)
    }
}

impl From<&Arc<Svg>> for ImageSource {
    fn from(svg: &Arc<Svg>) -> Self {
        ImageSource::Svg(svg.clone())
    }
}

impl Scene {
    /// Draw `source` into `bounds`, placed per `fit`. A bitmap is scaled into
    /// the fitted rect (clipped to `bounds` for [`ImageFit::Cover`]); an SVG is
    /// rasterized at `bounds`' physical size (see [`Scene::scale`]) so it stays
    /// sharp.
    pub fn draw_image_source(&mut self, bounds: Rect, source: &ImageSource, fit: ImageFit) {
        self.draw_image_source_rounded(bounds, source, fit, 0.0);
    }

    /// [`draw_image_source`](Self::draw_image_source) with the corners of
    /// `bounds` rounded by `radius` (logical pixels, at most half the
    /// shorter side): what of the picture lies outside the rounded box is
    /// clipped away, its edge antialiased (see
    /// [`push_round_clip`](Self::push_round_clip)). A thumbnail with rounded
    /// corners, or, with half the side of a square as the radius, a round
    /// avatar. As with CSS's `border-radius`, it's the box that is rounded:
    /// a picture letterboxed by [`ImageFit::Contain`] keeps the corners it
    /// has inside it.
    ///
    /// ```
    /// use std::sync::Arc;
    /// use stipple::geometry::{PhysicalSize, Rect, ScaleFactor, Size};
    /// use stipple::render::{ImageFit, ImageSource, Pixmap, Scene, SoftwareRenderer};
    ///
    /// let red = Arc::new(Pixmap::from_rgba8(PhysicalSize::new(1, 1), vec![255, 0, 0, 255]));
    /// let mut scene = Scene::new(Size::new(40.0, 40.0));
    /// let avatar = Rect::from_xywh(0.0, 0.0, 40.0, 40.0);
    /// scene.draw_image_source_rounded(avatar, &ImageSource::from(red), ImageFit::Cover, 20.0);
    /// let out = SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY);
    /// assert_eq!(out.pixel(20, 20), Some([255, 0, 0, 255]), "the middle");
    /// assert_eq!(out.pixel(1, 1), Some([0, 0, 0, 0]), "a corner, outside the disc");
    /// ```
    pub fn draw_image_source_rounded(
        &mut self,
        bounds: Rect,
        source: &ImageSource,
        fit: ImageFit,
        radius: f64,
    ) {
        self.draw_image_part(bounds, source, None, fit, radius);
    }

    pub(crate) fn draw_image_part(
        &mut self,
        bounds: Rect,
        source: &ImageSource,
        region: Option<Rect>,
        fit: ImageFit,
        radius: f64,
    ) {
        if bounds.is_empty() || region.is_some_and(Rect::is_empty) {
            return;
        }
        let rounded = radius > 0.0;
        let cover = fit == ImageFit::Cover && !matches!(source, ImageSource::Svg(_));
        if rounded {
            self.push_round_clip(bounds, radius);
        } else if cover {
            self.push_clip(bounds);
        }
        let dst = fit.place(region.map_or_else(|| source.size(), |r| r.size), bounds);
        let opts = crate::render::ImageOptions::new();
        match source {
            ImageSource::Bitmap(pm) => match region {
                Some(src) => self.draw_image_region(src, dst, pm, &opts),
                None => self.draw_image(dst, pm.clone()),
            },
            ImageSource::Yuv { image, .. } => match region {
                Some(src) => self.draw_yuv_image_region(src, dst, image, &opts),
                None => self.draw_yuv_image(dst, image),
            },
            ImageSource::Svg(svg) => {
                let scale = self.scale();
                let size = PhysicalSize::new(
                    (bounds.width() * scale).round().max(1.0) as u32,
                    (bounds.height() * scale).round().max(1.0) as u32,
                );
                self.draw_image(bounds, svg.rasterize_cached(size, fit));
            }
        }
        if rounded || cover {
            self.pop_clip();
        }
    }

    /// An element's background (see
    /// [`draw_background`](Self::draw_background)) in its box with corners
    /// rounded by `radius`: a plain image is clipped to the rounded box, as
    /// the element's fill is rounded; a nine-slice frame, art with corners
    /// of its own, is drawn whole.
    pub(crate) fn draw_background_rounded(
        &mut self,
        bounds: Rect,
        background: &crate::render::BackgroundImage,
        radius: f64,
    ) {
        match background {
            crate::render::BackgroundImage::Image { source, fit } if radius > 0.0 => {
                self.draw_image_source_rounded(bounds, source, *fit, radius)
            }
            _ => self.draw_background(bounds, background),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::ScaleFactor;
    use crate::render::{Color, DrawCmd, SoftwareRenderer};

    /// A 2x1 PNG (red, translucent blue) produced by `oxideav-png`'s encoder.
    fn tiny_png() -> Vec<u8> {
        let px = [255, 0, 0, 255, 0, 0, 255, 128];
        oxideav_png::encode_rgba8(2, 1, &px, &Default::default()).unwrap()
    }

    const SQUARE_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="20" viewBox="0 0 10 20"><rect x="0" y="0" width="10" height="20" fill="#00ff00"/></svg>"##;

    #[test]
    fn decodes_png() {
        let pm = Pixmap::decode(&tiny_png()).unwrap();
        assert_eq!(pm.size(), PhysicalSize::new(2, 1));
        assert_eq!(pm.pixel(0, 0), Some([255, 0, 0, 255]));
        assert_eq!(pm.pixel(1, 0), Some([0, 0, 255, 128]));
    }

    #[test]
    fn decodes_jpeg() {
        let opts = oxideav_mjpeg::EncodeOptions::default().with_quality(90);
        let bytes = oxideav_mjpeg::encode_rgb8(8, 8, &[200; 8 * 8 * 3], &opts).unwrap();
        let pm = Pixmap::decode(&bytes).unwrap();
        assert_eq!(pm.size(), PhysicalSize::new(8, 8));
        let [r, _, _, a] = pm.pixel(4, 4).unwrap();
        assert!(r.abs_diff(200) < 6, "jpeg gray {r}");
        assert_eq!(a, 255);
    }

    #[test]
    fn video_frame_round_trips_and_converts() {
        let pm = Pixmap::decode(&tiny_png()).unwrap();
        let frame = pm.to_video_frame();
        let back = Pixmap::from_video_frame(&frame, pm.size(), PixelFormat::Rgba).unwrap();
        assert_eq!(back, pm);
        // A padded-stride RGBA frame drops the padding.
        let padded = VideoFrame {
            pts: None,
            planes: vec![VideoPlane {
                stride: 12,
                data: vec![1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 0, 0],
            }],
        };
        let pm =
            Pixmap::from_video_frame(&padded, PhysicalSize::new(2, 1), PixelFormat::Rgba).unwrap();
        assert_eq!(pm.as_bytes(), &[1, 2, 3, 4, 5, 6, 7, 8]);
        // Other layouts convert through oxideav: packed RGB gains opaque alpha.
        let rgb = VideoFrame {
            pts: None,
            planes: vec![VideoPlane {
                stride: 6,
                data: vec![10, 20, 30, 40, 50, 60],
            }],
        };
        let pm =
            Pixmap::from_video_frame(&rgb, PhysicalSize::new(2, 1), PixelFormat::Rgb24).unwrap();
        assert_eq!(pm.as_bytes(), &[10, 20, 30, 255, 40, 50, 60, 255]);
        assert_eq!(
            pm,
            Pixmap::from_owned_video_frame(rgb.clone(), pm.size(), PixelFormat::Rgb24).unwrap()
        );
        let src = ImageSource::from_video_frame(&rgb, PhysicalSize::new(2, 1), PixelFormat::Rgb24);
        assert_eq!(src.unwrap().size(), Size::new(2.0, 1.0));
    }

    #[test]
    fn owned_frames_keep_the_allocation_even_when_rows_overlap_on_repacking() {
        let size = PhysicalSize::new(2, 3);
        let mut frame = VideoFrame {
            pts: Some(42),
            planes: vec![VideoPlane {
                stride: 9,
                data: (0..26).collect(),
            }],
        };
        frame.set_significant_bits(vec![8; 4]);
        let storage = frame.planes[0].data.as_ptr();
        let borrowed = Pixmap::from_video_frame(&frame, size, PixelFormat::Rgba).unwrap();
        let pm = Pixmap::from_owned_video_frame(frame, size, PixelFormat::Rgba).unwrap();
        assert_eq!(pm, borrowed);
        assert_eq!(pm.pixel(0, 2), Some([18, 19, 20, 21]));
        assert_eq!(pm.as_bytes().len(), 24);
        let frame = pm.into_video_frame();
        assert_eq!(frame.planes[0].data.as_ptr(), storage);
        assert_eq!(frame.planes[0].stride, 8);
        assert_eq!(frame.pts, None);
        let pm = Pixmap::from_owned_video_frame(frame, size, PixelFormat::Rgba).unwrap();
        let pixels = pm.into_rgba8();
        assert_eq!(pixels.as_ptr(), storage);
    }

    #[test]
    fn rgba_conversion_rejects_invalid_layouts_before_copying() {
        let size = PhysicalSize::new(2, 3);
        for stride in [0, 7, 9, usize::MAX] {
            let frame = VideoFrame {
                pts: None,
                planes: vec![VideoPlane {
                    stride,
                    data: vec![0; 24],
                }],
            };
            assert!(Pixmap::from_video_frame(&frame, size, PixelFormat::Rgba).is_err());
            assert!(Pixmap::from_owned_video_frame(frame, size, PixelFormat::Rgba).is_err());
        }
    }

    #[test]
    fn decodes_gif_through_the_registry() {
        // A 1x1 GIF89a: palette [red, black], one pixel of index 0.
        let gif: &[u8] = &[
            0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x01, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0xff,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00,
            0x00, 0x02, 0x02, 0x44, 0x01, 0x00, 0x3b,
        ];
        let pm = Pixmap::decode(gif).unwrap();
        assert_eq!(pm.size(), PhysicalSize::new(1, 1));
        assert_eq!(pm.pixel(0, 0), Some([255, 0, 0, 255]));
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(Pixmap::decode(b"hello"), Err(ImageError::UnknownFormat));
        let mut png = tiny_png();
        png.truncate(20);
        assert!(matches!(Pixmap::decode(&png), Err(ImageError::Decode(_))));
    }

    #[test]
    fn fit_modes_place_correctly() {
        let natural = Size::new(100.0, 50.0);
        let bounds = Rect::from_xywh(10.0, 10.0, 100.0, 100.0);
        assert_eq!(ImageFit::Fill.place(natural, bounds), bounds);
        assert_eq!(
            ImageFit::Contain.place(natural, bounds),
            Rect::from_xywh(10.0, 35.0, 100.0, 50.0)
        );
        assert_eq!(
            ImageFit::Cover.place(natural, bounds),
            Rect::from_xywh(-40.0, 10.0, 200.0, 100.0)
        );
        // A degenerate image fills the box.
        assert_eq!(ImageFit::Contain.place(Size::ZERO, bounds), bounds);
    }

    #[test]
    fn source_equality_is_identity() {
        let a = Arc::new(Pixmap::new(PhysicalSize::new(1, 1)));
        let b = Arc::new(Pixmap::new(PhysicalSize::new(1, 1)));
        assert_eq!(ImageSource::from(&a), ImageSource::from(&a));
        assert_ne!(ImageSource::from(&a), ImageSource::from(&b));
    }

    #[test]
    fn a_yuv_source_is_its_image_at_a_version() {
        use crate::render::YuvFormat;
        let image = Arc::new(YuvImage::new(YuvFormat::I420, PhysicalSize::new(4, 2)));
        let before = ImageSource::from(&image);
        assert_eq!(before, ImageSource::from(&image));
        assert_eq!(before.size(), Size::new(4.0, 2.0));
        image.write_plane(0, &[255; 8], 4).unwrap();
        let after = ImageSource::from(&image);
        assert_ne!(before, after, "a new frame repaints");
        let other = Arc::new(YuvImage::new(YuvFormat::I420, PhysicalSize::new(4, 2)));
        assert_ne!(ImageSource::from(&other), before);
        // Drawn through an element's path, covered and rounded.
        let mut scene = Scene::new(Size::new(8.0, 8.0));
        let bounds = Rect::from_xywh(0.0, 0.0, 8.0, 8.0);
        scene.draw_image_source_rounded(bounds, &after, ImageFit::Cover, 4.0);
        let out = SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY);
        assert_eq!(out.pixel(4, 4), Some([255, 255, 255, 255]));
        assert_eq!(
            out.pixel(0, 0),
            Some([0, 0, 0, 0]),
            "outside the rounded corner"
        );
    }

    #[test]
    fn svg_rasterizes_at_requested_size() {
        let svg = Svg::parse(SQUARE_SVG).unwrap();
        assert_eq!(svg.size(), Size::new(10.0, 20.0));
        let pm = svg.rasterize(PhysicalSize::new(30, 60), ImageFit::Fill);
        assert_eq!(pm.size(), PhysicalSize::new(30, 60));
        assert_eq!(pm.pixel(15, 30), Some([0, 255, 0, 255]));
        assert_eq!(pm.pixel(29, 59), Some([0, 255, 0, 255]));
        // Contain in a wide box letterboxes: the sides stay transparent.
        let pm = svg.rasterize(PhysicalSize::new(60, 20), ImageFit::Contain);
        assert_eq!(pm.pixel(1, 10).unwrap()[3], 0);
        assert_eq!(pm.pixel(30, 10), Some([0, 255, 0, 255]));
        // The cache hands back the same raster for the same request.
        let a = svg.rasterize_cached(PhysicalSize::new(5, 5), ImageFit::Fill);
        let b = svg.rasterize_cached(PhysicalSize::new(5, 5), ImageFit::Fill);
        assert!(Arc::ptr_eq(&a, &b));
        assert!(Svg::parse(b"nope").is_err());
    }

    #[test]
    fn svg_draws_at_physical_resolution() {
        let svg = Arc::new(Svg::parse(SQUARE_SVG).unwrap());
        let mut scene = Scene::new(Size::new(20.0, 20.0));
        scene.set_scale(2.0);
        scene.draw_image_source(
            Rect::from_xywh(0.0, 0.0, 10.0, 20.0),
            &ImageSource::from(&svg),
            ImageFit::Fill,
        );
        let Some(DrawCmd::Image { image, .. }) = scene.commands().last() else {
            panic!("expected an image command");
        };
        assert_eq!(image.size(), PhysicalSize::new(20, 40));
        let out = SoftwareRenderer::new()
            .background(Color::rgb(0, 0, 0))
            .render(scene, ScaleFactor::new(2.0));
        assert_eq!(out.pixel(10, 20), Some([0, 255, 0, 255]));
        assert_eq!(out.pixel(30, 20), Some([0, 0, 0, 255]));
    }
}
