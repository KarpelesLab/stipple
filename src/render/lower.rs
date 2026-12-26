//! Lowering a [`Scene`]'s nodes for one area of it.
//!
//! Two things happen on the way to the rasterizer:
//!
//! - **Culling.** When only part of the scene is rasterized (an area repaint,
//!   or one band of a tiled full render), everything that can't touch that
//!   area is dropped first. The rasterizer works on canvas-sized masks for
//!   every primitive, so a primitive outside the area still costs a mask the
//!   size of the area; dropping it costs a bounding-box test.
//! - **Deferred content.** Bitmaps and canvases are recorded as placeholders
//!   and only turned into nodes here: a bitmap is copied (only the part that
//!   shows in the area), and a canvas's paint callback runs with the part of
//!   it that is being rasterized. So painting a scene copies no pixels, a
//!   cloned scene shares its bitmaps, and a canvas paints only what is
//!   needed.

use crate::geometry::{PhysicalSize, Rect, Vec2};
use crate::render::canvas::{Canvas, CanvasPaint};
use crate::render::glyphs::GlyphDraw;
use crate::render::scene::Scene;
use crate::render::sprite::{ExternalDraw, SpriteDraw, YuvDraw};
use crate::render::{BlendMode, Filter, ImageOptions, Pixmap, SoftwareRenderer};
use oxideav_core::{
    Group, ImageRef, Node, Path, PathCommand, Rect as OxRect, Transform2D, VideoFrame, VideoPlane,
};
use std::cell::{OnceCell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

thread_local! {
    /// External images, YUV pictures and blend scopes this thread drew on
    /// the CPU so far, for the GPU's canvas cache: a canvas that draws one
    /// is drawn on the GPU instead (an external image is better imported
    /// than read back, a YUV picture converted in a shader than on the CPU;
    /// a blend scope blends with what is under the canvas, which a texture
    /// of the canvas alone doesn't hold).
    static EXTERNALS_DRAWN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many external images and blend scopes this thread has drawn on the
/// CPU so far.
#[cfg_attr(not(feature = "gpu"), allow(dead_code))]
pub(crate) fn externals_drawn() -> u64 {
    EXTERNALS_DRAWN.with(|n| n.get())
}

/// Content recorded by a [`Scene`] as a placeholder, made into nodes when the
/// scene is lowered.
#[derive(Clone)]
pub(crate) enum Deferred {
    /// A straight-alpha RGBA bitmap.
    Image(Arc<Pixmap>),
    /// A canvas: `paint` draws `bounds` (in the coordinates the placeholder
    /// sits in) at `scale` physical pixels per logical pixel.
    Canvas {
        bounds: Rect,
        paint: CanvasPaint,
        scale: f64,
        /// The element's [`CanvasId`](crate::core::CanvasId), when it came
        /// from one (the GPU renderers keep such a canvas as a texture).
        #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
        id: Option<crate::core::CanvasId>,
    },
    /// A region of a bitmap ([`Scene::draw_image_region`]).
    Sprite(SpriteDraw),
    /// A scene drawn at a resolution of its own, then scaled into the
    /// placeholder ([`Scene::draw_offscreen`]).
    Offscreen(Rc<Offscreen>),
    /// A region of an image in another API's memory
    /// ([`Scene::draw_external_region`]).
    External(ExternalDraw),
    /// A region of a YUV picture in memory ([`Scene::draw_yuv_image_region`]).
    Yuv(YuvDraw),
    /// A glyph run, shaped and placed ([`Scene::fill_glyph_run`]).
    Glyphs(Rc<GlyphDraw>),
    /// A blend scope ([`Scene::push_blend`]): `nodes` (in the coordinates
    /// the placeholder sits in, their own placeholders in the same scene's
    /// table), each blended with `mode`. `oxideav`'s groups carry no blend
    /// mode, so the scope is Stipple's own, kept beside the node tree.
    Blend {
        mode: BlendMode,
        nodes: Rc<Vec<Node>>,
    },
}

/// What a lowering for the software compositor leaves to it (each as a
/// marker node, see `render::blit`): image regions, glyph runs, and blend
/// scopes (each with its nodes, lowered).
#[derive(Default)]
pub(crate) struct Blits {
    pub sprites: Vec<SpriteDraw>,
    pub glyphs: Vec<Rc<GlyphDraw>>,
    pub blends: Vec<(BlendMode, Vec<Node>)>,
}

impl Blits {
    pub(crate) fn is_empty(&self) -> bool {
        self.sprites.is_empty() && self.glyphs.is_empty() && self.blends.is_empty()
    }
}

/// What [`Scene::draw_offscreen`] records: `content` drawn into exactly
/// `pixels`, then scaled into the placeholder's bounds with `filter`.
pub(crate) struct Offscreen {
    pub content: Scene,
    pub pixels: PhysicalSize,
    pub filter: Filter,
    /// The content rasterized on the CPU, once, for the renderers that
    /// draw it as a bitmap.
    rendered: OnceCell<Arc<Pixmap>>,
}

impl Offscreen {
    pub(crate) fn new(content: Scene, pixels: PhysicalSize, filter: Filter) -> Self {
        Self {
            content,
            pixels,
            filter,
            rendered: OnceCell::new(),
        }
    }

    /// The content as a bitmap of `pixels`, rasterized by the software
    /// renderer (its fast blits) the first time it's asked for.
    pub(crate) fn rendered(&self) -> Arc<Pixmap> {
        self.rendered
            .get_or_init(|| {
                let size = self.content.logical_size();
                let view = Rect::from_xywh(0.0, 0.0, size.width, size.height);
                Arc::new(SoftwareRenderer::new().render_area(&self.content, view, self.pixels))
            })
            .clone()
    }

    /// The rendered bitmap as an image region drawn whole with the filter.
    pub(crate) fn sprite(&self) -> Option<SpriteDraw> {
        let image = self.rendered();
        let s = image.size();
        let src = Rect::from_xywh(0.0, 0.0, s.width as f64, s.height as f64);
        let mut opts = ImageOptions::new();
        opts.filter = self.filter;
        SpriteDraw::new(image, src, &opts)
    }
}

impl std::fmt::Debug for Deferred {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Deferred::Image(p) => f.debug_tuple("Image").field(&p.size()).finish(),
            Deferred::Canvas { bounds, .. } => {
                f.debug_struct("Canvas").field("bounds", bounds).finish()
            }
            Deferred::Sprite(s) => f.debug_tuple("Sprite").field(&s.src).finish(),
            Deferred::Offscreen(o) => f.debug_tuple("Offscreen").field(&o.pixels).finish(),
            Deferred::External(e) => f.debug_tuple("External").field(&e.src).finish(),
            Deferred::Yuv(y) => f.debug_tuple("Yuv").field(&y.src).finish(),
            Deferred::Glyphs(g) => f.debug_tuple("Glyphs").field(&g.glyphs().len()).finish(),
            Deferred::Blend { mode, nodes } => f
                .debug_tuple("Blend")
                .field(mode)
                .field(&nodes.len())
                .finish(),
        }
    }
}

