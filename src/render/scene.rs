//! A retained list of draw primitives, lowered to an `oxideav-core`
//! [`VectorFrame`] for rasterization.
//!
//! `stipple::core` rebuilds a `Scene` from the widget tree each time the visible
//! state changes; `stipple::render` then rasterizes and presents it. The scene
//! works entirely in **logical pixels** — DPI scaling is applied at raster
//! time via the frame's view box (see [`Scene::into_vector_frame`]).

use crate::geometry::{Affine, Point, Rect, Size};
use crate::render::canvas::CanvasPaint;
use crate::render::convert::to_transform2d;
use crate::render::lower::{Deferred, Lower, Offscreen, placeholder};
use crate::render::sprite::{ExternalDraw, SpriteDraw, YuvDraw};
use crate::render::{BlendMode, Color, ImageOptions, Pixmap};
use oxideav_core::{
    Group, Node, Paint, Path, PathCommand, PathNode, Point as OxPoint, Rgba, Stroke, Transform2D,
    VectorFrame, ViewBox,
};
use std::cell::RefCell;
use std::sync::Arc;

/// Control-point offset for approximating a quarter circle with a cubic
/// Bézier (the standard `4/3·(√2 − 1)` "kappa" constant).
const KAPPA: f64 = 0.552_284_749_830_793_4;

/// A structured record of a scene primitive, kept alongside the lowered oxideav
/// nodes so a GPU backend can consume the scene without re-deriving primitives
/// from vector paths (the CPU rasterizer uses the nodes; the GPU path uses
/// these). See [`Scene::commands`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum DrawCmd {
    /// A box: `radius` rounds the corners (0 = sharp); `border` > 0 strokes the
    /// outline at that width instead of filling.
    Rect {
        rect: Rect,
        color: Color,
        radius: f64,
        border: f64,
    },
    /// A single line of text at `origin` (top-left).
    Text {
        text: String,
        origin: Point,
        size: f64,
        color: Color,
    },
    /// Begin clipping subsequent primitives to `rect` (nests until [`PopClip`]).
    /// GPU backends map this to a scissor rectangle.
    ///
    /// [`PopClip`]: DrawCmd::PopClip
    PushClip(Rect),
    /// Begin clipping subsequent primitives to `rect` with its corners
    /// rounded by `radius` (above 0, at most half the shorter side),
    /// antialiased (nests until [`PopClip`]; see [`Scene::push_round_clip`]).
    ///
    /// [`PopClip`]: DrawCmd::PopClip
    PushRoundClip { rect: Rect, radius: f64 },
    /// End the innermost clip region opened by [`PushClip`](DrawCmd::PushClip)
    /// or [`PushRoundClip`](DrawCmd::PushRoundClip).
    PopClip,
    /// Begin a layer: subsequent primitives (until the matching [`PopLayer`])
    /// are drawn through `transform` (logical pixels in, logical pixels out,
    /// composed with any enclosing layer's) and composited **as a group** at
    /// `opacity` — rendered together at full opacity, then blended once, so
    /// overlapping primitives inside don't show through each other.
    ///
    /// [`PopLayer`]: DrawCmd::PopLayer
    PushLayer { transform: Affine, opacity: f32 },
    /// End the innermost layer opened by [`PushLayer`](DrawCmd::PushLayer).
    PopLayer,
    /// A reserved area for **embedded content** (a browser page, video, or any
    /// externally-rendered surface), identified by `id`. The compositor draws
    /// the content here: the CPU path blits the registered content [`Pixmap`]
    /// over the placeholder fill after rasterizing; a GPU backend samples the
    /// imported (dma-buf / `IOSurface` / shared-handle) texture into this rect.
    /// See [`Scene::fill_viewport`].
    Viewport { rect: Rect, id: u64 },
    /// A bitmap drawn into `rect`: an OS-drawn control under the native theme.
    Image { rect: Rect, image: Arc<Pixmap> },
    /// The source rect `src` (pixels) of `image` drawn into `dst`, with
    /// `options` (see [`Scene::draw_image_region`]).
    ImageRegion {
        src: Rect,
        dst: Rect,
        image: Arc<Pixmap>,
        options: ImageOptions,
    },
}

/// A clip region or layer under construction: the primitives emitted while it
/// is open, plus the clip path, transform and opacity applied to them as a
/// group when it closes. The scene keeps a stack of these so
/// [`Scene::push_clip`]/[`Scene::pop_clip`] and
/// [`Scene::push_layer`]/[`Scene::pop_layer`] can nest.
#[derive(Clone, Debug)]
struct ClipFrame {
    clip: Option<Path>,
    /// `true` for a [`Scene::push_layer`] frame, `false` for a clip (or the base).
    layer: bool,
    transform: Transform2D,
    opacity: f32,
    /// `Some` for a [`Scene::push_blend`] frame.
    blend: Option<BlendMode>,
    nodes: Vec<Node>,
}

impl ClipFrame {
    fn base() -> Self {
        Self {
            clip: None,
            layer: false,
            transform: Transform2D::identity(),
            opacity: 1.0,
            blend: None,
            nodes: Vec::new(),
        }
    }

    /// A clip frame (not a layer, not a blend scope), or the base.
    fn is_clip(&self) -> bool {
        !self.layer && self.blend.is_none()
    }
}

/// A builder of vector draw primitives in logical-pixel space.
#[derive(Clone, Debug)]
pub struct Scene {
    logical_size: Size,
    // A stack of clip frames; the base (index 0) is the unclipped root. Every
    // primitive is emitted into the top frame; `pop_clip` wraps a frame's nodes
    // in a clipped `Group` and folds it into the frame below.
    stack: Vec<ClipFrame>,
    commands: Vec<DrawCmd>,
    /// Physical pixels per logical pixel of the frame this scene is for, so
    /// bitmaps can be produced at the resolution they'll be shown at.
    scale: f64,
    /// Bitmaps and canvases, drawn as placeholders and turned into nodes only
    /// when the scene is lowered (see `render::lower`).
    deferred: Vec<Deferred>,
    /// Primitives emitted so far (a measure of rasterizing cost).
    primitives: usize,
    /// Whether something was drawn that [`DrawCmd`]s don't describe (a path,
    /// a canvas), so a backend drawing from the commands must fall back.
    uncommanded: bool,
}

impl Scene {
    /// Create an empty scene covering `logical_size`.
    pub fn new(logical_size: Size) -> Self {
        Self {
            logical_size,
            stack: vec![ClipFrame::base()],
            commands: Vec::new(),
            scale: 1.0,
            deferred: Vec::new(),
            primitives: 0,
            uncommanded: false,
        }
    }

    /// Set the physical-per-logical pixel scale this scene will be shown at.
    pub fn set_scale(&mut self, scale: f64) {
        self.scale = scale;
    }

    /// The physical-per-logical pixel scale this scene will be shown at.
    pub fn scale(&self) -> f64 {
        self.scale
    }

    /// Draw `image` (straight-alpha RGBA) into `rect`.
    ///
    /// The pixels aren't copied here: the scene keeps the `Arc`, and only
    /// the part of the image inside the area being rasterized is copied for
    /// the rasterizer. So a bitmap that doesn't change (a terminal's inline
    /// image) costs nothing to draw again until its pixels are rasterized.
    pub fn draw_image(&mut self, rect: Rect, image: Arc<Pixmap>) {
        let index = self.deferred.len();
        self.deferred.push(Deferred::Image(image.clone()));
        self.emit(placeholder(index, rect));
        self.commands.push(DrawCmd::Image { rect, image });
    }

