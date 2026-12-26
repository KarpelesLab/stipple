//! Color glyphs that `oxideav-scribe` doesn't draw: `COLR`/`CPAL` layers
//! (version 0's flat stacks and version 1's paint graphs, as Segoe UI Emoji
//! and Twemoji ship) and `sbix` bitmaps (Apple Color Emoji: PNGs on macOS,
//! Apple's own `emjc` on iOS). Scribe draws `CBDT` bitmaps (Noto Color
//! Emoji) itself.
//!
//! `oxideav-ttf` parses the tables; this turns them into what a scene draws:
//! a vector glyph becomes `oxideav-core` paths in their own paints (and a
//! version 1 composite the scene graph can't draw, a blend mode or most of
//! Porter-Duff's, an image of its two sides drawn into layers and combined
//! as the spec says, in the pixels the glyph is drawn into; a sweep
//! gradient, which `oxideav-raster` doesn't draw from the scene graph, an
//! image of its colors in those pixels), a bitmap glyph a [`Pixmap`]
//! resampled to the pixels it covers. Both are cached, like outlines, so a
//! screen of emoji isn't rebuilt every frame. An outline or a shadow of a
//! vector glyph that isn't plain outlines is drawn from its
//! [`silhouette`]: where its layers ink, grown by the outline's width.

use super::lower::{Bounds, invert, map_bounds, path_bounds};
use super::{Color, Font, Pixmap};
use crate::geometry::{PhysicalSize, Rect};
use oxideav_core::{
    GradientStop, Group, ImageRef, LinearGradient, Node, Paint, Path, PathCommand, PathNode,
    Point as P, RadialGradient, Rect as OxRect, Rgba, SpreadMethod, Transform2D, VideoFrame,
    VideoPlane,
};
use oxideav_ttf::{ColorLine, CompositeMode, Extend, Paint as ColrPaint, PaintRef};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

// Only Apple's systems have a font with `emjc` bitmaps (iOS's Apple Color
// Emoji); the tests run everywhere.
#[cfg(any(target_os = "macos", target_os = "ios", test))]
pub(crate) mod emjc;
mod sbix;

/// A glyph drawn in its own colors.
#[derive(Clone, Debug)]
pub(crate) enum ColorGlyph {
    /// Paths in their own paints, placed as an outline is: the pen at the
    /// origin, y down, in logical pixels at the size asked for.
    Vector(Node),
    /// A bitmap strike's pixels and the box they fill, relative to the pen
    /// (logical pixels, y down).
    Bitmap(Arc<Pixmap>, Rect),
}

/// Whether a face (by stable id) has color tables this module draws.
static HAS_COLOR: Mutex<Option<HashMap<u64, bool>>> = Mutex::new(None);
/// Face, glyph, size (1/64 px), physical pixels per em (1/64), foreground
/// color.
type GlyphKey = (u64, u16, u32, u32, u32);
static GLYPHS: Mutex<Option<HashMap<GlyphKey, Option<ColorGlyph>>>> = Mutex::new(None);
/// Bitmaps resampled to the pixels they're drawn into: face, glyph, width,
/// height.
type ScaledKey = (u64, u16, u32, u32);
static SCALED: Mutex<Option<HashMap<ScaledKey, Arc<Pixmap>>>> = Mutex::new(None);
const MAX_GLYPHS: usize = 4096;
const MAX_SCALED: usize = 1024;

/// How deep a COLR v1 paint graph is followed.
const MAX_DEPTH: usize = 48;

/// The widest and tallest layer a `PaintComposite` is drawn into, in
/// device pixels.
const MAX_LAYER: u32 = 4096;

/// The widest and tallest image of a sweep gradient, in its pixels: a
/// sweep wider than that is drawn on a coarser grid and scaled up (its
/// colors change smoothly round its center; the outlines clipping it stay
/// sharp).
const MAX_SWEEP: u32 = 1024;

/// Silhouettes of color glyphs ([`silhouette`]): the caller's key (glyph,
/// size, color, pass) and the scale (1/64).
type SilhouetteKey = (u64, u32);
static SILHOUETTES: Mutex<Option<HashMap<SilhouetteKey, Node>>> = Mutex::new(None);
const MAX_SILHOUETTES: usize = 1024;

fn lock<T>(m: &Mutex<Option<T>>) -> std::sync::MutexGuard<'_, Option<T>> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn has_color(face: &oxideav_scribe::Face) -> bool {
    let id = crate::render::font::stable_id(face);
    if let Some(&b) = lock(&HAS_COLOR).as_ref().and_then(|m| m.get(&id)) {
        return b;
    }
    let b = face
        .with_font(|f| f.has_color_layers() || f.has_sbix())
        .unwrap_or(false);
    lock(&HAS_COLOR)
        .get_or_insert_with(HashMap::new)
        .insert(id, b);
    b
}

/// Glyph `glyph` of face `face_idx` of `font`'s chain drawn in color at
/// `size` logical pixels, `scale` physical pixels per logical one, with
/// `foreground` where the font asks for the text's color. `None` for a
/// glyph with no color form here (an outline, or a `CBDT` bitmap).
pub(crate) fn color_glyph(
    font: &Font,
    face_idx: u16,
    glyph: u16,
    size: f64,
    scale: f64,
    foreground: Color,
) -> Option<ColorGlyph> {
    let chain = font.chain();
    let face = chain.face(face_idx);
    if size <= 0.0 || !has_color(face) {
        return None;
    }
    let fg = u32::from_be_bytes([foreground.r, foreground.g, foreground.b, foreground.a]);
    let key = (
        crate::render::font::stable_id(face),
        glyph,
        (size * 64.0).round() as u32,
        (size * scale * 64.0).round() as u32,
        fg,
    );
    if let Some(g) = lock(&GLYPHS).as_ref().and_then(|m| m.get(&key)) {
        return g.clone();
    }
    let built = face
        .with_font(|f| build(face, f, glyph, size, size * scale, foreground))
        .ok()
        .flatten();
    let mut cache = lock(&GLYPHS);
    let map = cache.get_or_insert_with(HashMap::new);
    if map.len() >= MAX_GLYPHS {
        map.clear();
    }
    map.insert(key, built.clone());
    built
}

fn build(
    face: &oxideav_scribe::Face,
    font: &oxideav_ttf::Font<'_>,
    glyph: u16,
    size: f64,
    ppem: f64,
    fg: Color,
) -> Option<ColorGlyph> {
    let upem = font.units_per_em().max(1) as f32;
    let s = size as f32 / upem;
    // Font units (y up) to pixels at `size` (y down).
    let to_px = Transform2D {
        a: s,
        b: 0.0,
        c: 0.0,
        d: -s,
        e: 0.0,
        f: 0.0,
    };
    let painter = Painter {
        face,
        font,
        fg: fg.to_oxideav(),
        reach: 4.0 * upem,
    };
    // A glyph with a paint graph is drawn as it paints, even if that is
    // nothing (a `Clear` composite, a source kept out of all of itself).
    if let Some(root) = font
        .color_paint_root(glyph)
        .filter(|&r| font.color_paint(r).is_some())
    {
        // The glyph's clip box (its `ClipList` entry) bounds what it
        // paints, whatever its graph reaches.
        let clip_box = font
            .color_clip_box(glyph)
            .map(|b| [b.x_min, b.y_min, b.x_max, b.y_max].map(|v| v as f32));
        // Font units to the device pixels the glyph is drawn into, where
        // its composites' layers are drawn.
        let k = (ppem / size) as f32;
        let to_device = Transform2D {
            a: s * k,
            d: -s * k,
            ..to_px
        };
        let r = painter.reach;
        let place = Place {
            to_device,
            clip: map_bounds(&to_device, clip_box.unwrap_or([-r, -r, r, r])),
        };
        let mut seen = HashSet::new();
        let mut children = painter.paint(root, 0, &mut seen, place);
        if let (false, Some([x0, y0, x1, y1])) = (children.is_empty(), clip_box) {
            let mut clip = Path::new();
            clip.move_to(P::new(x0, y0))
                .line_to(P::new(x1, y0))
                .line_to(P::new(x1, y1))
                .line_to(P::new(x0, y1))
                .close();
            children = vec![Node::Group(
                Group::new().with_clip(clip).with_children(children),
            )];
        }
        let group = Group::new().with_transform(to_px).with_children(children);
        return Some(ColorGlyph::Vector(Node::Group(group)));
    }
    let layers = font.color_layers(glyph);
    if !layers.is_empty() {
        let children: Vec<Node> = layers
            .iter()
            .filter_map(|l| {
                let path = face.glyph_path(l.layer_glyph_id)?;
                let color = painter.color(l.palette_index, 1.0);
                Some(Node::Path(
                    PathNode::new(path).with_fill(Paint::Solid(color)),
                ))
            })
            .collect();
        if !children.is_empty() {
            let group = Group::new().with_transform(to_px).with_children(children);
            return Some(ColorGlyph::Vector(Node::Group(group)));
        }
    }
    if font.has_sbix() {
        return sbix(face, font, glyph, size, ppem);
    }
    None
}