/// Placeholders are image nodes with no pixel planes whose timestamp carries
/// this tag plus the index into the scene's deferred table.
const TAG: i64 = 0x5354_4950_0000_0000;
const TAG_MASK: i64 = !0xFFFF_FFFF;

/// A placeholder node for deferred entry `index`, covering `bounds`.
pub(crate) fn placeholder(index: usize, bounds: Rect) -> Node {
    Node::Image(ImageRef {
        frame: Box::new(VideoFrame {
            pts: Some(TAG | index as i64),
            planes: Vec::new(),
        }),
        bounds: ox_rect(bounds),
        transform: Transform2D::identity(),
    })
}

pub(crate) fn deferred_index(img: &ImageRef) -> Option<usize> {
    let pts = img.frame.pts?;
    (img.frame.planes.is_empty() && pts & TAG_MASK == TAG).then_some((pts & !TAG_MASK) as usize)
}

/// Image regions lowered for the software compositor are image nodes with no
/// pixel planes whose timestamp carries this tag plus the index into the
/// list of regions the lowering recorded.
const SPRITE_TAG: i64 = 0x5350_5254_0000_0000;

/// A marker for recorded region `index` in place of placeholder `img`.
fn sprite_marker(index: usize, img: &ImageRef) -> Node {
    marker(SPRITE_TAG, index, img)
}

/// A marker tagged `tag` for recorded entry `index` in place of
/// placeholder `img`.
fn marker(tag: i64, index: usize, img: &ImageRef) -> Node {
    Node::Image(ImageRef {
        frame: Box::new(VideoFrame {
            pts: Some(tag | index as i64),
            planes: Vec::new(),
        }),
        bounds: img.bounds,
        transform: img.transform,
    })
}

/// The recorded region a marker stands for.
pub(crate) fn sprite_index(img: &ImageRef) -> Option<usize> {
    let pts = img.frame.pts?;
    (img.frame.planes.is_empty() && pts & TAG_MASK == SPRITE_TAG)
        .then_some((pts & !TAG_MASK) as usize)
}

/// Glyph runs lowered for the software compositor are markers like image
/// regions', with this tag and the index into the runs recorded.
const GLYPHS_TAG: i64 = 0x474C_5950_0000_0000;

/// The recorded glyph run a marker stands for.
pub(crate) fn glyphs_index(img: &ImageRef) -> Option<usize> {
    let pts = img.frame.pts?;
    (img.frame.planes.is_empty() && pts & TAG_MASK == GLYPHS_TAG)
        .then_some((pts & !TAG_MASK) as usize)
}