    /// Draw the part `src` of `image` (a rect in its pixels, rounded to whole
    /// ones: a frame of a sprite sheet, a tile of a tileset) into `dst`, with
    /// `options`: flipped, rotated and scaled about a pivot, tinted, faded,
    /// sampled smoothly or as hard pixels ([`Filter`](crate::render::Filter)).
    ///
    /// Like [`draw_image`](Self::draw_image), the pixels aren't copied. The
    /// software renderer blits the region straight from the image, with fast
    /// paths for what games draw most (upright, unscaled or scaled by whole
    /// numbers); the GPU path textures the region from the image's texture.
    ///
    /// ```
    /// use std::sync::Arc;
    /// use stipple::geometry::{PhysicalSize, Rect, ScaleFactor, Size};
    /// use stipple::render::{Color, ImageOptions, Pixmap, Scene, SoftwareRenderer};
    ///
    /// // A 2×1 sheet: a red frame and a blue one.
    /// let sheet = Arc::new(Pixmap::from_rgba8(
    ///     PhysicalSize::new(2, 1),
    ///     vec![255, 0, 0, 255, 0, 0, 255, 255],
    /// ));
    /// let mut scene = Scene::new(Size::new(8.0, 8.0));
    /// // The blue frame, four times its size, as hard pixels.
    /// let src = Rect::from_xywh(1.0, 0.0, 1.0, 1.0);
    /// let opts = ImageOptions::new().nearest();
    /// scene.draw_image_region(src, Rect::from_xywh(2.0, 2.0, 4.0, 4.0), &sheet, &opts);
    /// let out = SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY);
    /// assert_eq!(out.pixel(3, 3), Some([0, 0, 255, 255]));
    /// assert_eq!(out.pixel(1, 1), Some([0, 0, 0, 0]));
    /// ```
    pub fn draw_image_region(
        &mut self,
        src: Rect,
        dst: Rect,
        image: &Arc<Pixmap>,
        options: &ImageOptions,
    ) {
        if dst.width() <= 0.0 || dst.height() <= 0.0 || options.opacity <= 0.0 {
            return;
        }
        let Some(sprite) = SpriteDraw::new(image.clone(), src, options) else {
            return;
        };
        let index = self.deferred.len();
        self.deferred.push(Deferred::Sprite(sprite));
        let mut node = placeholder(index, dst);
        if let Node::Image(img) = &mut node {
            img.transform = to_transform2d(options.transform(dst));
        }
        self.emit(node);
        self.commands.push(DrawCmd::ImageRegion {
            src,
            dst,
            image: image.clone(),
            options: *options,
        });
    }

    /// Draw all of `image` into `dst` with `options` (see
    /// [`draw_image_region`](Self::draw_image_region)).
    pub fn draw_image_with(&mut self, dst: Rect, image: &Arc<Pixmap>, options: &ImageOptions) {
        let size = image.size();
        let src = Rect::from_xywh(0.0, 0.0, size.width as f64, size.height as f64);
        self.draw_image_region(src, dst, image, options);
    }

    /// Draw `content` rendered into exactly `pixels` (its logical extent
    /// fitted to them, as [`SoftwareRenderer::render_at`] fits a scene),
    /// then scaled into `dst` with `filter`: a frame drawn at a fixed low
    /// resolution and scaled up as hard pixels (what
    /// [`PixelViewport`](crate::game::PixelViewport) does).
    ///
    /// The software renderer rasterizes `content` into a bitmap of `pixels`
    /// (through its fast blits) and blits that. The GPU renderers draw it
    /// into an offscreen target of `pixels` and composite that target into
    /// `dst`, all on the GPU: nothing is rasterized on the CPU or uploaded
    /// each frame, and the sprite sheets `content` draws from stay
    /// textures. (Drawn rotated or skewed, bigger than the frame, or on the
    /// web, the GPU path draws the software renderer's bitmap instead.)
    ///
    /// ```
    /// use stipple::geometry::{PhysicalSize, Rect, ScaleFactor, Size};
    /// use stipple::render::{Color, Filter, Scene, SoftwareRenderer};
    ///
    /// // A 2×2 frame: one red pixel in its top-left corner.
    /// let mut low = Scene::new(Size::new(2.0, 2.0));
    /// low.fill_rect(Rect::from_xywh(0.0, 0.0, 1.0, 1.0), Color::rgb(255, 0, 0));
    /// let mut scene = Scene::new(Size::new(8.0, 8.0));
    /// let dst = Rect::from_xywh(0.0, 0.0, 8.0, 8.0);
    /// scene.draw_offscreen(dst, PhysicalSize::new(2, 2), low, Filter::Nearest);
    /// let out = SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY);
    /// // Each low pixel is a 4×4 block.
    /// assert_eq!(out.pixel(3, 3), Some([255, 0, 0, 255]));
    /// assert_eq!(out.pixel(4, 4), Some([0, 0, 0, 0]));
    /// ```
    ///
    /// [`SoftwareRenderer::render_at`]: crate::render::SoftwareRenderer::render_at
    pub fn draw_offscreen(
        &mut self,
        dst: Rect,
        pixels: crate::geometry::PhysicalSize,
        content: Scene,
        filter: crate::render::Filter,
    ) {
        if dst.width() <= 0.0 || dst.height() <= 0.0 || pixels.width == 0 || pixels.height == 0 {
            return;
        }
        let index = self.deferred.len();
        self.deferred
            .push(Deferred::Offscreen(std::rc::Rc::new(Offscreen::new(
                content, pixels, filter,
            ))));
        self.emit_uncommanded(placeholder(index, dst));
    }

    /// Draw all of `image`, a buffer in another API's memory (a `dma-buf`,
    /// an `IOSurface`, a DXGI shared handle, an `AHardwareBuffer`), into
    /// `dst`: the part of the buffer that shows, where it has a
    /// [`crop`](crate::render::ExternalImage::crop). A GPU renderer imports
    /// it as a texture without a copy; the software renderer draws its
    /// pixels, read on the CPU (see
    /// [`ExternalImage`](crate::render::ExternalImage)). One that is a YUV
    /// picture in memory (a video frame decoded on the CPU:
    /// [`ExternalImage::yuv_image`](crate::render::ExternalImage::yuv_image))
    /// is drawn as [`draw_yuv_image`](Self::draw_yuv_image) draws it.
    pub fn draw_external(&mut self, dst: Rect, image: &Arc<crate::render::ExternalImage>) {
        let size = image.size();
        let src = Rect::from_xywh(0.0, 0.0, size.width as f64, size.height as f64);
        self.draw_external_region(src, dst, image, &ImageOptions::new());
    }

    /// Draw the part `src` (pixels) of the external `image` into `dst`
    /// with `options`, as [`draw_image_region`](Self::draw_image_region)
    /// draws a bitmap's: rotated, mirrored, faded, sampled smoothly or as
    /// hard pixels. A camera frame is drawn upright this way. `src` is in
    /// the picture's pixels, of its [`size`](crate::render::ExternalImage::size):
    /// a cropped image's from its crop's corner.
    pub fn draw_external_region(
        &mut self,
        src: Rect,
        dst: Rect,
        image: &Arc<crate::render::ExternalImage>,
        options: &ImageOptions,
    ) {
        if dst.width() <= 0.0 || dst.height() <= 0.0 || options.opacity <= 0.0 {
            return;
        }
        let src = image.buffer_region(src);
        if let Some(yuv) = image.yuv_image() {
            // Its planes, converted on the GPU.
            self.draw_yuv_image_region(src, dst, yuv, options);
            return;
        }
        let Some(draw) = ExternalDraw::new(image.clone(), src, options) else {
            return;
        };
        let index = self.deferred.len();
        self.deferred.push(Deferred::External(draw));
        let mut node = placeholder(index, dst);
        if let Node::Image(img) = &mut node {
            img.transform = to_transform2d(options.transform(dst));
        }
        self.emit_uncommanded(node);
    }