/// Glyph `glyph`'s `sbix` bitmap at `ppem` physical pixels per em, from
/// the smallest strike at least that big that has it, else the biggest
/// that has it (as Core Text picks; see the `sbix` module), scaled from
/// that strike's size to `size`.
fn sbix(
    face: &oxideav_scribe::Face,
    font: &oxideav_ttf::Font<'_>,
    glyph: u16,
    size: f64,
    ppem: f64,
) -> Option<ColorGlyph> {
    let bytes = face.raw_bytes();
    let header = super::morx::face_header(bytes, face.subfont_index());
    let table = super::morx::find_table(bytes, header, b"sbix")?;
    let g = sbix::Sbix::parse(table, font.glyph_count())?.bitmap(glyph, ppem)?;
    let mut pm = match &g.kind {
        b"png " | b"jpg " => Pixmap::decode(g.data).ok()?,
        #[cfg(any(target_os = "macos", target_os = "ios", test))]
        b"emjc" => emjc::decode(g.data)?,
        _ => return None,
    };
    // `flip`: another glyph's bitmap, mirrored (Apple Color Emoji's people
    // facing right are those facing left).
    if g.flip {
        let stride = pm.stride();
        for row in pm.as_bytes_mut().chunks_exact_mut(stride) {
            let (pixels, _) = row.as_chunks_mut::<4>();
            pixels.reverse();
        }
    }
    let (w, h) = (pm.size().width as f64, pm.size().height as f64);
    if w == 0.0 || h == 0.0 {
        return None;
    }
    // The strike's pixels to logical ones; the offsets are the bitmap's
    // bottom-left corner from the pen, in strike pixels, y up.
    let k = size / g.ppem as f64;
    let (x, y) = (g.origin.0 as f64, g.origin.1 as f64);
    let rect = Rect::from_xywh(x * k, -(y + h) * k, w * k, h * k);
    Some(ColorGlyph::Bitmap(Arc::new(pm), rect))
}

/// `pixmap` (bitmap glyph `glyph` of face `face`) resampled to `size`:
/// averaged down (an emoji strike is mostly bigger than the text), or
/// interpolated up.
pub(crate) fn scaled_bitmap(
    face: u64,
    glyph: u16,
    pixmap: &Arc<Pixmap>,
    size: PhysicalSize,
) -> Arc<Pixmap> {
    if size == pixmap.size() || size.width == 0 || size.height == 0 {
        return pixmap.clone();
    }
    let key = (face, glyph, size.width, size.height);
    if let Some(p) = lock(&SCALED).as_ref().and_then(|m| m.get(&key)) {
        return p.clone();
    }
    let out = Arc::new(resample(pixmap, size));
    let mut cache = lock(&SCALED);
    let map = cache.get_or_insert_with(HashMap::new);
    if map.len() >= MAX_SCALED {
        map.clear();
    }
    map.insert(key, out.clone());
    out
}