/// Blend scopes lowered for the software compositor are markers too, with
/// this tag and the index into the scopes recorded.
const BLEND_TAG: i64 = 0x424C_4E44_0000_0000;

/// The recorded blend scope a marker stands for.
pub(crate) fn blend_index(img: &ImageRef) -> Option<usize> {
    let pts = img.frame.pts?;
    (img.frame.planes.is_empty() && pts & TAG_MASK == BLEND_TAG)
        .then_some((pts & !TAG_MASK) as usize)
}

/// How many times to repeat each pixel of a nearest-sampled region drawn
/// through `t` (into `bounds`) so a bilinear rasterizer keeps it blocky.
pub(crate) fn nearest_upscale(sprite: &SpriteDraw, bounds: &OxRect, t: &Transform2D) -> u32 {
    let sx = t.a.hypot(t.b) * bounds.width / sprite.width() as f32;
    let sy = t.c.hypot(t.d) * bounds.height / sprite.height() as f32;
    (sx.max(sy).ceil() as u32).clamp(1, 8)
}

fn ox_rect(r: Rect) -> OxRect {
    OxRect {
        x: r.min_x() as f32,
        y: r.min_y() as f32,
        width: r.width() as f32,
        height: r.height() as f32,
    }
}

/// An axis-aligned box as `[x0, y0, x1, y1]`.
pub(crate) type Bounds = [f32; 4];

fn intersects(a: &Bounds, b: &Bounds) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// The box around `b` mapped by `t`.
pub(crate) fn map_bounds(t: &Transform2D, b: Bounds) -> Bounds {
    if t.b == 0.0 && t.c == 0.0 {
        let (x0, x1) = (t.a * b[0] + t.e, t.a * b[2] + t.e);
        let (y0, y1) = (t.d * b[1] + t.f, t.d * b[3] + t.f);
        return [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)];
    }
    let corners = [(b[0], b[1]), (b[2], b[1]), (b[0], b[3]), (b[2], b[3])];
    let mut out = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    for (x, y) in corners {
        let p = t.apply(oxideav_core::Point { x, y });
        out[0] = out[0].min(p.x);
        out[1] = out[1].min(p.y);
        out[2] = out[2].max(p.x);
        out[3] = out[3].max(p.y);
    }
    out
}

/// The box around every point and control point of `path` (curves stay
/// inside their control points; an arc is padded by its radius).
pub(crate) fn path_bounds(path: &Path) -> Option<Bounds> {
    let mut b = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    let mut add = |p: &oxideav_core::Point, pad: f32| {
        b[0] = b[0].min(p.x - pad);
        b[1] = b[1].min(p.y - pad);
        b[2] = b[2].max(p.x + pad);
        b[3] = b[3].max(p.y + pad);
    };
    for c in &path.commands {
        match c {
            PathCommand::MoveTo(p) | PathCommand::LineTo(p) => add(p, 0.0),
            PathCommand::QuadCurveTo { control, end } => {
                add(control, 0.0);
                add(end, 0.0);
            }
            PathCommand::CubicCurveTo { c1, c2, end } => {
                add(c1, 0.0);
                add(c2, 0.0);
                add(end, 0.0);
            }
            PathCommand::ArcTo { rx, ry, end, .. } => add(end, rx.abs().max(ry.abs()) * 2.0),
            PathCommand::Close => {}
            // A future command: no bound.
            #[allow(unreachable_patterns)]
            _ => return None,
        }
    }
    (b[0] <= b[2]).then_some(b)
}

/// Whether `path` is an upright rectangle: a move, three lines along the
/// axes and a close (what [`Scene::push_clip`] makes).
pub(crate) fn is_rect(path: &Path) -> bool {
    let [
        PathCommand::MoveTo(a),
        PathCommand::LineTo(b),
        PathCommand::LineTo(c),
        PathCommand::LineTo(d),
        PathCommand::Close,
    ] = path.commands.as_slice()
    else {
        return false;
    };
    [a, b, c, d, a]
        .windows(2)
        .all(|w| w[0].x == w[1].x || w[0].y == w[1].y)
}