    /// Draw all of the YUV picture `image` into `dst` (see
    /// [`YuvImage`](crate::render::YuvImage)): a GPU renderer uploads its
    /// planes (those that changed since it last drew it) and converts them
    /// in its shader; the software renderer draws it converted to RGBA,
    /// once per version.
    ///
    /// ```
    /// use std::sync::Arc;
    /// use stipple::geometry::{PhysicalSize, Rect, ScaleFactor, Size};
    /// use stipple::render::external::YuvColorSpace;
    /// use stipple::render::{Scene, SoftwareRenderer, YuvFormat, YuvImage};
    ///
    /// // A 2×2 NV12 frame of BT.709 (limited range) red.
    /// let red = YuvImage::new(YuvFormat::Nv12, PhysicalSize::new(2, 2))
    ///     .color_space(YuvColorSpace::Bt709Limited);
    /// red.write(&[(&[63; 4], 2), (&[102, 240], 2)]).unwrap();
    /// let mut scene = Scene::new(Size::new(8.0, 8.0));
    /// scene.draw_yuv_image(Rect::from_xywh(0.0, 0.0, 8.0, 8.0), &Arc::new(red));
    /// let out = SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY);
    /// let [r, g, b, a] = out.pixel(4, 4).unwrap();
    /// assert!(r > 250 && g < 4 && b < 4 && a == 255);
    /// ```
    pub fn draw_yuv_image(&mut self, dst: Rect, image: &Arc<crate::render::YuvImage>) {
        let size = image.size();
        let src = Rect::from_xywh(0.0, 0.0, size.width as f64, size.height as f64);
        self.draw_yuv_image_region(src, dst, image, &ImageOptions::new());
    }

    /// Draw the part `src` (pixels) of the YUV picture `image` into `dst`
    /// with `options`, as [`draw_image_region`](Self::draw_image_region)
    /// draws a bitmap's: rotated, mirrored, tinted, faded, sampled smoothly
    /// or as hard pixels.
    pub fn draw_yuv_image_region(
        &mut self,
        src: Rect,
        dst: Rect,
        image: &Arc<crate::render::YuvImage>,
        options: &ImageOptions,
    ) {
        if dst.width() <= 0.0 || dst.height() <= 0.0 || options.opacity <= 0.0 {
            return;
        }
        let Some(draw) = YuvDraw::new(image.clone(), src, options) else {
            return;
        };
        let index = self.deferred.len();
        self.deferred.push(Deferred::Yuv(draw));
        let mut node = placeholder(index, dst);
        if let Node::Image(img) = &mut node {
            img.transform = to_transform2d(options.transform(dst));
        }
        self.emit_uncommanded(node);
    }

    /// Reserve `bounds` for a custom-paint canvas: `paint` draws it, in the
    /// canvas's own coordinates (see [`Canvas`](crate::render::Canvas)),
    /// clipped to `bounds`.
    ///
    /// `paint` doesn't run now: it runs when the scene is rasterized, once
    /// for each area being rasterized that crosses `bounds`, asked to paint
    /// just that part. An area repaint of two rows of a terminal runs it for
    /// those two rows.
    pub fn draw_canvas(&mut self, bounds: Rect, paint: &CanvasPaint) {
        self.draw_canvas_with_id(bounds, paint, None);
    }

    /// [`draw_canvas`](Self::draw_canvas) for an element's canvas, by its id.
    pub(crate) fn draw_canvas_with_id(
        &mut self,
        bounds: Rect,
        paint: &CanvasPaint,
        id: Option<crate::core::CanvasId>,
    ) {
        if bounds.width() <= 0.0 || bounds.height() <= 0.0 {
            return;
        }
        let index = self.deferred.len();
        self.deferred.push(Deferred::Canvas {
            bounds,
            paint: paint.clone(),
            scale: self.scale,
            id,
        });
        self.emit_uncommanded(placeholder(index, bounds));
    }

    /// Keep the glyphs in a deferred run. Its marker can appear inside a
    /// line group alongside vector emoji and other runs.
    pub(super) fn glyph_marker(
        &mut self,
        bounds: Rect,
        glyphs: crate::render::glyphs::GlyphDraw,
    ) -> Node {
        let index = self.deferred.len();
        self.deferred
            .push(Deferred::Glyphs(std::rc::Rc::new(glyphs)));
        placeholder(index, bounds)
    }

    /// Emit a node into the current (innermost) clip frame.
    fn emit(&mut self, node: Node) {
        self.primitives += 1;
        // The stack always has at least the base frame.
        self.stack.last_mut().unwrap().nodes.push(node);
    }

    /// Emit a node that no [`DrawCmd`] describes.
    pub(crate) fn emit_uncommanded(&mut self, node: Node) {
        self.uncommanded = true;
        self.emit(node);
    }

    /// Primitives drawn so far (each glyph, rect, path, bitmap and canvas
    /// counts one): a rough measure of the cost of rasterizing the scene.
    pub(crate) fn primitive_count(&self) -> usize {
        self.primitives
    }

    /// Whether the scene holds a [canvas](Scene::draw_canvas).
    pub(crate) fn has_canvas(&self) -> bool {
        self.deferred
            .iter()
            .any(|d| matches!(d, Deferred::Canvas { .. }))
    }

    /// Begin clipping subsequently-emitted primitives to `rect`; nests until the
    /// matching [`pop_clip`](Scene::pop_clip). Used by scroll containers to mask
    /// overflowing content to the viewport.
    pub fn push_clip(&mut self, rect: Rect) {
        self.stack.push(ClipFrame {
            clip: Some(rect_path(rect)),
            ..ClipFrame::base()
        });
        self.commands.push(DrawCmd::PushClip(rect));
    }

    /// Begin clipping subsequently-emitted primitives to `rect` with its
    /// corners rounded by `radius` (logical pixels, clamped to half the
    /// shorter side; 0 is a plain [`push_clip`](Scene::push_clip)); nests
    /// until the matching [`pop_clip`](Scene::pop_clip). The clip's edge is
    /// antialiased, in the software renderer and on the GPU alike: a
    /// thumbnail with rounded corners, a round avatar (a square clipped with
    /// half its side as the radius is a disc), a rounded card's children
    /// where they overflow it. Clips nest: what shows is inside all of them.
    ///
    /// ```
    /// use stipple::geometry::{Rect, ScaleFactor, Size};
    /// use stipple::render::{Color, Scene, SoftwareRenderer};
    ///
    /// let mut scene = Scene::new(Size::new(40.0, 40.0));
    /// let all = Rect::from_xywh(0.0, 0.0, 40.0, 40.0);
    /// // A disc: a 40×40 clip whose corners are rounded by 20.
    /// scene.push_round_clip(all, 20.0);
    /// scene.fill_rect(all, Color::rgb(255, 0, 0));
    /// scene.pop_clip();
    /// let out = SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY);
    /// assert_eq!(out.pixel(20, 20), Some([255, 0, 0, 255]), "the middle");
    /// assert_eq!(out.pixel(1, 1), Some([0, 0, 0, 0]), "a corner, outside");
    /// ```
    pub fn push_round_clip(&mut self, rect: Rect, radius: f64) {
        let radius = radius.max(0.0).min(rect.width().min(rect.height()) / 2.0);
        if radius <= 0.0 {
            return self.push_clip(rect);
        }
        self.stack.push(ClipFrame {
            clip: Some(round_rect_path(rect, radius)),
            ..ClipFrame::base()
        });
        self.commands.push(DrawCmd::PushRoundClip { rect, radius });
    }