/// Resample straight-alpha `src` to `size`: each output pixel the
/// alpha-weighted average of the source area it covers (at least one
/// source pixel wide, so enlarging takes the nearest one, blended at the
/// seams).
pub(crate) fn resample(src: &Pixmap, size: PhysicalSize) -> Pixmap {
    let (sw, sh) = (src.size().width as usize, src.size().height as usize);
    let (dw, dh) = (size.width as usize, size.height as usize);
    let bytes = src.as_bytes();
    let stride = src.stride();
    let fx = sw as f64 / dw as f64;
    let fy = sh as f64 / dh as f64;
    // Source spans (index, weight) covering each output column / row.
    let spans = |n: usize, f: f64, len: usize| -> Vec<Vec<(usize, f64)>> {
        (0..n)
            .map(|i| {
                let (mut a, mut b) = (i as f64 * f, (i + 1) as f64 * f);
                if b - a < 1.0 {
                    let mid = (a + b) / 2.0;
                    a = (mid - 0.5).max(0.0);
                    b = (a + 1.0).min(len as f64);
                }
                let mut out = Vec::new();
                let mut x = a.floor() as usize;
                while (x as f64) < b && x < len {
                    let w = (b.min(x as f64 + 1.0) - a.max(x as f64)).max(0.0);
                    if w > 0.0 {
                        out.push((x, w));
                    }
                    x += 1;
                }
                out
            })
            .collect()
    };
    let cols = spans(dw, fx, sw);
    let rows = spans(dh, fy, sh);
    let mut data = vec![0u8; dw * dh * 4];
    for (y, row) in rows.iter().enumerate() {
        for (x, col) in cols.iter().enumerate() {
            let mut acc = [0.0f64; 4];
            let mut total = 0.0;
            for &(sy, wy) in row {
                for &(sx, wx) in col {
                    let w = wx * wy;
                    let p = &bytes[sy * stride + sx * 4..sy * stride + sx * 4 + 4];
                    let a = p[3] as f64 * w;
                    acc[0] += p[0] as f64 * a;
                    acc[1] += p[1] as f64 * a;
                    acc[2] += p[2] as f64 * a;
                    acc[3] += a;
                    total += w;
                }
            }
            let o = (y * dw + x) * 4;
            if acc[3] > 0.0 {
                for c in 0..3 {
                    data[o + c] = (acc[c] / acc[3]).round().clamp(0.0, 255.0) as u8;
                }
                data[o + 3] = (acc[3] / total).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    Pixmap::from_rgba8(size, data)
}

/// What an outline or a shadow pass draws for vector color glyph `node`
/// (as [`color_glyph`] gives it: logical pixels, the pen at the origin) at
/// `scale` device pixels per logical one: its silhouette, where its layers
/// ink (the alpha it is drawn with, composites' and sweeps' images
/// included), grown by `grow` logical pixels all round, in `color`, as an
/// image in device pixels. `key` names the glyph, its size and colors and
/// the pass (the image is cached under it and the scale).
///
/// `None` for a glyph of plain outlines (paths, in groups that only move
/// them), which the pass strokes as vectors instead (`text::embolden`),
/// and for one too big to draw so.
pub(crate) fn silhouette(
    node: &Node,
    scale: f64,
    grow: f32,
    color: Color,
    key: u64,
) -> Option<Node> {
    if plain(node) || scale <= 0.0 {
        return None;
    }
    let cache_key = (key, (scale * 64.0).round() as u32);
    if let Some(n) = lock(&SILHOUETTES).as_ref().and_then(|m| m.get(&cache_key)) {
        return Some(n.clone());
    }
    let s = scale as f32;
    let t = Transform2D::scale(s, s);
    let b = reach(std::slice::from_ref(node), &t);
    // (Written so that a NaN box draws nothing.)
    if !(b[0] < b[2] && b[1] < b[3]) {
        return Some(Node::Group(Group::new()));
    }
    if !b.iter().all(|v| v.is_finite()) {
        return None;
    }
    // Room to grow into, and a pixel more for antialiasing.
    let r = (grow * s).max(0.0);
    let pad = (r + 1.0).ceil() + 1.0;
    let (x0, y0) = (b[0].floor() - pad, b[1].floor() - pad);
    let (x1, y1) = (b[2].ceil() + pad, b[3].ceil() + pad);
    if x1 - x0 > MAX_LAYER as f32 || y1 - y0 > MAX_LAYER as f32 {
        return None;
    }
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let shift = Transform2D::translate(-x0, -y0).compose(&t);
    // A one-off render: no need for the bitmap cache.
    let frame = oxideav_raster::Renderer::with_cache_capacity(w as u32, h as u32, 1)
        .render_node(node, shift);
    let plane = &frame.planes[0];
    let alpha: Vec<f32> = (0..h)
        .flat_map(|y| {
            let row = &plane.data[y * plane.stride..];
            (0..w).map(move |x| row[x * 4 + 3] as f32 / 255.0)
        })
        .collect();
    let grown = grow_alpha(&alpha, w, h, r);
    let data = grown
        .iter()
        .flat_map(|&a| [color.r, color.g, color.b, (a * 255.0).round() as u8])
        .collect();
    let out = Node::Image(ImageRef {
        frame: Box::new(VideoFrame {
            pts: None,
            planes: vec![VideoPlane {
                stride: w * 4,
                data,
            }],
        }),
        bounds: OxRect {
            x: x0,
            y: y0,
            width: w as f32,
            height: h as f32,
        },
        transform: Transform2D::scale(1.0 / s, 1.0 / s),
    });
    let mut cache = lock(&SILHOUETTES);
    let map = cache.get_or_insert_with(HashMap::new);
    if map.len() >= MAX_SILHOUETTES {
        map.clear();
    }
    map.insert(cache_key, out.clone());
    Some(out)
}

/// Whether `node` is plain outlines: paths, in groups that only move them
/// (no clip, no opacity), whose silhouette is their outlines.
fn plain(node: &Node) -> bool {
    match node {
        Node::Path(_) => true,
        Node::Group(g) => g.clip.is_none() && g.opacity >= 1.0 && g.children.iter().all(plain),
        _ => false,
    }
}

/// `alpha` (`w`×`h`, each `0.0..=1.0`) grown by `r` pixels all round, as a
/// round-joined stroke grows an outline: each pixel takes, from each inked
/// pixel near it, that pixel's alpha plus `r` less the distance between
/// them (an edge pixel's alpha read as how far into it the ink reaches),
/// the most of those, at most 1. `r` 0 leaves it as it is.
fn grow_alpha(alpha: &[f32], w: usize, h: usize, r: f32) -> Vec<f32> {
    if r <= 0.0 {
        return alpha.to_vec();
    }
    // The offsets an inked pixel reaches (its alpha is at most 1), and how
    // far each is.
    let span = (r + 1.0).ceil() as isize;
    let offsets: Vec<(isize, isize, f32)> = (-span..=span)
        .flat_map(|dy| (-span..=span).map(move |dx| (dx, dy)))
        .map(|(dx, dy)| (dx, dy, ((dx * dx + dy * dy) as f32).sqrt()))
        .filter(|&(_, _, d)| d < r + 1.0)
        .collect();
    let at = |x: isize, y: isize| -> Option<usize> {
        (x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h)
            .then(|| y as usize * w + x as usize)
    };
    let mut out = vec![0.0f32; w * h];
    for y in 0..h as isize {
        for x in 0..w as isize {
            let i = y as usize * w + x as usize;
            let a = alpha[i];
            if a <= 0.0 {
                continue;
            }
            out[i] = out[i].max(a + r);
            // A pixel none of whose neighbors has less alpha reaches no
            // pixel further than the neighbor a step nearer it does.
            let lower = [(-1, 0), (1, 0), (0, -1), (0, 1)]
                .iter()
                .any(|&(dx, dy)| at(x + dx, y + dy).is_none_or(|n| alpha[n] < a));
            if !lower {
                continue;
            }
            for &(dx, dy, d) in &offsets {
                let v = a + (r - d);
                if let Some(n) = at(x + dx, y + dy).filter(|_| v > 0.0) {
                    out[n] = out[n].max(v);
                }
            }
        }
    }
    for v in &mut out {
        *v = v.min(1.0);
    }
    out
}

/// Where a paint is drawn: the transform from its units to the device
/// pixels the glyph is drawn into, and the box of them its clips (its
/// glyph's clip box, the outlines it is painted inside) leave it.
#[derive(Clone, Copy)]
struct Place {
    to_device: Transform2D,
    clip: Bounds,
}

impl Place {
    /// For a paint under transform `t`.
    fn transformed(self, t: &Transform2D) -> Self {
        Place {
            to_device: self.to_device.compose(t),
            ..self
        }
    }

    /// For a paint inside `outline` (in this place's units).
    fn within(self, outline: &Path) -> Self {
        match path_bounds(outline) {
            Some(b) => Place {
                clip: intersect(self.clip, map_bounds(&self.to_device, b)),
                ..self
            },
            None => self,
        }
    }
}

/// What a paint's alpha is, where it is simple enough for another paint
/// to be kept inside it (`SrcIn`, `DestIn`) with a clip and an opacity
/// instead of layers: `alpha` throughout `outline` (in the paint's units)
/// and nothing outside it, or `alpha` everywhere if it has none.
struct Cover {
    outline: Option<Path>,
    alpha: f32,
}

/// A sweep (conic) gradient, as `PaintSweepGradient` and
/// `PaintVarSweepGradient` have it (OpenType's `COLR`, "Sweep gradients"):
/// around `center`, the color line laid along the angles from `start` (its
/// 0) to `end` (its 1), in degrees counter-clockwise from the x axis of the
/// glyph's y-up grid (`oxideav-ttf` has turned the font's F2DOT14 values,
/// 180° each and biased by one, into these, its variations folded in).
/// Each ray from the center has the color of its angle, taken in
/// `0.0..360.0`; past the line's first and last stops the colors extend
/// as `extend` says.
struct Sweep {
    /// The center, in font units.
    center: (f32, f32),
    start: f32,
    end: f32,
    /// The color line's stops in offset order: each offset, and its color
    /// (straight alpha).
    stops: Vec<(f32, [u8; 4])>,
    extend: Extend,
}

impl Sweep {
    /// Whether it draws anything: it has a stop, and its ends aren't one
    /// ray unless padded ("If the color line's extend mode is reflect or
    /// repeat and start and end angle are equal, nothing shall be drawn").
    fn draws(&self) -> bool {
        !self.stops.is_empty() && (self.start != self.end || matches!(self.extend, Extend::Pad))
    }

    /// The color at `(x, y)` (font units, y up): its ray's.
    fn at(&self, x: f32, y: f32) -> [u8; 4] {
        let (dx, dy) = (
            x as f64 - self.center.0 as f64,
            y as f64 - self.center.1 as f64,
        );
        // Counter-clockwise from the x axis, in 0..360 (the center's ray is
        // the axis).
        let mut angle = dy.atan2(dx).to_degrees();
        if angle < 0.0 {
            angle += 360.0;
        }
        if angle >= 360.0 {
            angle -= 360.0;
        }
        self.at_angle(angle as f32)
    }

    /// The color of the ray `angle` degrees counter-clockwise from the x
    /// axis.
    fn at_angle(&self, angle: f32) -> [u8; 4] {
        let t = if self.end != self.start {
            (angle - self.start) / (self.end - self.start)
        } else if angle < self.start {
            f32::NEG_INFINITY
        } else {
            f32::INFINITY
        };
        line_color(&self.stops, t, self.extend)
    }
}

/// The color at `t` along a color line of `stops` (in offset order),
/// extended past its first and last stops by `extend`: padded with their
/// colors, or the stretch between them repeated or reflected. Between two
/// stops, their colors mixed straight, as `oxideav-raster` mixes the linear
/// and radial gradients' (two stops at one offset: the first before it, the
/// second from it on). Transparent without a stop.
fn line_color(stops: &[(f32, [u8; 4])], t: f32, extend: Extend) -> [u8; 4] {
    let (Some(&(first, first_color)), Some(&(last, last_color))) = (stops.first(), stops.last())
    else {
        return [0; 4];
    };
    let span = last - first;
    let t = match extend {
        _ if span <= 0.0 || span.is_nan() || !t.is_finite() => t,
        Extend::Pad => t,
        Extend::Repeat => first + (t - first).rem_euclid(span),
        Extend::Reflect => {
            let u = ((t - first) / span).rem_euclid(2.0);
            first + span * if u > 1.0 { 2.0 - u } else { u }
        }
    };
    if t <= first || t.is_nan() {
        return first_color;
    }
    if t >= last {
        return last_color;
    }
    for pair in stops.windows(2) {
        let ((a, from), (b, to)) = (pair[0], pair[1]);
        if t >= a && t < b {
            let k = (t - a) / (b - a);
            return std::array::from_fn(|i| {
                (from[i] as f32 + (to[i] as f32 - from[i] as f32) * k)
                    .round()
                    .clamp(0.0, 255.0) as u8
            });
        }
    }
    last_color
}

/// Turns a COLR v1 paint graph into nodes, in font units (y up).
struct Painter<'f, 'a> {
    face: &'f oxideav_scribe::Face,
    font: &'f oxideav_ttf::Font<'a>,
    fg: Rgba,
    /// How far a fill with no shape of its own (a gradient under a
    /// transform) reaches from the origin.
    reach: f32,
}

impl Painter<'_, '_> {
    /// A palette entry (or the foreground, `0xFFFF`) with `alpha` applied.
    fn color(&self, entry: u16, alpha: f32) -> Rgba {
        let alpha = alpha.clamp(0.0, 1.0);
        match self.font.colr_effective_color(0, entry, alpha) {
            Some([r, g, b, a]) => Rgba::new(r, g, b, a),
            None => Rgba::new(
                self.fg.r,
                self.fg.g,
                self.fg.b,
                (self.fg.a as f32 * alpha).round() as u8,
            ),
        }
    }

    fn stops(&self, line: &ColorLine) -> Vec<GradientStop> {
        line.stops
            .iter()
            .map(|s| GradientStop::new(s.stop_offset, self.color(s.palette_index, s.alpha)))
            .collect()
    }

    fn spread(line: &ColorLine) -> SpreadMethod {
        match line.extend {
            Extend::Pad => SpreadMethod::Pad,
            Extend::Repeat => SpreadMethod::Repeat,
            Extend::Reflect => SpreadMethod::Reflect,
        }
    }

    /// The fill a paint is, if it is one (a solid or a gradient).
    fn fill(&self, paint: &ColrPaint) -> Option<Paint> {
        Some(match paint {
            ColrPaint::Solid {
                palette_index,
                alpha,
            } => Paint::Solid(self.color(*palette_index, *alpha)),
            ColrPaint::LinearGradient {
                color_line,
                x0,
                y0,
                x1,
                y1,
                x2,
                y2,
            } => {
                // The gradient runs from p0 to p1 projected onto the normal
                // of p0→p2 (its color lines are parallel to p0→p2).
                let (rx, ry) = (x2 - x0, y2 - y0);
                let (dx, dy) = (x1 - x0, y1 - y0);
                let (nx, ny) = (ry, -rx);
                let nn = nx * nx + ny * ny;
                let end = if nn > f32::EPSILON {
                    let t = (dx * nx + dy * ny) / nn;
                    P::new(x0 + nx * t, y0 + ny * t)
                } else {
                    P::new(*x1, *y1)
                };
                let mut g = LinearGradient::new(P::new(*x0, *y0), end);
                g.stops = self.stops(color_line);
                g.spread = Self::spread(color_line);
                Paint::LinearGradient(g)
            }
            ColrPaint::RadialGradient {
                color_line,
                x0,
                y0,
                radius0,
                x1,
                y1,
                radius1,
            } => {
                // Between two circles: drawn from the first's center out
                // to the second, the stops moved out by the first's radius.
                let r1 = radius1.max(f32::EPSILON);
                let inner = (radius0 / r1).clamp(0.0, 1.0);
                let mut g = RadialGradient::new(P::new(*x1, *y1), r1);
                g.focal = Some(P::new(*x0, *y0));
                g.stops = self
                    .stops(color_line)
                    .into_iter()
                    .map(|s| GradientStop::new(inner + s.offset * (1.0 - inner), s.color))
                    .collect();
                g.spread = Self::spread(color_line);
                Paint::RadialGradient(g)
            }
            // A sweep gradient isn't a fill the scene graph draws: see
            // `sweep`.
            _ => return None,
        })
    }

    /// A sweep gradient's geometry and colors, if `paint` is one.
    fn sweep_of(&self, paint: &ColrPaint) -> Option<Sweep> {
        let ColrPaint::SweepGradient {
            color_line,
            center_x,
            center_y,
            start_angle_degrees,
            end_angle_degrees,
        } = paint
        else {
            return None;
        };
        Some(Sweep {
            center: (*center_x, *center_y),
            start: *start_angle_degrees,
            end: *end_angle_degrees,
            stops: color_line
                .stops
                .iter()
                .map(|s| {
                    let c = self.color(s.palette_index, s.alpha);
                    (s.stop_offset, [c.r, c.g, c.b, c.a])
                })
                .collect(),
            extend: color_line.extend,
        })
    }

    /// `sweep` filling the device pixels `place` leaves it, as an image:
    /// each pixel the color of the ray through its middle (taken back into
    /// the paint's units, where the angles are), drawn back through the
    /// paint's transform so it lands on those pixels. The scene graph has
    /// no sweep gradient `oxideav-raster` draws.
    fn sweep(sweep: &Sweep, place: Place) -> Vec<Node> {
        let b = place.clip;
        // (Written so that a NaN box draws nothing.)
        if !sweep.draws() || !(b[0] < b[2] && b[1] < b[3]) || !b.iter().all(|v| v.is_finite()) {
            return Vec::new();
        }
        let Some(back) = invert(&place.to_device) else {
            return Vec::new();
        };
        // A pixel more each side, for the clips' antialiased edges.
        let (x0, y0) = (b[0].floor() - 1.0, b[1].floor() - 1.0);
        let (x1, y1) = (b[2].ceil() + 1.0, b[3].ceil() + 1.0);
        // Device pixels per pixel of the image: one, unless there are more
        // than it holds.
        let step = ((x1 - x0).max(y1 - y0) / MAX_SWEEP as f32).max(1.0);
        let (w, h) = (
            ((x1 - x0) / step).ceil() as usize,
            ((y1 - y0) / step).ceil() as usize,
        );
        let mut data = Vec::with_capacity(w * h * 4);
        for j in 0..h {
            for i in 0..w {
                let device = P::new(x0 + (i as f32 + 0.5) * step, y0 + (j as f32 + 0.5) * step);
                let p = back.apply(device);
                data.extend_from_slice(&sweep.at(p.x, p.y));
            }
        }
        vec![Node::Image(ImageRef {
            frame: Box::new(VideoFrame {
                pts: None,
                planes: vec![VideoPlane {
                    stride: w * 4,
                    data,
                }],
            }),
            bounds: OxRect {
                x: x0,
                y: y0,
                width: w as f32 * step,
                height: h as f32 * step,
            },
            transform: back,
        })]
    }

    /// A rectangle wide enough to stand for the whole plane.
    fn plane(&self) -> Path {
        let r = self.reach;
        let mut p = Path::new();
        p.move_to(P::new(-r, -r))
            .line_to(P::new(r, -r))
            .line_to(P::new(r, r))
            .line_to(P::new(-r, r))
            .close();
        p
    }

    /// The nodes `paint` draws, at `place`.
    fn paint(
        &self,
        at: PaintRef,
        depth: usize,
        seen: &mut HashSet<PaintRef>,
        place: Place,
    ) -> Vec<Node> {
        if depth > MAX_DEPTH || !seen.insert(at) {
            return Vec::new();
        }
        let out = self.paint_inner(at, depth, seen, place);
        seen.remove(&at);
        out
    }

    fn paint_inner(
        &self,
        at: PaintRef,
        depth: usize,
        seen: &mut HashSet<PaintRef>,
        place: Place,
    ) -> Vec<Node> {
        let Some(paint) = self.font.color_paint(at) else {
            return Vec::new();
        };
        match paint {
            ColrPaint::ColrLayers { layers } => layers
                .into_iter()
                .flat_map(|l| self.paint(l, depth + 1, seen, place))
                .collect(),
            ColrPaint::Glyph { paint, glyph_id } => {
                let Some(outline) = self.face.glyph_path(glyph_id) else {
                    return Vec::new();
                };
                // A plain fill fills the outline; anything else is drawn
                // clipped to it.
                if let Some(fill) = self.font.color_paint(paint).and_then(|p| self.fill(&p)) {
                    return vec![Node::Path(PathNode::new(outline).with_fill(fill))];
                }
                let children = self.paint(paint, depth + 1, seen, place.within(&outline));
                if children.is_empty() {
                    return children;
                }
                let mut g = Group::new().with_children(children);
                g.clip = Some(outline);
                vec![Node::Group(g)]
            }
            ColrPaint::ColrGlyph { glyph_id } => match self.font.color_paint_root(glyph_id) {
                Some(root) => self.paint(root, depth + 1, seen, place),
                None => Vec::new(),
            },
            ColrPaint::Composite {
                source,
                mode,
                backdrop,
            } => self.composite(source, mode, backdrop, depth, seen, place),
            // A transform; or a fill with no outline around it (under a
            // transform inside a glyph): the whole plane, clipped by the
            // glyph above; a sweep gradient, as much of it as shows.
            other => {
                if let Some((t, child)) = transform_of(&other) {
                    let children = self.paint(child, depth + 1, seen, place.transformed(&t));
                    if children.is_empty() {
                        return children;
                    }
                    return vec![Node::Group(
                        Group::new().with_transform(t).with_children(children),
                    )];
                }
                if let Some(sweep) = self.sweep_of(&other) {
                    return Self::sweep(&sweep, place);
                }
                match self.fill(&other) {
                    Some(fill) => vec![Node::Path(PathNode::new(self.plane()).with_fill(fill))],
                    None => Vec::new(),
                }
            }
        }
    }

    /// A `PaintComposite`, as the OpenType spec has it (the W3C's
    /// Compositing and Blending, the result drawn source-over): its source
    /// and backdrop each drawn into a layer of its own, in the device
    /// pixels the glyph is drawn into, and the layers combined pixel by
    /// pixel ([`composite_px`]), the result an image in their place.
    ///
    /// Where the scene graph does the same, it does it instead, in
    /// vectors: `Clear`, `Src` and `Dest` (nothing, or one side), source-
    /// and destination-over (both sides, in their order), and a side kept
    /// inside the other (`SrcIn`, `DestIn`) where the other's alpha is one
    /// value inside an outline or everywhere (a clip and an opacity; see
    /// [`Cover`]).
    fn composite(
        &self,
        source: PaintRef,
        mode: CompositeMode,
        backdrop: PaintRef,
        depth: usize,
        seen: &mut HashSet<PaintRef>,
        place: Place,
    ) -> Vec<Node> {
        let mut side = |at: PaintRef| self.paint(at, depth + 1, seen, place);
        match mode {
            CompositeMode::Clear => Vec::new(),
            CompositeMode::Src => side(source),
            CompositeMode::Dest => side(backdrop),
            CompositeMode::SrcOver => [side(backdrop), side(source)].concat(),
            CompositeMode::DestOver => [side(source), side(backdrop)].concat(),
            CompositeMode::SrcIn | CompositeMode::DestIn => {
                let (kept, within) = match mode {
                    CompositeMode::SrcIn => (source, backdrop),
                    _ => (backdrop, source),
                };
                match self.cover(within, depth + 1, seen) {
                    Some(cover) => self.kept_in(kept, cover, depth, seen, place),
                    None => self.layered(source, mode, backdrop, depth, seen, place),
                }
            }
            _ => self.layered(source, mode, backdrop, depth, seen, place),
        }
    }

    /// `kept` where `cover` is: clipped to its outline, at its alpha.
    fn kept_in(
        &self,
        kept: PaintRef,
        cover: Cover,
        depth: usize,
        seen: &mut HashSet<PaintRef>,
        place: Place,
    ) -> Vec<Node> {
        if cover.alpha <= 0.0 {
            return Vec::new();
        }
        let place = match &cover.outline {
            Some(outline) => place.within(outline),
            None => place,
        };
        let children = self.paint(kept, depth + 1, seen, place);
        if children.is_empty() || (cover.outline.is_none() && cover.alpha >= 1.0) {
            return children;
        }
        let mut g = Group::new().with_children(children);
        g.clip = cover.outline;
        g.opacity = cover.alpha.min(1.0);
        vec![Node::Group(g)]
    }

    /// `source` and `backdrop` drawn into layers of their own, combined in
    /// `mode`, as an image in device pixels. Layers too big to draw (a
    /// glyph thousands of pixels high) are drawn as the source over the
    /// backdrop.
    fn layered(
        &self,
        source: PaintRef,
        mode: CompositeMode,
        backdrop: PaintRef,
        depth: usize,
        seen: &mut HashSet<PaintRef>,
        place: Place,
    ) -> Vec<Node> {
        let src = self.paint(source, depth + 1, seen, place);
        let dst = self.paint(backdrop, depth + 1, seen, place);
        if src.is_empty() && dst.is_empty() {
            return Vec::new();
        }
        let t = &place.to_device;
        let b = intersect(union(reach(&src, t), reach(&dst, t)), place.clip);
        // (Written so that a NaN box draws nothing.)
        if !(b[0] < b[2] && b[1] < b[3]) {
            return Vec::new();
        }
        // A pixel more each side for antialiasing.
        let (x0, y0) = (b[0].floor() as i64 - 1, b[1].floor() as i64 - 1);
        let (x1, y1) = (b[2].ceil() as i64 + 1, b[3].ceil() as i64 + 1);
        let (w, h) = (x1 - x0, y1 - y0);
        let Some(back) = invert(t) else {
            return Vec::new();
        };
        if w > MAX_LAYER as i64 || h > MAX_LAYER as i64 {
            return [dst, src].concat();
        }
        let (w, h) = (w as u32, h as u32);
        let shift = Transform2D::translate(-x0 as f32, -y0 as f32).compose(t);
        let layer = |nodes: Vec<Node>| {
            (!nodes.is_empty()).then(|| {
                let group = Node::Group(Group::new().with_children(nodes));
                // A one-off render: no need for the bitmap cache.
                let mut frame = oxideav_raster::Renderer::with_cache_capacity(w, h, 1)
                    .render_node(&group, shift);
                std::mem::take(&mut frame.planes[0].data)
            })
        };
        let (src, dst) = (layer(src), layer(dst));
        let Some(data) = combine(mode, src.as_deref(), dst.as_deref(), (w * h) as usize) else {
            return Vec::new();
        };
        vec![Node::Image(ImageRef {
            frame: Box::new(VideoFrame {
                pts: None,
                planes: vec![VideoPlane {
                    stride: w as usize * 4,
                    data,
                }],
            }),
            bounds: OxRect {
                x: x0 as f32,
                y: y0 as f32,
                width: w as f32,
                height: h as f32,
            },
            transform: back,
        })]
    }

    /// What `at`'s alpha is, when it is simple ([`Cover`]): a fill of one
    /// alpha everywhere (a solid, or a gradient whose colors all have it;
    /// not a radial one, which may paint only a cone), an outline filled
    /// so, opaque outlines together, and those transformed.
    fn cover(&self, at: PaintRef, depth: usize, seen: &mut HashSet<PaintRef>) -> Option<Cover> {
        if depth > MAX_DEPTH || !seen.insert(at) {
            return None;
        }
        let out = self.cover_inner(at, depth, seen);
        seen.remove(&at);
        out
    }

    fn cover_inner(
        &self,
        at: PaintRef,
        depth: usize,
        seen: &mut HashSet<PaintRef>,
    ) -> Option<Cover> {
        let everywhere = |alpha: u8| {
            Some(Cover {
                outline: None,
                alpha: alpha as f32 / 255.0,
            })
        };
        let one_alpha = |line: &ColorLine| {
            let mut alphas = line
                .stops
                .iter()
                .map(|s| self.color(s.palette_index, s.alpha).a);
            let first = alphas.next()?;
            alphas.all(|a| a == first).then_some(first)
        };
        match self.font.color_paint(at)? {
            ColrPaint::Solid {
                palette_index,
                alpha,
            } => everywhere(self.color(palette_index, alpha).a),
            ColrPaint::LinearGradient { color_line, .. } => everywhere(one_alpha(&color_line)?),
            // A sweep whose ends are one ray and which repeats draws
            // nothing.
            sweep @ ColrPaint::SweepGradient { .. } => {
                let sweep = self.sweep_of(&sweep)?;
                if !sweep.draws() {
                    return everywhere(0);
                }
                let first = sweep.stops.first()?.1[3];
                sweep.stops.iter().all(|s| s.1[3] == first).then_some(())?;
                everywhere(first)
            }
            ColrPaint::Glyph { paint, glyph_id } => {
                let fill = self.cover(paint, depth + 1, seen)?;
                if fill.outline.is_some() {
                    return None;
                }
                Some(Cover {
                    outline: Some(self.face.glyph_path(glyph_id)?),
                    alpha: fill.alpha,
                })
            }
            ColrPaint::ColrLayers { layers } => {
                if let [layer] = layers[..] {
                    return self.cover(layer, depth + 1, seen);
                }
                // Opaque outlines, each over the others: opaque where any
                // of them is (one path, filled nonzero; an outline a
                // mirroring transform turned the other way round cancels
                // another where they overlap).
                let mut path = Path::new();
                for layer in layers {
                    let c = self.cover(layer, depth + 1, seen)?;
                    if c.alpha < 1.0 {
                        return None;
                    }
                    path.commands.extend(c.outline?.commands);
                }
                Some(Cover {
                    outline: Some(path),
                    alpha: 1.0,
                })
            }
            ColrPaint::ColrGlyph { glyph_id } => {
                self.cover(self.font.color_paint_root(glyph_id)?, depth + 1, seen)
            }
            other => {
                let (t, child) = transform_of(&other)?;
                let c = self.cover(child, depth + 1, seen)?;
                Some(Cover {
                    outline: match c.outline {
                        Some(p) => Some(transform_path(p, &t)?),
                        None => None,
                    },
                    alpha: c.alpha,
                })
            }
        }
    }
}

/// No box: what draws nothing reaches.
const NOWHERE: Bounds = [
    f32::INFINITY,
    f32::INFINITY,
    f32::NEG_INFINITY,
    f32::NEG_INFINITY,
];

/// The box `a` and `b` both cover.
fn intersect(a: Bounds, b: Bounds) -> Bounds {
    [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ]
}

/// The box around `a` and `b`.
fn union(a: Bounds, b: Bounds) -> Bounds {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// The box `nodes` drawn through `t` can ink, their groups' clips taken
/// in; [`NOWHERE`] if nothing.
fn reach(nodes: &[Node], t: &Transform2D) -> Bounds {
    nodes.iter().fold(NOWHERE, |out, node| {
        let b = match node {
            Node::Path(p) => path_bounds(&p.path).map_or(NOWHERE, |b| map_bounds(t, b)),
            Node::Group(g) => {
                let local = t.compose(&g.transform);
                let b = reach(&g.children, &local);
                match g.clip.as_ref().and_then(path_bounds) {
                    Some(clip) => intersect(b, map_bounds(&local, clip)),
                    None => b,
                }
            }
            Node::Image(i) => {
                let r = i.bounds;
                let b = [r.x, r.y, r.x + r.width, r.y + r.height];
                map_bounds(&t.compose(&i.transform), b)
            }
            // Nothing else is drawn here; were it, it could reach
            // anywhere.
            _ => [
                f32::NEG_INFINITY,
                f32::NEG_INFINITY,
                f32::INFINITY,
                f32::INFINITY,
            ],
        };
        union(out, b)
    })
}

/// The layers `source` and `backdrop` (straight-alpha RGBA, `len` pixels
/// each; `None`: transparent) combined in `mode`, straight alpha; `None`
/// if the result is transparent throughout.
fn combine(
    mode: CompositeMode,
    source: Option<&[u8]>,
    backdrop: Option<&[u8]>,
    len: usize,
) -> Option<Vec<u8>> {
    let (source, backdrop) = (
        source.map(|l| l.as_chunks::<4>().0),
        backdrop.map(|l| l.as_chunks::<4>().0),
    );
    let mut out = vec![[0u8; 4]; len];
    let mut inked = false;
    for (i, o) in out.iter_mut().enumerate() {
        let px = |layer: Option<&[[u8; 4]]>| layer.map_or([0.0; 4], |l| premultiplied(l[i]));
        let (s, b) = (px(source), px(backdrop));
        // Nothing combined with nothing is nothing, in every mode.
        if s[3] == 0.0 && b[3] == 0.0 {
            continue;
        }
        *o = straight(composite_px(mode, s, b));
        inked |= o[3] != 0;
    }
    inked.then(|| out.into_flattened())
}

/// An 8-bit straight-alpha pixel as premultiplied channels `0.0..=1.0`.
pub(crate) fn premultiplied(p: [u8; 4]) -> [f32; 4] {
    let a = p[3] as f32 / 255.0;
    [
        p[0] as f32 / 255.0 * a,
        p[1] as f32 / 255.0 * a,
        p[2] as f32 / 255.0 * a,
        a,
    ]
}

/// A premultiplied pixel as an 8-bit straight-alpha one.
fn straight(p: [f32; 4]) -> [u8; 4] {
    let a = p[3].clamp(0.0, 1.0);
    if a <= 0.0 {
        return [0; 4];
    }
    let c = |v: f32| ((v / a).clamp(0.0, 1.0) * 255.0).round() as u8;
    [c(p[0]), c(p[1]), c(p[2]), (a * 255.0).round() as u8]
}

/// Source pixel `s` composited onto backdrop pixel `b` in `mode`, as the
/// W3C's Compositing and Blending Level 1 defines it; each premultiplied,
/// `0.0..=1.0`.
///
/// Porter-Duff: `co = cs·Fa + cb·Fb`, `αo = αs·Fa + αb·Fb`, `Fa` and `Fb`
/// as each operator has them (`Plus` adds both and clamps at 1). A blend:
/// the source's color mixed with the backdrop's by `B(Cb, Cs)` (on the
/// colors unpremultiplied) where both are, drawn source-over: `co =
/// cs·(1 − αb) + cb·(1 − αs) + αs·αb·B(Cb, Cs)`, `αo = αs + αb·(1 − αs)`.
pub(crate) fn composite_px(mode: CompositeMode, s: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    use CompositeMode::*;
    let (sa, ba) = (s[3], b[3]);
    let porter_duff =
        |fa: f32, fb: f32| -> [f32; 4] { std::array::from_fn(|i| s[i] * fa + b[i] * fb) };
    match mode {
        Clear => [0.0; 4],
        Src => s,
        Dest => b,
        SrcOver => porter_duff(1.0, 1.0 - sa),
        DestOver => porter_duff(1.0 - ba, 1.0),
        SrcIn => porter_duff(ba, 0.0),
        DestIn => porter_duff(0.0, sa),
        SrcOut => porter_duff(1.0 - ba, 0.0),
        DestOut => porter_duff(0.0, 1.0 - sa),
        SrcAtop => porter_duff(ba, 1.0 - sa),
        DestAtop => porter_duff(1.0 - ba, sa),
        Xor => porter_duff(1.0 - ba, 1.0 - sa),
        Plus => std::array::from_fn(|i| (s[i] + b[i]).min(1.0)),
        _ => {
            let color = |p: [f32; 4]| -> [f32; 3] {
                if p[3] > 0.0 {
                    std::array::from_fn(|i| (p[i] / p[3]).clamp(0.0, 1.0))
                } else {
                    [0.0; 3]
                }
            };
            let mixed = blend(mode, color(b), color(s));
            let mut out: [f32; 4] = std::array::from_fn(|i| s[i] * (1.0 - ba) + b[i] * (1.0 - sa));
            for (o, m) in out.iter_mut().zip(mixed) {
                *o += sa * ba * m;
            }
            out[3] = sa + ba * (1.0 - sa);
            out
        }
    }
}

/// The blend function `B(Cb, Cs)` of a blend mode (the separable ones
/// channel by channel, the non-separable ones on hue, saturation and
/// luminosity), on straight colors `0.0..=1.0`; the source's color for
/// the Porter-Duff modes.
fn blend(mode: CompositeMode, cb: [f32; 3], cs: [f32; 3]) -> [f32; 3] {
    use CompositeMode::*;
    let each = |f: fn(f32, f32) -> f32| -> [f32; 3] { std::array::from_fn(|i| f(cb[i], cs[i])) };
    match mode {
        Multiply => each(|b, s| b * s),
        Screen => each(screen),
        Overlay => each(|b, s| hard_light(s, b)),
        Darken => each(f32::min),
        Lighten => each(f32::max),
        ColorDodge => each(|b, s| {
            if b <= 0.0 {
                0.0
            } else if s >= 1.0 {
                1.0
            } else {
                (b / (1.0 - s)).min(1.0)
            }
        }),
        ColorBurn => each(|b, s| {
            if b >= 1.0 {
                1.0
            } else if s <= 0.0 {
                0.0
            } else {
                1.0 - ((1.0 - b) / s).min(1.0)
            }
        }),
        HardLight => each(hard_light),
        SoftLight => each(|b, s| {
            if s <= 0.5 {
                b - (1.0 - 2.0 * s) * b * (1.0 - b)
            } else {
                let d = if b <= 0.25 {
                    ((16.0 * b - 12.0) * b + 4.0) * b
                } else {
                    b.sqrt()
                };
                b + (2.0 * s - 1.0) * (d - b)
            }
        }),
        Difference => each(|b, s| (b - s).abs()),
        Exclusion => each(|b, s| b + s - 2.0 * b * s),
        HslHue => set_lum(set_sat(cs, sat(cb)), lum(cb)),
        HslSaturation => set_lum(set_sat(cb, sat(cs)), lum(cb)),
        HslColor => set_lum(cs, lum(cb)),
        HslLuminosity => set_lum(cb, lum(cs)),
        _ => cs,
    }
}

fn screen(b: f32, s: f32) -> f32 {
    b + s - b * s
}

fn hard_light(b: f32, s: f32) -> f32 {
    if s <= 0.5 {
        b * 2.0 * s
    } else {
        screen(b, 2.0 * s - 1.0)
    }
}

/// A color's luminosity, as the non-separable blend modes weigh it.
fn lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

/// `c` moved to luminosity `l`, brought back inside `0..=1` keeping its
/// luminosity.
fn set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - lum(c);
    let c = c.map(|v| v + d);
    let l = lum(c);
    let (n, x) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    let mut c = c;
    if n < 0.0 && l > n {
        c = c.map(|v| l + (v - l) * l / (l - n));
    }
    if x > 1.0 && x > l {
        c = c.map(|v| l + (v - l) * (1.0 - l) / (x - l));
    }
    c
}

/// A color's saturation: its greatest channel less its least.
fn sat(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

/// `c` with saturation `s`: its least channel 0, its greatest `s`, the
/// middle one where it was between them.
fn set_sat(c: [f32; 3], s: f32) -> [f32; 3] {
    let mut order = [0, 1, 2];
    order.sort_by(|&i, &j| c[i].total_cmp(&c[j]));
    let [min, mid, max] = order;
    let mut out = [0.0; 3];
    if c[max] > c[min] {
        out[mid] = (c[mid] - c[min]) * s / (c[max] - c[min]);
        out[max] = s;
    }
    out
}

/// The transform a transform paint applies (in font units), and the paint
/// it applies it to.
fn transform_of(paint: &ColrPaint) -> Option<(Transform2D, PaintRef)> {
    Some(match *paint {
        ColrPaint::Transform {
            paint,
            transform: m,
        } => (
            Transform2D {
                a: m.xx,
                b: m.yx,
                c: m.xy,
                d: m.yy,
                e: m.dx,
                f: m.dy,
            },
            paint,
        ),
        ColrPaint::Translate { paint, dx, dy } => (Transform2D::translate(dx, dy), paint),
        ColrPaint::Scale {
            paint,
            scale_x,
            scale_y,
            center_x,
            center_y,
        } => (
            about(
                Transform2D {
                    a: scale_x,
                    b: 0.0,
                    c: 0.0,
                    d: scale_y,
                    e: 0.0,
                    f: 0.0,
                },
                center_x,
                center_y,
            ),
            paint,
        ),
        ColrPaint::Rotate {
            paint,
            angle_degrees,
            center_x,
            center_y,
        } => {
            let (sin, cos) = angle_degrees.to_radians().sin_cos();
            (
                about(
                    Transform2D {
                        a: cos,
                        b: sin,
                        c: -sin,
                        d: cos,
                        e: 0.0,
                        f: 0.0,
                    },
                    center_x,
                    center_y,
                ),
                paint,
            )
        }
        ColrPaint::Skew {
            paint,
            x_skew_degrees,
            y_skew_degrees,
            center_x,
            center_y,
        } => (
            about(
                Transform2D {
                    a: 1.0,
                    b: y_skew_degrees.to_radians().tan(),
                    c: -x_skew_degrees.to_radians().tan(),
                    d: 1.0,
                    e: 0.0,
                    f: 0.0,
                },
                center_x,
                center_y,
            ),
            paint,
        ),
        _ => return None,
    })
}

/// `path` with its points moved by `t`; `None` if it has an arc (which `t`
/// may not keep one) or a command this doesn't know.
fn transform_path(path: Path, t: &Transform2D) -> Option<Path> {
    let commands = path
        .commands
        .into_iter()
        .map(|c| {
            Some(match c {
                PathCommand::MoveTo(p) => PathCommand::MoveTo(t.apply(p)),
                PathCommand::LineTo(p) => PathCommand::LineTo(t.apply(p)),
                PathCommand::QuadCurveTo { control, end } => PathCommand::QuadCurveTo {
                    control: t.apply(control),
                    end: t.apply(end),
                },
                PathCommand::CubicCurveTo { c1, c2, end } => PathCommand::CubicCurveTo {
                    c1: t.apply(c1),
                    c2: t.apply(c2),
                    end: t.apply(end),
                },
                PathCommand::Close => PathCommand::Close,
                _ => return None,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Path { commands })
}

/// `t` applied about `(cx, cy)` instead of the origin.
fn about(t: Transform2D, cx: f32, cy: f32) -> Transform2D {
    Transform2D::translate(cx, cy)
        .compose(&t)
        .compose(&Transform2D::translate(-cx, -cy))
}

#[cfg(test)]
mod tests {
    use super::*;

    use CompositeMode::*;

    /// Straight color `c` at alpha `a`, premultiplied.
    fn pm(c: [f32; 3], a: f32) -> [f32; 4] {
        [c[0] * a, c[1] * a, c[2] * a, a]
    }

    fn assert_close(mode: CompositeMode, got: [f32; 4], want: [f32; 4]) {
        assert!(
            (0..4).all(|i| (got[i] - want[i]).abs() < 1e-4),
            "{mode:?}: {got:?}, not {want:?}"
        );
    }

    /// The colors the modes are worked out on by hand below: each channel
    /// of the source on another side of ½ (hard light, soft light) than the
    /// backdrop's, the backdrop's blue under ¼ (soft light's D).
    const CB: [f32; 3] = [0.8, 0.4, 0.2];
    const CS: [f32; 3] = [0.2, 0.6, 1.0];

    /// The Porter-Duff modes weigh each side by the other's alpha (W3C
    /// Compositing and Blending §9.1): the source at 0.4, premultiplied
    /// (0.08, 0.24, 0.4, 0.4), over the backdrop at 0.75, (0.6, 0.3, 0.15,
    /// 0.75).
    #[test]
    fn porter_duff_modes_follow_their_fractions() {
        let (s, b) = (pm(CS, 0.4), pm(CB, 0.75));
        for (mode, want) in [
            (Clear, [0.0; 4]),
            (Src, s),
            (Dest, b),
            // s + b·0.6
            (SrcOver, [0.44, 0.42, 0.49, 0.85]),
            // s·0.25 + b
            (DestOver, [0.62, 0.36, 0.25, 0.85]),
            // s·0.75
            (SrcIn, [0.06, 0.18, 0.3, 0.3]),
            // b·0.4
            (DestIn, [0.24, 0.12, 0.06, 0.3]),
            // s·0.25
            (SrcOut, [0.02, 0.06, 0.1, 0.1]),
            // b·0.6
            (DestOut, [0.36, 0.18, 0.09, 0.45]),
            // s·0.75 + b·0.6
            (SrcAtop, [0.42, 0.36, 0.39, 0.75]),
            // s·0.25 + b·0.4
            (DestAtop, [0.26, 0.18, 0.16, 0.4]),
            // s·0.25 + b·0.6
            (Xor, [0.38, 0.24, 0.19, 0.55]),
            // s + b, the alpha clamped
            (Plus, [0.68, 0.54, 0.55, 1.0]),
        ] {
            assert_close(mode, composite_px(mode, s, b), want);
        }
    }

    /// Each blend mode's `B(Cb, Cs)` (W3C Compositing and Blending §10),
    /// opaque over opaque, where the result is `B` itself.
    #[test]
    fn blend_modes_follow_their_functions() {
        let (s, b) = (pm(CS, 1.0), pm(CB, 1.0));
        // Lum(Cb) = 0.498, Lum(Cs) = 0.524; Sat(Cb) = 0.6, Sat(Cs) = 0.8.
        for (mode, want) in [
            (Multiply, [0.16, 0.24, 0.2]),
            // Cb + Cs − Cb·Cs
            (Screen, [0.84, 0.76, 1.0]),
            // HardLight(Cs, Cb): Screen(0.2, 0.6), 2·0.4·0.6, 2·0.2·1
            (Overlay, [0.68, 0.48, 0.4]),
            (Darken, [0.2, 0.4, 0.2]),
            (Lighten, [0.8, 0.6, 1.0]),
            // 1 − min(1, (1 − Cb)/Cs): 1 − 0.2/0.2, 1 − 0.6/0.6, 1 − 0.8
            (ColorBurn, [0.0, 0.0, 0.2]),
            // 2·0.8·0.2, Screen(0.4, 0.2), Screen(0.2, 1)
            (HardLight, [0.32, 0.52, 1.0]),
            // 0.8 − 0.6·0.8·0.2; 0.4 + 0.2·(√0.4 − 0.4);
            // 0.2 + 1·(((16·0.2 − 12)·0.2 + 4)·0.2 − 0.2)
            (SoftLight, [0.704, 0.446_491, 0.448]),
            (Difference, [0.6, 0.2, 0.8]),
            // Cb + Cs − 2·Cb·Cs
            (Exclusion, [0.68, 0.52, 0.8]),
            // SetSat(Cs, 0.6) = (0, 0.3, 0.6), its Lum 0.243 moved to 0.498
            (HslHue, [0.255, 0.555, 0.855]),
            // SetSat(Cb, 0.8) = (0.8, 0.2667, 0), its Lum 0.3973 moved to 0.498
            (HslSaturation, [0.900_667, 0.367_333, 0.100_667]),
            // Cs, its Lum moved to 0.498
            (HslColor, [0.174, 0.574, 0.974]),
            // Cb, its Lum moved to 0.524
            (HslLuminosity, [0.826, 0.426, 0.226]),
        ] {
            let [r, g, b2] = want;
            assert_close(mode, composite_px(mode, s, b), [r, g, b2, 1.0]);
        }
        // Color dodge's three cases: Cb/(1 − Cs), Cb = 0 and Cs = 1.
        let (s, b) = (pm([0.6, 0.3, 1.0], 1.0), pm([0.2, 0.0, 0.5], 1.0));
        assert_close(
            ColorDodge,
            composite_px(ColorDodge, s, b),
            [0.5, 0.0, 1.0, 1.0],
        );
        // Color burn's: Cb = 1, Cs = 0, and 1 − (1 − 0.8)/0.5.
        let (s, b) = (pm([0.5, 0.2, 0.0], 1.0), pm([0.8, 1.0, 0.5], 1.0));
        assert_close(
            ColorBurn,
            composite_px(ColorBurn, s, b),
            [0.6, 1.0, 0.0, 1.0],
        );
        // A luminosity moved out of range is brought back keeping it
        // (ClipColor): red at 0.9 is (1.6, 0.6, 0.6), scaled about 0.9 to
        // reach 1; blue at 0.1 is (−0.01, −0.01, 0.99), scaled to reach 0.
        let (s, b) = (pm([0.9; 3], 1.0), pm([1.0, 0.0, 0.0], 1.0));
        let want = [1.0, 0.857_143, 0.857_143, 1.0];
        assert_close(HslLuminosity, composite_px(HslLuminosity, s, b), want);
        let (s, b) = (pm([0.0, 0.0, 1.0], 1.0), pm([0.1; 3], 1.0));
        let want = [0.0, 0.0, 0.909_091, 1.0];
        assert_close(HslColor, composite_px(HslColor, s, b), want);
    }

    /// A blend mixes where both sides are and draws the source over the
    /// backdrop: `cs·(1 − αb) + cb·(1 − αs) + αs·αb·B`; over nothing, a
    /// side is itself.
    #[test]
    fn a_blend_is_drawn_source_over() {
        let (s, b) = (pm(CS, 0.4), pm(CB, 0.75));
        // (0.02, 0.06, 0.1) + (0.36, 0.18, 0.09) + 0.3·(0.16, 0.24, 0.2)
        let want = [0.428, 0.312, 0.25, 0.85];
        assert_close(Multiply, composite_px(Multiply, s, b), want);
        for mode in [Multiply, SoftLight, HslHue, Difference] {
            assert_close(mode, composite_px(mode, s, [0.0; 4]), s);
            assert_close(mode, composite_px(mode, [0.0; 4], b), b);
        }
    }

    /// Layers combine pixel by pixel, straight alpha in and out, and come
    /// to nothing where neither has anything.
    #[test]
    fn layers_combine_pixel_by_pixel() {
        let src = [0, 0, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0];
        let dst = [255, 0, 0, 128, 255, 0, 0, 255, 0, 0, 0, 0];
        let out = combine(SrcAtop, Some(&src), Some(&dst), 3).unwrap();
        // Blue atop half red: blue at the red's alpha; red alone; nothing.
        assert_eq!(out, [0, 0, 255, 128, 255, 0, 0, 255, 0, 0, 0, 0]);
        assert_eq!(combine(SrcOut, Some(&src[4..]), None, 2), None);
        assert_eq!(combine(Clear, Some(&src), Some(&dst), 3), None);
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    /// A sweep from red to blue around the origin, from `start` to `end`
    /// degrees.
    fn red_to_blue(start: f32, end: f32, extend: Extend) -> Sweep {
        Sweep {
            center: (0.0, 0.0),
            start,
            end,
            stops: vec![(0.0, RED), (1.0, BLUE)],
            extend,
        }
    }

    /// Red mixed with blue by `k` (straight, rounded).
    fn mix(k: f32) -> [u8; 4] {
        let c = |v: f32| v.round() as u8;
        [c(255.0 * (1.0 - k)), 0, c(255.0 * k), 255]
    }

    /// A sweep's color line runs from its start angle to its end angle,
    /// counter-clockwise on the glyph's y-up grid: a quarter of the way
    /// round a full turn from the x axis is straight up, a quarter of the
    /// way from red to blue.
    #[test]
    fn a_sweep_colors_each_ray_by_its_angle() {
        let full = red_to_blue(0.0, 360.0, Extend::Pad);
        for (angle, k) in [(0.0, 0.0), (45.0, 0.125), (90.0, 0.25), (270.0, 0.75)] {
            assert_eq!(full.at_angle(angle), mix(k), "{angle}°");
        }
        // Up (y up) is 90°, down 270°, left 180°: counter-clockwise.
        assert_eq!(full.at(0.0, 10.0), mix(0.25));
        assert_eq!(full.at(0.0, -10.0), mix(0.75));
        assert_eq!(full.at(-10.0, 0.0), mix(0.5));
        assert_eq!(full.at(10.0, 10.0), mix(0.125));
        // Ends the other way round run the line clockwise: from blue at
        // 90° back to red at 180°.
        let back = red_to_blue(180.0, 90.0, Extend::Pad);
        assert_eq!(back.at_angle(135.0), mix(0.5));
        assert_eq!(back.at_angle(112.5), mix(0.75));
        // Angles past 360° and below 0°: a quarter turn from -90° to 0°.
        let low = red_to_blue(-90.0, 0.0, Extend::Pad);
        assert_eq!(low.at_angle(0.0), BLUE);
        assert_eq!(low.at_angle(300.0), BLUE, "past the end: padded");
    }

    /// Past its stops a sweep's colors are padded, repeated or reflected:
    /// a quarter turn from 90° to 180°, 1.25 of the way at 202.5° and
    /// -0.5 at 45°.
    #[test]
    fn a_sweeps_extend_modes() {
        let pad = red_to_blue(90.0, 180.0, Extend::Pad);
        let repeat = red_to_blue(90.0, 180.0, Extend::Repeat);
        let reflect = red_to_blue(90.0, 180.0, Extend::Reflect);
        assert_eq!(pad.at_angle(202.5), BLUE);
        assert_eq!(repeat.at_angle(202.5), mix(0.25));
        assert_eq!(reflect.at_angle(202.5), mix(0.75));
        assert_eq!(pad.at_angle(45.0), RED);
        assert_eq!(repeat.at_angle(45.0), mix(0.5));
        assert_eq!(reflect.at_angle(45.0), mix(0.5));
        // Twice the line's length from its start: repeated, its start
        // again; reflected, its start too (there and back).
        assert_eq!(repeat.at_angle(270.0), RED);
        assert_eq!(reflect.at_angle(270.0), RED);
        assert_eq!(reflect.at_angle(225.0), mix(0.5));
        // Stops inside the line: the stretch between them repeats.
        let inner = Sweep {
            stops: vec![(0.25, RED), (0.75, BLUE)],
            ..red_to_blue(0.0, 360.0, Extend::Repeat)
        };
        assert_eq!(inner.at_angle(90.0), RED);
        assert_eq!(inner.at_angle(180.0), mix(0.5));
        assert_eq!(inner.at_angle(315.0), mix(0.25), "0.875: 0.375 again");
        // Both ends on one ray: padded, the first color before it and the
        // last from it on; repeated or reflected, nothing.
        let ray = red_to_blue(90.0, 90.0, Extend::Pad);
        assert!(ray.draws());
        assert_eq!(ray.at_angle(45.0), RED);
        assert_eq!(ray.at_angle(135.0), BLUE);
        assert!(!red_to_blue(90.0, 90.0, Extend::Repeat).draws());
        assert!(!red_to_blue(90.0, 90.0, Extend::Reflect).draws());
        // Two stops at one offset: a hard edge there.
        let edge = Sweep {
            stops: vec![(0.0, RED), (0.5, RED), (0.5, BLUE), (1.0, BLUE)],
            ..red_to_blue(0.0, 360.0, Extend::Pad)
        };
        assert_eq!(edge.at_angle(179.0), RED);
        assert_eq!(edge.at_angle(181.0), BLUE);
    }

    /// Growing alpha by a radius moves a straight edge out by it, keeping
    /// how far the ink reaches into the edge pixel; a lone dot grows into
    /// a disc; a radius of 0 changes nothing.
    #[test]
    fn growing_alpha_moves_its_edges_out() {
        // A row: inked to x = 3, half of x = 4.
        let row = [1.0, 1.0, 1.0, 1.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0];
        assert_eq!(grow_alpha(&row, 10, 1, 0.0), row);
        let grown = grow_alpha(&row, 10, 1, 2.0);
        assert_eq!(grown, [1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.5, 0.0, 0.0, 0.0]);
        // A dot in the middle of 9×9, grown by 3: inked within 3, not 4.
        let mut dot = vec![0.0; 81];
        dot[4 * 9 + 4] = 1.0;
        let disc = grow_alpha(&dot, 9, 9, 3.0);
        assert_eq!(disc[4 * 9 + 1], 1.0, "3 left");
        assert_eq!(disc[4 * 9 + 8], 0.0, "4 right");
        assert_eq!(disc[2 * 9 + 2], 1.0, "2 each way: 2.8 away");
        assert!(disc[9 + 1] < 0.2, "3 each way: 4.2 away: {}", disc[9 + 1]);
        // Faint ink grows as far, and opaque: the silhouette is where the
        // ink is, whatever its alpha.
        let faint = [0.0, 0.3, 0.3, 0.3, 0.0];
        assert_eq!(grow_alpha(&faint, 5, 1, 1.0), [0.3, 1.0, 1.0, 1.0, 0.3]);
    }

    /// Shrinking averages the area each pixel covers, weighting colors by
    /// alpha (a transparent pixel's color doesn't bleed in); growing keeps
    /// the colors.
    #[test]
    fn resampling_averages_by_area() {
        // 4×1: red, transparent green, blue, blue.
        let src = Pixmap::from_rgba8(
            PhysicalSize::new(4, 1),
            vec![255, 0, 0, 255, 0, 255, 0, 0, 0, 0, 255, 255, 0, 0, 255, 255],
        );
        let half = resample(&src, PhysicalSize::new(2, 1));
        assert_eq!(half.pixel(0, 0), Some([255, 0, 0, 128]));
        assert_eq!(half.pixel(1, 0), Some([0, 0, 255, 255]));
        let big = resample(&src, PhysicalSize::new(8, 2));
        assert_eq!(big.pixel(0, 1), Some([255, 0, 0, 255]));
        assert_eq!(big.pixel(7, 0), Some([0, 0, 255, 255]));
    }
}