/// The rounded rectangle `path` is (what `render::scene::round_rect_path` makes), as its
/// box and corner radius.
pub(crate) fn as_round_rect(path: &Path) -> Option<([f32; 4], f32)> {
    let [
        PathCommand::MoveTo(start),
        PathCommand::LineTo(_),
        PathCommand::CubicCurveTo { end: corner, .. },
        ..,
    ] = path.commands.as_slice()
    else {
        return None;
    };
    if path.commands.len() != 10 {
        return None;
    }
    // Start sits at (x0 + r, y0); the first corner ends at (x1, y0 + r).
    let r = corner.y - start.y;
    let (x0, y0, x1) = (start.x - r, start.y, corner.x);
    let PathCommand::LineTo(bottom) = path.commands[3] else {
        return None;
    };
    let y1 = bottom.y + r;
    if r <= 0.0 || x1 <= x0 || y1 <= y0 {
        return None;
    }
    let rect = Rect::from_xywh(x0 as f64, y0 as f64, (x1 - x0) as f64, (y1 - y0) as f64);
    let again = crate::render::scene::round_rect_commands(rect, r as f64)?;
    let close = |a: &oxideav_core::Point, b: &oxideav_core::Point| {
        (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3
    };
    let same = again.len() == path.commands.len()
        && again.iter().zip(&path.commands).all(|pair| match pair {
            (PathCommand::MoveTo(a), PathCommand::MoveTo(b))
            | (PathCommand::LineTo(a), PathCommand::LineTo(b)) => close(a, b),
            (
                PathCommand::CubicCurveTo {
                    c1: a1,
                    c2: a2,
                    end: a3,
                },
                PathCommand::CubicCurveTo {
                    c1: b1,
                    c2: b2,
                    end: b3,
                },
            ) => close(a1, b1) && close(a2, b2) && close(a3, b3),
            (PathCommand::Close, PathCommand::Close) => true,
            _ => false,
        });
    same.then_some(([x0, y0, x1, y1], r))
}

/// How far inside a rect clip what it holds must stay for the clip to change
/// nothing, in the group's units: two pixels at a scale of 1/2 or more, so a
/// pixel the content touches is one the clip covers wholly (the clip's
/// anti-aliased edge would otherwise lighten content that reaches it).
const HOLD_MARGIN: f32 = 2.0;

/// Whether the rect or rounded rect `clip` holds everything `children` draw
/// (in the same coordinates), with [`HOLD_MARGIN`] to spare: the clip then
/// clips nothing. (A text field rounded by its theme holds its text well
/// inside its corners: dropped, its text keeps the compositor's fast path,
/// and on the GPU it takes none of the rounded clips' slots.)
pub(crate) fn holds(clip: &Path, children: &[Node]) -> bool {
    let round = as_round_rect(clip);
    if round.is_none() && !is_rect(clip) {
        return false;
    }
    let (Some(c), Some(b)) = (path_bounds(clip), subtree_bounds(children)) else {
        return false;
    };
    let m = HOLD_MARGIN;
    let inside = b[0] >= c[0] + m && b[1] >= c[1] + m && b[2] <= c[2] - m && b[3] <= c[3] - m;
    let Some((c, r)) = round.filter(|_| inside) else {
        return inside;
    };
    // The rounded rect is convex: it holds the box (grown by the margin)
    // when it holds its corners. A corner is in the rounded part when it
    // is within `r` of both edges, held when within `r` of the arc's center.
    [(b[0], b[1]), (b[2], b[1]), (b[0], b[3]), (b[2], b[3])]
        .iter()
        .all(|&(x, y)| {
            let dx = (c[0] + r - x).max(x - (c[2] - r)).max(0.0);
            let dy = (c[1] + r - y).max(y - (c[3] - r)).max(0.0);
            dx.hypot(dy) <= (r - m).max(0.0)
        })
}

/// The inverse of `t`, if it has one.
pub(crate) fn invert(t: &Transform2D) -> Option<Transform2D> {
    let det = t.a * t.d - t.b * t.c;
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    let (a, b, c, d) = (t.d / det, -t.b / det, -t.c / det, t.a / det);
    Some(Transform2D {
        a,
        b,
        c,
        d,
        e: -(a * t.e + c * t.f),
        f: -(b * t.e + d * t.f),
    })
}

/// Slack for rounding when testing a primitive's box against the view, in
/// logical pixels. (Coverage comes only from geometry inside a pixel, so a box
/// that ends where the view starts adds nothing to it.)
const MARGIN: f32 = 0.01;

/// Lowers nodes for an area of a scene. `view` is the area in the scene's
/// root (logical-pixel) coordinates, or `None` to keep everything.
pub(crate) struct Lower<'a> {
    pub deferred: &'a [Deferred],
    pub view: Option<Bounds>,
    /// Where image regions are recorded for the software compositor (each
    /// left as a marker node); without it they become plain image nodes.
    pub sprites: Option<&'a RefCell<Blits>>,
}