    /// End the innermost clip region opened by [`push_clip`](Scene::push_clip)
    /// or [`push_round_clip`](Scene::push_round_clip), folding its primitives
    /// into a clipped group. A no-op if none is open (or the innermost open
    /// region is a layer or a blend scope).
    pub fn pop_clip(&mut self) {
        if self.stack.len() <= 1 || self.stack.last().is_some_and(|f| !f.is_clip()) {
            return; // unbalanced pop — ignore rather than drop the base frame
        }
        self.close_frame();
        self.commands.push(DrawCmd::PopClip);
    }

    /// Begin a layer: primitives emitted until the matching
    /// [`pop_layer`](Scene::pop_layer) are drawn through `transform` (mapping
    /// logical pixels to logical pixels, inside any enclosing layer's) and
    /// composited as a group at `opacity` (`0.0..=1.0`): the layer's content
    /// is rendered at full opacity on its own, then blended once, so
    /// overlapping primitives inside it don't show through each other. Layers
    /// and clips nest freely; a clip opened inside a layer is transformed with
    /// it.
    pub fn push_layer(&mut self, transform: Affine, opacity: f32) {
        let opacity = if opacity.is_nan() {
            1.0
        } else {
            opacity.clamp(0.0, 1.0)
        };
        self.stack.push(ClipFrame {
            layer: true,
            transform: to_transform2d(transform),
            opacity,
            ..ClipFrame::base()
        });
        self.commands
            .push(DrawCmd::PushLayer { transform, opacity });
    }

    /// End the innermost layer opened by [`push_layer`](Scene::push_layer). A
    /// no-op if none is open (or the innermost open region is a clip or a
    /// blend scope).
    pub fn pop_layer(&mut self) {
        if self.stack.len() <= 1 || self.stack.last().is_some_and(|f| !f.layer) {
            return;
        }
        self.close_frame();
        self.commands.push(DrawCmd::PopLayer);
    }

    /// Begin a blend scope: until the matching [`pop_blend`](Scene::pop_blend),
    /// each primitive drawn (a rect, a path, a bitmap or a region of one, a
    /// glyph) is combined with what is under it by `mode` instead of being
    /// drawn over it (see [`BlendMode`] for what each mode computes, and how
    /// it treats alpha).
    ///
    /// The primitives blend one by one, so those that overlap add up (or
    /// multiply) with each other as well as with what was drawn before the
    /// scope: a hundred additive sparks brighten where they cross. To blend
    /// several things **as one** (a shadow made of overlapping shapes that
    /// must not darken twice where they overlap), draw them in a translucent
    /// layer inside the scope: a [layer](Scene::push_layer) with an opacity
    /// below 1 is drawn on its own, source-over, and blended in once with
    /// the scope's mode.
    ///
    /// Scopes nest with clips and layers; an inner scope replaces the outer
    /// one's mode until it ends (`BlendMode::Normal` draws normally inside a
    /// blended scope). What a translucent layer or
    /// [`draw_offscreen`](Scene::draw_offscreen) holds starts at
    /// `BlendMode::Normal` again, since it is drawn on its own first.
    ///
    /// Both the software renderer and the GPU renderers draw it, with the
    /// same result. Backends that draw from [`DrawCmd`]s are told to fall
    /// back ([`has_effects`](Scene::has_effects)), and
    /// [`into_vector_frame`](Scene::into_vector_frame) lowers the scope's
    /// content source-over, the mode lost: an `oxideav-core` group has no
    /// blend mode for an SVG or PDF writer to write (`mix-blend-mode`,
    /// `/BM`), and its filter nodes can't blend with what is under them
    /// (`docs/canvas.md`, "In a vector export", has the details and how the
    /// modes would map). Rasterize a blended picture to export it.
    ///
    /// ```
    /// use stipple::geometry::{Rect, ScaleFactor, Size};
    /// use stipple::render::{BlendMode, Color, Scene, SoftwareRenderer};
    ///
    /// let mut scene = Scene::new(Size::new(4.0, 4.0));
    /// let all = Rect::from_xywh(0.0, 0.0, 4.0, 4.0);
    /// scene.fill_rect(all, Color::rgb(100, 100, 100));
    /// // Two glows: each adds its light to what is there.
    /// scene.push_blend(BlendMode::Add);
    /// scene.fill_rect(all, Color::rgb(50, 0, 0));
    /// scene.fill_rect(all, Color::rgb(50, 200, 0));
    /// scene.pop_blend();
    /// let out = SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY);
    /// assert_eq!(out.pixel(1, 1), Some([200, 255, 100, 255]));
    /// ```
    pub fn push_blend(&mut self, mode: BlendMode) {
        self.stack.push(ClipFrame {
            blend: Some(mode),
            ..ClipFrame::base()
        });
    }

    /// End the innermost blend scope opened by
    /// [`push_blend`](Scene::push_blend). A no-op if none is open (or the
    /// innermost open region is a clip or a layer).
    pub fn pop_blend(&mut self) {
        if self.stack.len() <= 1 || self.stack.last().is_some_and(|f| f.blend.is_none()) {
            return;
        }
        self.close_frame();
    }

    /// Whether any layer pushed so far moves things or makes them translucent
    /// (a [`DrawCmd::PushLayer`] with a non-identity transform or an opacity
    /// below 1), or the scene holds something the [`DrawCmd`]s don't describe
    /// (a [path](Scene::fill_path), a [canvas](Scene::draw_canvas), a
    /// [blend scope](Scene::push_blend)). Backends
    /// that draw from the commands fall back on this. (`stipple::gpu`'s scene
    /// renderer walks the scene's nodes instead, and draws all of these.)
    pub fn has_effects(&self) -> bool {
        self.uncommanded
            || self.commands.iter().any(|c| {
                matches!(c, DrawCmd::PushLayer { transform, opacity }
                if !transform.is_identity() || *opacity < 1.0)
            })
    }

    /// Pop the innermost frame and fold its nodes, as one group carrying its
    /// clip, transform and opacity, into the frame below.
    fn close_frame(&mut self) {
        let frame = self.stack.pop().unwrap();
        if let Some(mode) = frame.blend {
            if frame.nodes.is_empty() {
                return;
            }
            // The box around the scope's content, for culling; one that
            // holds everything when some of it has no known bound.
            const FAR: f32 = 1.0e9;
            let b = crate::render::lower::subtree_bounds(&frame.nodes)
                .unwrap_or([-FAR, -FAR, FAR, FAR]);
            let bounds = Rect::from_xywh(
                b[0] as f64,
                b[1] as f64,
                (b[2] - b[0]) as f64,
                (b[3] - b[1]) as f64,
            );
            let index = self.deferred.len();
            self.deferred.push(Deferred::Blend {
                mode,
                nodes: std::rc::Rc::new(frame.nodes),
            });
            self.emit_uncommanded(placeholder(index, bounds));
            return;
        }
        let group = Group {
            children: frame.nodes,
            clip: frame.clip,
            transform: frame.transform,
            opacity: frame.opacity,
            ..Group::new()
        };
        self.emit(Node::Group(group));
    }

    /// The structured draw commands recorded by the typed helpers (for a GPU
    /// backend; the CPU rasterizer uses the lowered nodes instead).
    pub fn commands(&self) -> &[DrawCmd] {
        &self.commands
    }