impl Lower<'_> {
    /// The area `view` as a [`Lower`] view, padded for rounding.
    pub(crate) fn view_of(view: Rect) -> Bounds {
        [
            view.min_x() as f32 - MARGIN,
            view.min_y() as f32 - MARGIN,
            view.max_x() as f32 + MARGIN,
            view.max_y() as f32 + MARGIN,
        ]
    }

    /// Lower `nodes`, drawn through `t` (their coordinates to the root's).
    pub(crate) fn nodes(&self, nodes: &[Node], t: &Transform2D) -> Vec<Node> {
        nodes.iter().filter_map(|n| self.node(n, t)).collect()
    }

    fn visible(&self, local: Option<Bounds>, t: &Transform2D) -> bool {
        match (&self.view, local) {
            (Some(view), Some(b)) => intersects(&map_bounds(t, b), view),
            _ => true,
        }
    }

    fn node(&self, node: &Node, t: &Transform2D) -> Option<Node> {
        match node {
            Node::Path(p) => {
                if self.view.is_some() {
                    let pad = p.stroke.as_ref().map_or(0.0, |s| {
                        // Miter corners can reach `miter_limit / 2` widths
                        // out; square caps √2 / 2.
                        s.width * s.miter_limit.max(1.5) / 2.0
                    });
                    let b = path_bounds(&p.path)
                        .map(|b| [b[0] - pad, b[1] - pad, b[2] + pad, b[3] + pad]);
                    if !self.visible(b, t) {
                        return None;
                    }
                }
                Some(node.clone())
            }
            Node::Image(img) => match deferred_index(img) {
                Some(i) => self.materialize(i, img, t),
                None => {
                    let local = t.compose(&img.transform);
                    let r = img.bounds;
                    self.visible(Some([r.x, r.y, r.x + r.width, r.y + r.height]), &local)
                        .then(|| node.clone())
                }
            },
            Node::Group(g) => {
                let local = t.compose(&g.transform);
                if self.view.is_some()
                    && let Some(clip) = &g.clip
                    && !self.visible(path_bounds(clip), &local)
                {
                    return None;
                }
                if g.cache_key.is_some() {
                    // A glyph the GPU caches as a bitmap: keep or drop it
                    // whole, without its key. oxideav-raster renders a keyed
                    // group it hasn't seen into a canvas-sized buffer, keys
                    // it by position too, and each frame gets a new
                    // renderer, so the key only ever costs a full-canvas
                    // allocation per glyph. Its outline fills directly.
                    if self.view.is_some() && !self.visible(subtree_bounds(&g.children), &local) {
                        return None;
                    }
                    return Some(Node::Group(Group {
                        cache_key: None,
                        ..g.clone()
                    }));
                }
                let children = self.nodes(&g.children, &local);
                if children.is_empty() && !g.children.is_empty() {
                    return None;
                }
                // A rect clip around the whole view clips nothing the view
                // doesn't, and costs a mask the size of the area for every
                // primitive under it.
                // Nor does one around everything under it (a clipped row
                // whose content sits inside it).
                let clip = g
                    .clip
                    .clone()
                    .filter(|c| !self.covers_view(c, &local) && !holds(c, &children));
                Some(Node::Group(Group {
                    transform: g.transform,
                    opacity: g.opacity,
                    clip,
                    children,
                    cache_key: None,
                }))
            }
            // Soft masks and future node kinds: kept as they are.
            _ => Some(node.clone()),
        }
    }

    /// Whether `clip`, drawn through `t`, is an upright rectangle holding the
    /// whole view.
    fn covers_view(&self, clip: &Path, t: &Transform2D) -> bool {
        let Some(view) = self.view else {
            return false;
        };
        if t.b != 0.0 || t.c != 0.0 || !is_rect(clip) {
            return false;
        }
        let Some(b) = path_bounds(clip) else {
            return false;
        };
        let r = map_bounds(t, b);
        r[0] <= view[0] && r[1] <= view[1] && r[2] >= view[2] && r[3] >= view[3]
    }

    /// Turn placeholder `img` for deferred entry `index` into nodes.
    fn materialize(&self, index: usize, img: &ImageRef, t: &Transform2D) -> Option<Node> {
        let r = img.bounds;
        let local = t.compose(&img.transform);
        if !self.visible(Some([r.x, r.y, r.x + r.width, r.y + r.height]), &local) {
            return None;
        }
        match self.deferred.get(index)? {
            Deferred::Image(pixmap) => Some(self.image(pixmap, img, &local)),
            Deferred::Canvas {
                bounds,
                paint,
                scale,
                ..
            } => self.canvas(*bounds, paint, *scale, &local),
            Deferred::Sprite(sprite) => Some(self.sprite(sprite, img, &local)),
            Deferred::Offscreen(o) => Some(self.sprite(&o.sprite()?, img, &local)),
            // Drawn as its pixels read on the CPU.
            Deferred::External(e) => {
                EXTERNALS_DRAWN.with(|n| n.set(n.get() + 1));
                Some(self.sprite(&e.sprite()?, img, &local))
            }
            // Drawn as the picture converted on the CPU (a GPU renderer's
            // canvas is better drawn on the GPU, which converts it there).
            Deferred::Yuv(y) => {
                EXTERNALS_DRAWN.with(|n| n.set(n.get() + 1));
                Some(self.sprite(&y.sprite()?, img, &local))
            }
            Deferred::Glyphs(g) => Some(match self.sprites {
                Some(sink) => {
                    let mut sink = sink.borrow_mut();
                    sink.glyphs.push(g.clone());
                    marker(GLYPHS_TAG, sink.glyphs.len() - 1, img)
                }
                None => g.node(),
            }),
            Deferred::Blend { mode, nodes } => {
                let children = self.nodes(nodes, t);
                if children.is_empty() {
                    return None;
                }
                if *mode != BlendMode::Normal {
                    EXTERNALS_DRAWN.with(|n| n.set(n.get() + 1));
                }
                Some(match self.sprites {
                    Some(sink) => {
                        let mut sink = sink.borrow_mut();
                        sink.blends.push((*mode, children));
                        marker(BLEND_TAG, sink.blends.len() - 1, img)
                    }
                    // `oxideav` nodes have no blend modes: source-over.
                    None => Node::Group(Group {
                        children,
                        ..Group::new()
                    }),
                })
            }
        }
    }

    /// Image region `sprite` in place of placeholder `img`: recorded for
    /// the compositor's blits, or a plain image node.
    fn sprite(&self, sprite: &SpriteDraw, img: &ImageRef, local: &Transform2D) -> Node {
        match self.sprites {
            Some(sink) => {
                let mut sink = sink.borrow_mut();
                sink.sprites.push(sprite.clone());
                sprite_marker(sink.sprites.len() - 1, img)
            }
            None => {
                // Assume a 2× display: hard pixels at either density.
                let k = nearest_upscale(sprite, &img.bounds, local) * 2;
                sprite.to_node(img.bounds, img.transform, k)
            }
        }
    }

    /// `pixmap` as an image node in place of `img`: only the part that shows
    /// in the view (plus a margin for filtering) when it's drawn upright.
    fn image(&self, pixmap: &Pixmap, img: &ImageRef, local: &Transform2D) -> Node {
        let (pw, ph) = (pixmap.size().width, pixmap.size().height);
        let b = img.bounds;
        let full = || {
            Node::Image(ImageRef {
                frame: Box::new(pixmap.to_video_frame()),
                bounds: b,
                transform: img.transform,
            })
        };
        let Some(view) = self.view else {
            return full();
        };
        if pw == 0 || ph == 0 || b.width <= 0.0 || b.height <= 0.0 {
            return full();
        }
        if local.b != 0.0 || local.c != 0.0 {
            return full();
        }
        let Some(inv) = invert(local) else {
            return full();
        };
        // The view in the image's own coordinates, then in source pixels.
        let v = map_bounds(&inv, view);
        let (sx, sy) = (pw as f32 / b.width, ph as f32 / b.height);
        const PAD: f32 = 2.0;
        let col0 = (((v[0] - b.x) * sx).floor() - PAD).clamp(0.0, pw as f32) as u32;
        let col1 = (((v[2] - b.x) * sx).ceil() + PAD).clamp(0.0, pw as f32) as u32;
        let row0 = (((v[1] - b.y) * sy).floor() - PAD).clamp(0.0, ph as f32) as u32;
        let row1 = (((v[3] - b.y) * sy).ceil() + PAD).clamp(0.0, ph as f32) as u32;
        if (col0, row0, col1, row1) == (0, 0, pw, ph) || col1 <= col0 || row1 <= row0 {
            return full();
        }
        let (cw, stride) = ((col1 - col0) as usize * 4, pixmap.stride());
        let src = pixmap.as_bytes();
        let mut data = Vec::with_capacity(cw * (row1 - row0) as usize);
        for y in row0 as usize..row1 as usize {
            let at = y * stride + col0 as usize * 4;
            data.extend_from_slice(&src[at..at + cw]);
        }
        Node::Image(ImageRef {
            frame: Box::new(VideoFrame {
                pts: None,
                planes: vec![VideoPlane { stride: cw, data }],
            }),
            bounds: OxRect {
                x: b.x + col0 as f32 / sx,
                y: b.y + row0 as f32 / sy,
                width: (col1 - col0) as f32 / sx,
                height: (row1 - row0) as f32 / sy,
            },
            transform: img.transform,
        })
    }

    /// Run a canvas's paint callback for the part of `bounds` in the view,
    /// and lower what it drew, clipped to `bounds`.
    fn canvas(
        &self,
        bounds: Rect,
        paint: &CanvasPaint,
        scale: f64,
        local: &Transform2D,
    ) -> Option<Node> {
        // The part to paint, in the canvas's coordinates.
        let dirty = match (&self.view, invert(local)) {
            (Some(view), Some(inv)) => {
                let [x0, y0, x1, y1] = *view;
                let exact = [x0 + MARGIN, y0 + MARGIN, x1 - MARGIN, y1 - MARGIN];
                let v = map_bounds(&inv, exact);
                let v = Rect::from_xywh(
                    v[0] as f64,
                    v[1] as f64,
                    (v[2] - v[0]) as f64,
                    (v[3] - v[1]) as f64,
                );
                v.intersection(bounds)?
            }
            _ => bounds,
        };
        let origin = bounds.origin;
        let scene = paint_canvas(bounds, paint, scale, dirty);
        let shift = Transform2D::translate(origin.x as f32, origin.y as f32);
        let inner = scene.lower_root_with(self.view, &local.compose(&shift), self.sprites);
        if inner.is_empty() {
            return None;
        }
        let clip = crate::render::scene::rect_path(bounds);
        let clip = (!self.covers_view(&clip, local)).then_some(clip);
        Some(Node::Group(Group {
            clip,
            children: vec![Node::Group(Group {
                transform: shift,
                children: inner,
                ..Group::new()
            })],
            ..Group::new()
        }))
    }
}

/// Run a canvas's `paint` callback for the part `dirty` of `bounds` (both in
/// the coordinates the canvas sits in), at `scale` physical pixels per logical
/// pixel: the scene it drew, in the canvas's own coordinates.
pub(crate) fn paint_canvas(bounds: Rect, paint: &CanvasPaint, scale: f64, dirty: Rect) -> Scene {
    let origin = bounds.origin;
    let mut scene = Scene::new(bounds.size);
    scene.set_scale(scale);
    {
        let dirty = dirty.translate(Vec2::new(-origin.x, -origin.y));
        let mut canvas = Canvas::new(&mut scene, dirty);
        paint(&mut canvas);
    }
    scene
}

/// The box around everything in `nodes` (in their coordinates), or `None` if
/// some of it has no known bound.
pub(crate) fn subtree_bounds(nodes: &[Node]) -> Option<Bounds> {
    let mut out = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    for n in nodes {
        let b = match n {
            Node::Path(p) => {
                let pad = p
                    .stroke
                    .as_ref()
                    .map_or(0.0, |s| s.width * s.miter_limit.max(1.5) / 2.0);
                let b = path_bounds(&p.path)?;
                [b[0] - pad, b[1] - pad, b[2] + pad, b[3] + pad]
            }
            Node::Group(g) => map_bounds(&g.transform, subtree_bounds(&g.children)?),
            Node::Image(i) => {
                let r = i.bounds;
                map_bounds(&i.transform, [r.x, r.y, r.x + r.width, r.y + r.height])
            }
            _ => return None,
        };
        out = [
            out[0].min(b[0]),
            out[1].min(b[1]),
            out[2].max(b[2]),
            out[3].max(b[3]),
        ];
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{PhysicalSize, Point, ScaleFactor, Size};
    use crate::render::{Color, SoftwareRenderer};

    #[test]
    fn placeholders_round_trip_their_index() {
        let Node::Image(img) = placeholder(42, Rect::from_xywh(0.0, 0.0, 1.0, 1.0)) else {
            unreachable!()
        };
        assert_eq!(deferred_index(&img), Some(42));
    }

    #[test]
    fn inverse_undoes_a_transform() {
        let t = Transform2D::translate(5.0, -3.0).compose(&Transform2D::scale(2.0, 4.0));
        let inv = invert(&t).unwrap();
        let p = inv.apply(t.apply(oxideav_core::Point { x: 7.0, y: 9.0 }));
        assert!((p.x - 7.0).abs() < 1e-4 && (p.y - 9.0).abs() < 1e-4);
    }

    /// An area render keeps only what touches the area, and the image it
    /// draws is cropped to it — and still matches the full render there.
    #[test]
    fn an_area_render_culls_and_crops_and_matches() {
        let mut data = Vec::new();
        for y in 0..64u32 {
            for x in 0..64u32 {
                data.extend_from_slice(&[(x * 4) as u8, (y * 4) as u8, 128, 255]);
            }
        }
        let image = Arc::new(Pixmap::from_rgba8(PhysicalSize::new(64, 64), data));
        let make = || {
            let mut s = Scene::new(Size::new(100.0, 100.0));
            s.draw_image(Rect::from_xywh(10.0, 10.0, 64.0, 64.0), image.clone());
            s.fill_rect(Rect::from_xywh(80.0, 80.0, 10.0, 10.0), Color::WHITE);
            s
        };
        let view = Rect::from_xywh(20.0, 30.0, 10.0, 5.0);
        let scene = make();
        let root = scene.lower_root(Some(Lower::view_of(view)), &Transform2D::identity());
        assert_eq!(root.len(), 1, "the far rect is culled");
        let Node::Image(img) = &root[0] else {
            panic!("the image stays")
        };
        assert!(img.frame.planes[0].data.len() < 64 * 64 * 4 / 4, "cropped");

        let r = SoftwareRenderer::new().background(Color::BLACK);
        let full = r.render(make(), ScaleFactor::IDENTITY);
        let area = r.render_area(&make(), view, PhysicalSize::new(10, 5));
        for y in 0..5 {
            for x in 0..10 {
                assert_eq!(area.pixel(x, y), full.pixel(20 + x, 30 + y), "at {x},{y}");
            }
        }
        let _ = Point::ORIGIN;
    }

    /// A rect clip around everything under it (with room to spare) is
    /// dropped: it would cost a mask and clip nothing. One that what it
    /// holds reaches stays, and the render is the same either way.
    #[test]
    fn a_clip_holding_its_content_is_dropped() {
        let make = |inset: f64| {
            let mut s = Scene::new(Size::new(100.0, 100.0));
            s.push_clip(Rect::from_xywh(10.0, 10.0, 60.0, 30.0));
            s.fill_rect(
                Rect::from_xywh(
                    10.0 + inset,
                    10.0 + inset,
                    60.0 - 2.0 * inset,
                    30.0 - 2.0 * inset,
                ),
                Color::WHITE,
            );
            s.pop_clip();
            s
        };
        let clipped = |scene: &Scene| {
            fn any(nodes: &[Node]) -> bool {
                nodes.iter().any(|n| match n {
                    Node::Group(g) => g.clip.is_some() || any(&g.children),
                    _ => false,
                })
            }
            any(&scene.lower_root(None, &Transform2D::identity()))
        };
        assert!(!clipped(&make(4.0)), "content well inside: no clip");
        assert!(clipped(&make(0.0)), "content reaching the edge: clipped");
        assert!(clipped(&make(1.0)), "within the margin: clipped");
        let r = SoftwareRenderer::new().background(Color::BLACK);
        let unclipped = {
            let mut s = Scene::new(Size::new(100.0, 100.0));
            s.fill_rect(Rect::from_xywh(14.0, 14.0, 52.0, 22.0), Color::WHITE);
            s
        };
        let a = r.render(make(4.0), ScaleFactor::new(2.0));
        let b = r.render(unclipped, ScaleFactor::new(2.0));
        assert!(a == b, "the same pixels");
    }

    /// So is a rounded clip whose content stays clear of its corners; one
    /// that reaches into a corner clips it.
    #[test]
    fn a_rounded_clip_holding_its_content_is_dropped() {
        let make = |content: Rect| {
            let mut s = Scene::new(Size::new(100.0, 100.0));
            s.push_round_clip(Rect::from_xywh(10.0, 10.0, 80.0, 24.0), 6.0);
            s.fill_rect(content, Color::WHITE);
            s.pop_clip();
            s.lower_root(None, &Transform2D::identity())
        };
        let clipped = |nodes: &[Node]| {
            nodes
                .iter()
                .any(|n| matches!(n, Node::Group(g) if g.clip.is_some()))
        };
        assert!(!clipped(&make(Rect::from_xywh(18.0, 16.0, 60.0, 12.0))));
        assert!(clipped(&make(Rect::from_xywh(13.0, 13.0, 60.0, 12.0))));
    }

    /// A glyph's cache key is for the GPU: the software rasterizer gets the
    /// outline alone, culled or kept whole as before.
    #[test]
    fn lowering_drops_glyph_cache_keys() {
        let glyph = |x: f64| {
            let mut s = Scene::new(Size::new(100.0, 100.0));
            s.fill_rect(Rect::from_xywh(x, 10.0, 8.0, 8.0), Color::WHITE);
            let Some(Node::Path(p)) = s.lower_root(None, &Transform2D::identity()).pop() else {
                panic!("a rect lowers to a path")
            };
            Node::Group(Group {
                cache_key: Some(7),
                children: vec![Node::Path(p)],
                ..Group::default()
            })
        };
        let mut scene = Scene::new(Size::new(100.0, 100.0));
        scene.push_node(glyph(10.0));
        scene.push_node(glyph(90.0));
        let view = Rect::from_xywh(0.0, 0.0, 50.0, 50.0);
        for (cull, kept) in [(None, 2), (Some(Lower::view_of(view)), 1)] {
            let root = scene.lower_root(cull, &Transform2D::identity());
            assert_eq!(root.len(), kept);
            for node in &root {
                let Node::Group(g) = node else {
                    panic!("the glyph stays a group")
                };
                assert_eq!(g.cache_key, None);
                assert_eq!(g.children.len(), 1);
            }
        }
    }
}