    /// The scene's extent in logical pixels.
    #[inline]
    pub fn logical_size(&self) -> Size {
        self.logical_size
    }

    /// Number of top-level primitives queued (at the root clip level).
    #[inline]
    pub fn len(&self) -> usize {
        self.stack[0].nodes.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.stack.iter().all(|f| f.nodes.is_empty())
    }

    /// Stroke the outline of a rectangle with rounded corners.
    pub fn stroke_round_rect(&mut self, rect: Rect, radius: f64, color: Color, width: f64) {
        let path = round_rect_path(rect, radius);
        let stroke = Stroke::solid(width as f32, Rgba::from(color));
        self.emit(Node::Path(PathNode::new(path).with_stroke(stroke)));
        self.commands.push(DrawCmd::Rect {
            rect,
            color,
            radius,
            border: width,
        });
    }

    /// Fill an axis-aligned rectangle with a solid color.
    pub fn fill_rect(&mut self, rect: Rect, color: Color) {
        let path = rect_path(rect);
        self.emit(Node::Path(
            PathNode::new(path).with_fill(Paint::Solid(color.into())),
        ));
        self.commands.push(DrawCmd::Rect {
            rect,
            color,
            radius: 0.0,
            border: 0.0,
        });
    }

    /// Fill a rectangle with rounded corners (corner `radius` in logical
    /// pixels, clamped to half the shorter side).
    pub fn fill_round_rect(&mut self, rect: Rect, radius: f64, color: Color) {
        let path = round_rect_path(rect, radius);
        self.emit(Node::Path(
            PathNode::new(path).with_fill(Paint::Solid(color.into())),
        ));
        self.commands.push(DrawCmd::Rect {
            rect,
            color,
            radius,
            border: 0.0,
        });
    }

    /// Stroke the outline of a rectangle with the given line `width`.
    pub fn stroke_rect(&mut self, rect: Rect, color: Color, width: f64) {
        let path = rect_path(rect);
        let stroke = Stroke::solid(width as f32, Rgba::from(color));
        self.emit(Node::Path(PathNode::new(path).with_stroke(stroke)));
        self.commands.push(DrawCmd::Rect {
            rect,
            color,
            radius: 0.0,
            border: width,
        });
    }

    /// Reserve an embedded-content area `rect` for the viewport `id`, painting a
    /// solid `placeholder` so the region is visible before any content is
    /// composited in. Records a [`DrawCmd::Viewport`] so a GPU backend can
    /// texture the rect from an imported content surface instead, and so the app
    /// can locate the rect to blit registered CPU content over the placeholder.
    pub fn fill_viewport(&mut self, rect: Rect, id: u64, placeholder: Color) {
        let path = rect_path(rect);
        self.emit(Node::Path(
            PathNode::new(path).with_fill(Paint::Solid(placeholder.into())),
        ));
        self.commands.push(DrawCmd::Viewport { rect, id });
    }

    /// Record a text draw command (the glyph nodes are pushed separately by
    /// [`Scene::fill_text`](crate::render::Scene::fill_text)).
    pub(crate) fn record_text(&mut self, text: &str, origin: Point, size: f64, color: Color) {
        self.commands.push(DrawCmd::Text {
            text: text.to_string(),
            origin,
            size,
            color,
        });
    }

    /// Escape hatch: push a pre-built oxideav scene-graph node. Lets callers
    /// emit text runs, images, gradients, or clips that the typed helpers
    /// don't yet cover.
    pub fn push_node(&mut self, node: Node) {
        self.emit(node);
    }

    /// Lower the scene to an `oxideav-core` [`VectorFrame`].
    ///
    /// The frame carries a view box equal to the logical size, so the
    /// rasterizer maps logical pixels onto whatever physical canvas size the
    /// renderer was constructed with — that mapping *is* the DPI scale.
    pub fn into_vector_frame(self) -> VectorFrame {
        let size = self.logical_size;
        self.into_vector_frame_view(Rect::from_xywh(0.0, 0.0, size.width, size.height), false)
    }

    /// Close any clips or layers the caller left open.
    fn close_all(&mut self) {
        while self.stack.len() > 1 {
            match self.stack.last() {
                Some(f) if f.layer => self.pop_layer(),
                Some(f) if f.blend.is_some() => self.pop_blend(),
                _ => self.pop_clip(),
            }
        }
    }

    /// The root nodes, lowered for `view` (root coordinates, `None` for all
    /// of it) with the root drawn through `t`: what can't touch `view`
    /// dropped, bitmaps and canvases made into nodes.
    pub(crate) fn lower_root(&self, view: Option<[f32; 4]>, t: &Transform2D) -> Vec<Node> {
        self.lower_root_with(view, t, None)
    }

    /// [`lower_root`](Self::lower_root), with image regions recorded in
    /// `sprites` and left as markers for the software compositor (see
    /// `render::blit`) when it's given, else made into plain image nodes.
    pub(crate) fn lower_root_with(
        &self,
        view: Option<[f32; 4]>,
        t: &Transform2D,
        sprites: Option<&RefCell<crate::render::lower::Blits>>,
    ) -> Vec<Node> {
        let lower = |s: &Scene| {
            Lower {
                deferred: &s.deferred,
                view,
                sprites,
            }
            .nodes(&s.stack[0].nodes, t)
        };
        if self.stack.len() > 1 {
            let mut closed = self.clone();
            closed.close_all();
            lower(&closed)
        } else {
            lower(self)
        }
    }

    /// Call `f` with the scene's root nodes (any clips or layers left open
    /// closed) and its deferred bitmaps and canvases: for a backend that walks
    /// the node tree itself instead of lowering it (`stipple::gpu`).
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    pub(crate) fn with_root<R>(&self, f: impl FnOnce(&[Node], &[Deferred]) -> R) -> R {
        if self.stack.len() > 1 {
            let mut closed = self.clone();
            closed.close_all();
            f(&closed.stack[0].nodes, &closed.deferred)
        } else {
            f(&self.stack[0].nodes, &self.deferred)
        }
    }

    /// Shared lowering: close any open clips, lower the root nodes for `view`
    /// (culling what can't touch it only when `cull`), and attach `view` as
    /// the frame's view box.
    fn into_vector_frame_view(mut self, view: Rect, cull: bool) -> VectorFrame {
        // Defensively close any clip regions or layers the caller left open.
        self.close_all();
        let cull = cull.then(|| Lower::view_of(view));
        let root = self.lower_root(cull, &Transform2D::identity());
        frame_for(view, root)
    }
}

/// A frame whose view box is `view`, drawing `root`.
pub(crate) fn frame_for(view: Rect, root: Vec<Node>) -> VectorFrame {
    let (w, h) = (view.width() as f32, view.height() as f32);
    let root = Group {
        children: root,
        ..Group::new()
    };
    VectorFrame::new(w, h)
        .with_view_box(ViewBox {
            min_x: view.min_x() as f32,
            min_y: view.min_y() as f32,
            width: w,
            height: h,
        })
        .with_root(root)
}

pub(crate) fn rect_path(rect: Rect) -> Path {
    let (x0, y0, x1, y1) = (rect.min_x(), rect.min_y(), rect.max_x(), rect.max_y());
    let at = |x: f64, y: f64| OxPoint {
        x: x as f32,
        y: y as f32,
    };
    // Built whole: one allocation of the right size (a frame of particles
    // makes thousands of these).
    Path {
        commands: vec![
            PathCommand::MoveTo(at(x0, y0)),
            PathCommand::LineTo(at(x1, y0)),
            PathCommand::LineTo(at(x1, y1)),
            PathCommand::LineTo(at(x0, y1)),
            PathCommand::Close,
        ],
    }
}

pub(crate) fn round_rect_path(rect: Rect, radius: f64) -> Path {
    match round_rect_commands(rect, radius) {
        Some(commands) => Path {
            commands: commands.to_vec(),
        },
        None => rect_path(rect),
    }
}

/// The commands of [`round_rect_path`] for a `radius` that rounds anything
/// (`None` for a plain rectangle): what the GPU lowering compares a path
/// with to know it for a rounded box, without building one.
pub(crate) fn round_rect_commands(rect: Rect, radius: f64) -> Option<[PathCommand; 10]> {
    let r = radius.max(0.0).min(rect.width().min(rect.height()) / 2.0);
    if r <= 0.0 {
        return None;
    }
    let (x0, y0, x1, y1) = (rect.min_x(), rect.min_y(), rect.max_x(), rect.max_y());
    let k = r * KAPPA;
    let at = |x: f64, y: f64| OxPoint {
        x: x as f32,
        y: y as f32,
    };
    let curve = |c1: OxPoint, c2: OxPoint, end: OxPoint| PathCommand::CubicCurveTo { c1, c2, end };
    // Start at the top edge just right of the top-left corner, go clockwise.
    Some([
        PathCommand::MoveTo(at(x0 + r, y0)),
        PathCommand::LineTo(at(x1 - r, y0)),
        curve(at(x1 - r + k, y0), at(x1, y0 + r - k), at(x1, y0 + r)),
        PathCommand::LineTo(at(x1, y1 - r)),
        curve(at(x1, y1 - r + k), at(x1 - r + k, y1), at(x1 - r, y1)),
        PathCommand::LineTo(at(x0 + r, y1)),
        curve(at(x0 + r - k, y1), at(x0, y1 - r + k), at(x0, y1 - r)),
        PathCommand::LineTo(at(x0, y0 + r)),
        curve(at(x0, y0 + r - k), at(x0 + r - k, y0), at(x0 + r, y0)),
        PathCommand::Close,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Point;

    /// A vector frame has no place for a blend mode (`docs/canvas.md`, "In
    /// a vector export"): a scope is lowered to a plain group of what it
    /// holds, drawn source-over, whatever its mode.
    #[test]
    fn a_blend_scope_is_a_plain_group_in_a_vector_frame() {
        let frame = |mode: BlendMode| {
            let mut s = Scene::new(Size::new(8.0, 8.0));
            s.push_blend(mode);
            s.fill_rect(Rect::from_xywh(1.0, 1.0, 4.0, 4.0), Color::rgb(10, 20, 30));
            s.pop_blend();
            s.into_vector_frame()
        };
        for mode in [BlendMode::Add, BlendMode::Multiply, BlendMode::Screen] {
            let f = frame(mode);
            let [Node::Group(g)] = f.root.children.as_slice() else {
                panic!("{mode:?}: {:?}", f.root.children);
            };
            assert!(g.opacity == 1.0 && g.clip.is_none() && g.cache_key.is_none());
            assert_eq!(g.transform, Transform2D::identity());
            assert!(matches!(g.children.as_slice(), [Node::Path(_)]), "{g:?}");
        }
    }

    /// An external image that is a YUV picture in memory (a video frame
    /// decoded on the CPU) is drawn as that picture: its planes, not its
    /// pixels, the same on the software renderer.
    #[test]
    fn an_external_yuv_picture_is_drawn_as_one() {
        use crate::geometry::{PhysicalSize, ScaleFactor};
        use crate::platform::external::YuvColorSpace;
        use crate::render::software::SoftwareRenderer;
        use crate::render::{ExternalFormat, ExternalImage, YuvFormat, YuvImage};

        let yuv = YuvImage::new(YuvFormat::I420, PhysicalSize::new(4, 2))
            .color_space(YuvColorSpace::Bt709Limited);
        yuv.write(&[(&[235; 8], 4), (&[128; 2], 2), (&[128; 2], 2)])
            .unwrap();
        let yuv = Arc::new(yuv);
        let image = Arc::new(ExternalImage::from_yuv(yuv.clone()));
        assert!(Arc::ptr_eq(image.yuv_image().unwrap(), &yuv));
        assert_eq!(image.format(), ExternalFormat::Yuv420);
        assert_eq!(image.size(), PhysicalSize::new(4, 2));
        assert_eq!(image.yuv_color_space(), YuvColorSpace::Bt709Limited);
        assert!(Arc::ptr_eq(&image.pixmap().unwrap(), &yuv.to_pixmap()));
        let mut s = Scene::new(Size::new(4.0, 2.0));
        s.draw_external(Rect::from_xywh(0.0, 0.0, 4.0, 2.0), &image);
        assert!(matches!(s.deferred.as_slice(), [Deferred::Yuv(_)]));
        let out = SoftwareRenderer::new().render(s, ScaleFactor::IDENTITY);
        assert_eq!(out.pixel(3, 1), Some([255, 255, 255, 255]));
        let nv12 = YuvImage::new(YuvFormat::Nv12, PhysicalSize::new(2, 2));
        let nv12 = ExternalImage::from_yuv(Arc::new(nv12));
        assert_eq!(nv12.format(), ExternalFormat::Nv12);
        assert_eq!(nv12.planes().len(), 2);
    }

    /// A cropped external image is drawn by the software renderer as its
    /// crop alone would be: whole, scaled smoothly, a region of it turned
    /// and mirrored. None of the buffer around the crop (magenta here)
    /// shows, filtered in or not. A cropped YUV picture in memory is drawn
    /// as its crop too.
    #[test]
    fn a_cropped_external_image_draws_only_its_crop() {
        use crate::geometry::{PhysicalSize, ScaleFactor};
        use crate::platform::external::YuvColorSpace;
        use crate::render::external::CropRect;
        use crate::render::software::SoftwareRenderer;
        use crate::render::{ExternalImage, ImageOptions, YuvFormat, YuvImage};

        // A 10×8 buffer, magenta but for its 6×5 picture from (3, 1): a
        // ramp of reds across and greens down.
        let (bw, bh) = (10u32, 8u32);
        let crop = CropRect::xywh(3, 1, 6, 5);
        let mut buffer = Pixmap::new(PhysicalSize::new(bw, bh));
        let mut picture = Pixmap::new(crop.size());
        for y in 0..bh {
            for x in 0..bw {
                let inside = (crop.x..crop.x + crop.width).contains(&x)
                    && (crop.y..crop.y + crop.height).contains(&y);
                let px = if inside {
                    let (px, py) = (x - crop.x, y - crop.y);
                    let px = [40 + px as u8 * 30, 60 + py as u8 * 35, 90, 255];
                    let at = ((py * crop.width + (x - crop.x)) * 4) as usize;
                    picture.as_bytes_mut()[at..at + 4].copy_from_slice(&px);
                    px
                } else {
                    [255, 0, 255, 255]
                };
                let at = ((y * bw + x) * 4) as usize;
                buffer.as_bytes_mut()[at..at + 4].copy_from_slice(&px);
            }
        }
        let image = Arc::new(ExternalImage::from_pixels(Arc::new(buffer)).crop(crop));
        let picture = Arc::new(picture);
        let scene = |draw: &dyn Fn(&mut Scene, Rect, Rect, &ImageOptions)| {
            let mut s = Scene::new(Size::new(64.0, 40.0));
            let whole = Rect::from_xywh(0.0, 0.0, 6.0, 5.0);
            let o = ImageOptions::new();
            draw(&mut s, whole, Rect::from_xywh(1.0, 1.0, 6.0, 5.0), &o);
            draw(&mut s, whole, Rect::from_xywh(10.0, 2.0, 21.0, 17.5), &o);
            let turned = o.rotate(0.5).flip_x(true);
            let part = Rect::from_xywh(1.0, 1.0, 4.0, 4.0);
            draw(
                &mut s,
                part,
                Rect::from_xywh(36.0, 8.0, 20.0, 20.0),
                &turned,
            );
            SoftwareRenderer::new().render(s, ScaleFactor::IDENTITY)
        };
        let cropped = scene(&|s, src, dst, o| s.draw_external_region(src, dst, &image, o));
        let alone = scene(&|s, src, dst, o| s.draw_image_region(src, dst, &picture, o));
        assert_eq!(cropped.as_bytes(), alone.as_bytes());
        for px in cropped.as_bytes().as_chunks::<4>().0 {
            assert!(!(px[0] > 200 && px[1] < 40 && px[2] > 200), "{px:?}");
        }
        // A YUV picture in memory, cropped: as its crop's region of it.
        let yuv = YuvImage::new(YuvFormat::I420, PhysicalSize::new(8, 6))
            .color_space(YuvColorSpace::Bt709Limited);
        let luma: Vec<u8> = (0..48).map(|i| 16 + i * 4).collect();
        yuv.write(&[(&luma, 8), (&[128; 12], 4), (&[128; 12], 4)])
            .unwrap();
        let yuv = Arc::new(yuv);
        let image = Arc::new(ExternalImage::from_yuv(yuv.clone()).crop(CropRect::xywh(2, 2, 4, 2)));
        let dst = Rect::from_xywh(0.0, 0.0, 8.0, 4.0);
        let mut a = Scene::new(Size::new(8.0, 4.0));
        a.draw_external(dst, &image);
        let mut b = Scene::new(Size::new(8.0, 4.0));
        let o = ImageOptions::new();
        b.draw_yuv_image_region(Rect::from_xywh(2.0, 2.0, 4.0, 2.0), dst, &yuv, &o);
        let render = |s| SoftwareRenderer::new().render(s, ScaleFactor::IDENTITY);
        assert_eq!(render(a).as_bytes(), render(b).as_bytes());
        assert_eq!(image.pixmap().unwrap().size(), PhysicalSize::new(4, 2));
    }

    /// An image lands where it's placed, keeps its colors, and blends its alpha
    /// over what's underneath (the path OS-drawn controls take).
    #[test]
    fn draw_image_composites_straight_alpha() {
        use crate::geometry::{PhysicalSize, ScaleFactor};
        use crate::render::software::SoftwareRenderer;

        let size = PhysicalSize::new(4, 4);
        let mut data = Vec::new();
        for _ in 0..8 {
            data.extend_from_slice(&[200, 100, 50, 255]); // top half: opaque
        }
        for _ in 0..8 {
            data.extend_from_slice(&[200, 100, 50, 0]); // bottom half: clear
        }
        let image = Arc::new(Pixmap::from_rgba8(size, data));
        let mut scene = Scene::new(Size::new(8.0, 8.0));
        scene.fill_rect(Rect::from_xywh(0.0, 0.0, 8.0, 8.0), Color::rgb(0, 0, 255));
        scene.draw_image(Rect::from_xywh(2.0, 2.0, 4.0, 4.0), image);
        assert!(matches!(
            scene.commands().last(),
            Some(DrawCmd::Image { .. })
        ));

        let out = SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY);
        assert_eq!(out.pixel(0, 0), Some([0, 0, 255, 255]), "outside the image");
        assert_eq!(out.pixel(3, 2), Some([200, 100, 50, 255]), "opaque part");
        assert_eq!(out.pixel(3, 5), Some([0, 0, 255, 255]), "clear part");
    }

    #[test]
    fn scene_lowers_to_frame_with_viewbox() {
        let mut scene = Scene::new(Size::new(200.0, 100.0));
        scene.fill_rect(Rect::from_xywh(10.0, 10.0, 50.0, 50.0), Color::WHITE);
        assert_eq!(scene.len(), 1);
        let frame = scene.into_vector_frame();
        assert_eq!((frame.width, frame.height), (200.0, 100.0));
        let vb = frame.view_box.expect("view box set");
        assert_eq!((vb.width, vb.height), (200.0, 100.0));
        assert_eq!(frame.root.children.len(), 1);
    }

    #[test]
    fn records_structured_draw_commands() {
        let mut scene = Scene::new(Size::new(100.0, 100.0));
        scene.fill_rect(Rect::from_xywh(0.0, 0.0, 10.0, 10.0), Color::WHITE);
        scene.fill_round_rect(Rect::from_xywh(0.0, 0.0, 10.0, 10.0), 4.0, Color::BLACK);
        scene.stroke_rect(Rect::from_xywh(0.0, 0.0, 10.0, 10.0), Color::WHITE, 2.0);
        let cmds = scene.commands();
        assert_eq!(cmds.len(), 3);
        assert!(
            matches!(cmds[0], DrawCmd::Rect { radius, border, .. } if radius == 0.0 && border == 0.0)
        );
        assert!(matches!(cmds[1], DrawCmd::Rect { radius, .. } if radius == 4.0));
        assert!(matches!(cmds[2], DrawCmd::Rect { border, .. } if border == 2.0));
    }

    #[test]
    fn push_pop_clip_nests_a_clipped_group() {
        let mut scene = Scene::new(Size::new(200.0, 200.0));
        scene.fill_rect(Rect::from_xywh(0.0, 0.0, 10.0, 10.0), Color::WHITE); // root level
        scene.push_clip(Rect::from_xywh(20.0, 20.0, 50.0, 50.0));
        scene.fill_rect(Rect::from_xywh(25.0, 25.0, 100.0, 100.0), Color::BLACK); // clipped
        scene.fill_rect(Rect::from_xywh(30.0, 30.0, 5.0, 5.0), Color::BLACK); // clipped
        scene.pop_clip();
        // Root has the first rect plus one clipped group.
        assert_eq!(scene.len(), 2);
        // Commands record the clip bracket around the two inner rects.
        let cmds = scene.commands();
        assert!(matches!(cmds[1], DrawCmd::PushClip(_)));
        assert!(matches!(cmds[4], DrawCmd::PopClip));
        let frame = scene.into_vector_frame();
        // Root group: rect + clipped group.
        assert_eq!(frame.root.children.len(), 2);
        let clipped = match &frame.root.children[1] {
            Node::Group(g) => g,
            _ => panic!("expected a clipped group as the second child"),
        };
        assert!(clipped.clip.is_some(), "nested group carries the clip path");
        assert_eq!(clipped.children.len(), 2, "two clipped rects");
    }

    /// Render `scene` at 1x over an opaque black background.
    fn raster(scene: Scene) -> crate::render::Pixmap {
        use crate::geometry::ScaleFactor;
        use crate::render::software::SoftwareRenderer;
        SoftwareRenderer::new()
            .background(Color::BLACK)
            .render(scene, ScaleFactor::IDENTITY)
    }

    const RED: Color = Color::rgb(255, 0, 0);

    #[test]
    fn a_layer_translates_what_it_holds() {
        use crate::geometry::Vec2;
        let mut scene = Scene::new(Size::new(40.0, 40.0));
        scene.push_layer(Affine::translate(Vec2::new(20.0, 20.0)), 1.0);
        scene.fill_rect(Rect::from_xywh(0.0, 0.0, 10.0, 10.0), RED);
        scene.pop_layer();
        assert!(scene.has_effects());
        let out = raster(scene);
        assert_eq!(out.pixel(25, 25), Some([255, 0, 0, 255]));
        assert_eq!(out.pixel(5, 5), Some([0, 0, 0, 255]));
    }

    #[test]
    fn a_layer_rotates_about_a_point() {
        use crate::geometry::Vec2;
        // A horizontal bar through the middle, turned 90° about the center,
        // stands upright.
        let about = Affine::translate(Vec2::new(-20.0, -20.0))
            .then(Affine::rotate(std::f64::consts::FRAC_PI_2))
            .then(Affine::translate(Vec2::new(20.0, 20.0)));
        let mut scene = Scene::new(Size::new(40.0, 40.0));
        scene.push_layer(about, 1.0);
        scene.fill_rect(Rect::from_xywh(10.0, 18.0, 20.0, 4.0), RED);
        scene.pop_layer();
        let out = raster(scene);
        assert_eq!(out.pixel(20, 12), Some([255, 0, 0, 255]), "now vertical");
        assert_eq!(out.pixel(20, 27), Some([255, 0, 0, 255]), "now vertical");
        assert_eq!(
            out.pixel(12, 20),
            Some([0, 0, 0, 255]),
            "no longer horizontal"
        );
    }

    #[test]
    fn nested_layers_compose_inner_first() {
        use crate::geometry::Vec2;
        let mut scene = Scene::new(Size::new(40.0, 40.0));
        scene.push_layer(Affine::translate(Vec2::new(20.0, 0.0)), 1.0);
        scene.push_layer(Affine::scale(2.0, 2.0), 1.0);
        // (1, 1, 2, 2) → scaled to (2, 2, 4, 4) → moved to (22, 2, 4, 4).
        scene.fill_rect(Rect::from_xywh(1.0, 1.0, 2.0, 2.0), RED);
        scene.pop_layer();
        scene.pop_layer();
        let out = raster(scene);
        assert_eq!(out.pixel(23, 3), Some([255, 0, 0, 255]));
        assert_eq!(out.pixel(25, 5), Some([255, 0, 0, 255]));
        assert_eq!(out.pixel(1, 1), Some([0, 0, 0, 255]));
        assert_eq!(out.pixel(27, 7), Some([0, 0, 0, 255]));
    }

    /// Two overlapping opaque children at 50% group opacity read as one
    /// half-transparent shape: the overlap is no darker than the rest.
    #[test]
    fn layer_opacity_composites_as_a_group() {
        let mut scene = Scene::new(Size::new(40.0, 20.0));
        scene.push_layer(Affine::IDENTITY, 0.5);
        scene.fill_rect(Rect::from_xywh(0.0, 0.0, 25.0, 20.0), RED);
        scene.fill_rect(Rect::from_xywh(15.0, 0.0, 25.0, 20.0), RED);
        scene.pop_layer();
        assert!(scene.has_effects());
        let out = raster(scene);
        let alone = out.pixel(5, 10).unwrap();
        let overlap = out.pixel(20, 10).unwrap();
        assert_eq!(alone, overlap, "no seam where the children overlap");
        assert!(
            (120..=136).contains(&alone[0]),
            "half red over black: {alone:?}"
        );
    }

    #[test]
    fn a_clipped_fading_layer_composites_overlapping_sprites_once() {
        use crate::geometry::{PhysicalSize, Vec2};
        use crate::render::{ImageOptions, Pixmap};
        let image = Arc::new(Pixmap::from_rgba8(
            PhysicalSize::new(1, 1),
            vec![255, 0, 0, 255],
        ));
        let mut scene = Scene::new(Size::new(120.0, 100.0));
        scene.push_clip(Rect::from_xywh(42.0, 54.0, 25.0, 12.0));
        scene.push_layer(Affine::translate(Vec2::new(40.0, 50.0)), 0.5);
        for x in [0.0, 10.0] {
            scene.draw_image_region(
                Rect::from_xywh(0.0, 0.0, 1.0, 1.0),
                Rect::from_xywh(x, 0.0, 20.0, 20.0),
                &image,
                &ImageOptions::new().nearest(),
            );
        }
        scene.pop_layer();
        scene.pop_clip();
        let out = raster(scene);
        for y in 48..72 {
            for x in 38..72 {
                let red = if (42..67).contains(&x) && (54..66).contains(&y) {
                    128
                } else {
                    0
                };
                assert_eq!(out.pixel(x, y), Some([red, 0, 0, 255]), "at {x}, {y}");
            }
        }
    }

    #[test]
    fn a_clip_inside_a_layer_moves_with_it() {
        use crate::geometry::Vec2;
        let mut scene = Scene::new(Size::new(40.0, 40.0));
        scene.push_layer(Affine::translate(Vec2::new(20.0, 0.0)), 1.0);
        scene.push_clip(Rect::from_xywh(0.0, 0.0, 10.0, 10.0));
        scene.fill_rect(Rect::from_xywh(0.0, 0.0, 40.0, 40.0), RED);
        scene.pop_clip();
        scene.pop_layer();
        let out = raster(scene);
        assert_eq!(
            out.pixel(25, 5),
            Some([255, 0, 0, 255]),
            "inside the moved clip"
        );
        assert_eq!(out.pixel(5, 5), Some([0, 0, 0, 255]), "where the clip was");
        assert_eq!(out.pixel(25, 15), Some([0, 0, 0, 255]), "below the clip");
    }

    #[test]
    fn mismatched_pops_are_ignored_and_open_layers_close() {
        let mut scene = Scene::new(Size::new(10.0, 10.0));
        scene.push_layer(Affine::IDENTITY, 0.5);
        scene.pop_clip(); // not a clip: ignored
        scene.fill_rect(Rect::from_xywh(0.0, 0.0, 10.0, 10.0), RED);
        assert_eq!(scene.commands().len(), 2, "the stray pop records nothing");
        let frame = scene.into_vector_frame();
        let Node::Group(g) = &frame.root.children[0] else {
            panic!("the open layer closes into a group");
        };
        assert_eq!(g.opacity, 0.5);
        assert_eq!(g.children.len(), 1);
    }

    #[test]
    fn fill_viewport_paints_placeholder_and_records_command() {
        let mut scene = Scene::new(Size::new(200.0, 100.0));
        let r = Rect::from_xywh(10.0, 10.0, 80.0, 60.0);
        scene.fill_viewport(r, 7, Color::rgb(0x20, 0x24, 0x2c));
        // A placeholder fill node is emitted so the CPU raster shows the area.
        assert_eq!(scene.len(), 1);
        // The structured command carries the rect + id for the compositor.
        let cmds = scene.commands();
        assert_eq!(cmds.len(), 1);
        assert!(matches!(cmds[0], DrawCmd::Viewport { id, rect } if id == 7 && rect == r));
    }

    #[test]
    fn zero_radius_round_rect_is_plain_rect() {
        let path = round_rect_path(Rect::from_xywh(0.0, 0.0, 10.0, 10.0), 0.0);
        // Plain rect: move + 3 lines + close == 5 commands.
        assert_eq!(path.commands.len(), 5);
    }

    #[test]
    fn round_rect_has_corner_curves() {
        let path = round_rect_path(Rect::from_xywh(0.0, 0.0, 20.0, 20.0), 4.0);
        let cubics = path
            .commands
            .iter()
            .filter(|c| matches!(c, oxideav_core::PathCommand::CubicCurveTo { .. }))
            .count();
        assert_eq!(cubics, 4);
        let _ = Point::ORIGIN;
    }
}
