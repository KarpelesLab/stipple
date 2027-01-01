//! The software rendering backend: rasterizes a [`Scene`] on the CPU via
//! `oxideav-raster` into a [`Pixmap`] ready for any [`Surface`] to present.

use crate::geometry::{PhysicalSize, Rect, ScaleFactor};
use crate::render::blit::Compositor;
use crate::render::lower::{Blits, Lower};
use crate::render::scene::frame_for;
use crate::render::{Color, Pixmap, Scene};
use oxideav_core::{Group, Node, Transform2D, VectorFrame};
use oxideav_raster::Renderer;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};

/// Pixels rendered and renders since the process started (or the last
/// [`RasterStats::take`]).
static PIXELS: AtomicU64 = AtomicU64::new(0);
static RUNS: AtomicU64 = AtomicU64::new(0);

/// How much CPU rendering has happened: every [`SoftwareRenderer`] render
/// (a whole scene, or an area of one) adds its pixels. A diagnostic: an app
/// can check that a change re-rendered only the area it touched.
///
/// ```
/// use stipple::geometry::{Rect, ScaleFactor, Size};
/// use stipple::render::{Color, RasterStats, Scene, SoftwareRenderer};
///
/// RasterStats::take();
/// let mut scene = Scene::new(Size::new(10.0, 10.0));
/// scene.fill_rect(Rect::from_xywh(0.0, 0.0, 10.0, 10.0), Color::WHITE);
/// SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY);
/// assert!(RasterStats::take().pixels >= 100);
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RasterStats {
    /// Pixels rendered.
    pub pixels: u64,
    /// Renders (a full frame, or one area of an area repaint).
    pub runs: u64,
}

impl RasterStats {
    /// The totals so far, without resetting them.
    pub fn get() -> Self {
        Self {
            pixels: PIXELS.load(Ordering::Relaxed),
            runs: RUNS.load(Ordering::Relaxed),
        }
    }

    /// The totals so far, resetting them to zero.
    pub fn take() -> Self {
        Self {
            pixels: PIXELS.swap(0, Ordering::Relaxed),
            runs: RUNS.swap(0, Ordering::Relaxed),
        }
    }
}

/// A full frame with more primitives than this (or a canvas) is rasterized in
/// horizontal bands of [`BAND`] rows, each with only what crosses it: the
/// rasterizer's cost per primitive grows with the canvas it draws on, so a
/// screenful of glyphs is far cheaper band by band.
const BAND_PRIMITIVES: usize = 512;
const BAND: u32 = 32;

/// Rasterizes scenes on the CPU. Cheap to construct and reusable across
/// frames; the underlying `oxideav` renderer also caches per-subtree work.
#[derive(Debug, Default)]
pub struct SoftwareRenderer {
    background: Color,
}

impl SoftwareRenderer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the canvas clear color (default: transparent).
    pub fn background(mut self, color: Color) -> Self {
        self.background = color;
        self
    }

    /// Rasterize `scene` at the given `scale`, returning a physical-pixel
    /// [`Pixmap`].
    ///
    /// The scene's logical size combined with `scale` determines the output
    /// resolution; the rasterizer maps logical → physical via the frame's
    /// view box, so widgets are authored once in logical pixels and stay
    /// crisp at any DPI.
    pub fn render(&self, scene: Scene, scale: ScaleFactor) -> Pixmap {
        let physical = scale.to_physical(scene.logical_size());
        self.render_at(scene, physical)
    }

    /// Rasterize `scene` into a buffer of exactly `physical` pixels.
    ///
    /// A heavy scene (many primitives, or a canvas) is rasterized in bands,
    /// each with only what crosses it; the result is the same.
    pub fn render_at(&self, scene: Scene, physical: PhysicalSize) -> Pixmap {
        let size = scene.logical_size();
        let view = Rect::from_xywh(0.0, 0.0, size.width, size.height);
        self.rasterize_scene(&scene, view, false, physical, None)
    }

    /// Redraw an entire scene at the target's resolution, borrowing
    /// the scene and reusing the target's pixels where possible.
    /// Replaces the previous contents, including transparent areas.
    /// Vector-only passes may replace the backing allocation. An empty
    /// target is left untouched.
    ///
    /// ```
    /// use stipple::geometry::{PhysicalSize, Size};
    /// use stipple::render::{Pixmap, Scene, SoftwareRenderer};
    ///
    /// let scene = Scene::new(Size::new(320., 180.));
    /// let mut target = Pixmap::new(PhysicalSize::new(640, 360));
    /// SoftwareRenderer::new().render_into(&scene, &mut target);
    /// assert_eq!(target.pixel(0, 0), Some([0; 4]));
    /// ```
    pub fn render_into(&self, scene: &Scene, target: &mut Pixmap) {
        let physical = target.size();
        if physical.pixel_count() == 0 {
            return;
        }
        let size = scene.logical_size();
        let view = Rect::from_xywh(0.0, 0.0, size.width, size.height);
        let previous = std::mem::replace(target, Pixmap::new(PhysicalSize::new(0, 0)));
        *target = self.rasterize_scene(scene, view, false, physical, Some(previous));
    }

    /// Rasterize only `view` — a logical sub-rect of `scene` — into a buffer of
    /// exactly `physical` pixels, like [`render_region`](Self::render_region)
    /// but without consuming the scene, so an area repaint of several rects
    /// lowers one scene several times instead of cloning it for each.
    pub fn render_area(&self, scene: &Scene, view: Rect, physical: PhysicalSize) -> Pixmap {
        self.rasterize_scene(scene, view, true, physical, None)
    }

    /// Rasterize only `view` — a logical sub-rect of `scene` — into a buffer of
    /// exactly `physical` pixels, which the caller picks to match the integer
    /// device-pixel rect it will blit/present (so there is no resampling seam).
    ///
    /// Pixels outside `view` are clipped by the canvas bounds; the background
    /// fill makes the region opaque, so the result can be composited with a
    /// straight copy (see [`Pixmap::blit`]). This is the area-repaint path: a
    /// hover change re-rasterizes two small button rects instead of the window.
    pub fn render_region(&self, scene: Scene, view: Rect, physical: PhysicalSize) -> Pixmap {
        self.rasterize_scene(&scene, view, true, physical, None)
    }

    /// Lower `scene` for `view` once (culling what can't touch it when
    /// `cull`), then rasterize it into `physical` pixels: in one pass when
    /// it's light and holds no image regions, else through the compositor
    /// (see `render::blit`), which blits regions itself and rasterizes the
    /// rest in runs, band by band when the scene is heavy.
    fn rasterize_scene(
        &self,
        scene: &Scene,
        view: Rect,
        cull: bool,
        physical: PhysicalSize,
        previous: Option<Pixmap>,
    ) -> Pixmap {
        let (w, h) = (physical.width.max(1), physical.height.max(1));
        PIXELS.fetch_add(w as u64 * h as u64, Ordering::Relaxed);
        RUNS.fetch_add(1, Ordering::Relaxed);
        let heavy = scene.primitive_count() > BAND_PRIMITIVES || scene.has_canvas();
        let sprites = RefCell::new(Blits::default());
        let cull_view = cull.then(|| Lower::view_of(view));
        let root = scene.lower_root_with(cull_view, &Transform2D::identity(), Some(&sprites));
        let sprites = sprites.into_inner();
        if sprites.is_empty() && (!heavy || h <= BAND * 2) {
            return self.rasterize_frame(frame_for(view, root), PhysicalSize::new(w, h));
        }
        // Logical to device pixels, as the rasterizer fits a view box
        // (uniform scale, centered).
        let (vw, vh) = (view.width() as f32, view.height() as f32);
        let base = if vw > 0.0 && vh > 0.0 {
            let s = (w as f32 / vw).min(h as f32 / vh);
            Transform2D {
                a: s,
                b: 0.0,
                c: 0.0,
                d: s,
                e: (w as f32 - vw * s) / 2.0 - view.min_x() as f32 * s,
                f: (h as f32 - vh * s) / 2.0 - view.min_y() as f32 * s,
            }
        } else {
            return Pixmap::new(PhysicalSize::new(w, h));
        };
        let raster =
            |nodes: Vec<Node>, r: [i32; 4], bg: Color| self.raster_run(nodes, r, bg, heavy);
        Compositor::new(w, h, self.background, &sprites, &raster, previous).run(&root, &base)
    }

    /// Rasterize `nodes` (in device pixels) for the device rect `r` over
    /// `bg`: band by band, each with only what crosses it, when `banded` and
    /// the rect is tall.
    fn raster_run(&self, nodes: Vec<Node>, r: [i32; 4], bg: Color, banded: bool) -> Pixmap {
        let (w, h) = ((r[2] - r[0]).max(1) as u32, (r[3] - r[1]).max(1) as u32);
        let frame = |nodes: Vec<Node>, y: u32, bh: u32| {
            let shift = Transform2D::translate(-r[0] as f32, -(r[1] + y as i32) as f32);
            let root = Group {
                transform: shift,
                children: nodes,
                ..Group::new()
            };
            VectorFrame::new(w as f32, bh as f32).with_root(root)
        };
        let renderer = SoftwareRenderer::new().background(bg);
        if !banded || h <= BAND * 2 {
            return renderer.rasterize_frame(frame(nodes, 0, h), PhysicalSize::new(w, h));
        }
        let mut out = Pixmap::new(PhysicalSize::new(w, h));
        let mut y = 0;
        while y < h {
            let bh = BAND.min(h - y);
            let band = Rect::from_xywh(r[0] as f64, (r[1] + y as i32) as f64, w as f64, bh as f64);
            let culled = Lower {
                deferred: &[],
                view: Some(Lower::view_of(band)),
                sprites: None,
            }
            .nodes(&nodes, &Transform2D::identity());
            let part = renderer.rasterize_frame(frame(culled, y, bh), PhysicalSize::new(w, bh));
            out.blit(&part, 0, y);
            y += bh;
        }
        out
    }

    /// Take ownership of the rasterizer's RGBA plane, packing it only
    /// when the renderer has padded the rows.
    fn rasterize_frame(&self, frame: oxideav_core::VectorFrame, physical: PhysicalSize) -> Pixmap {
        let (w, h) = (physical.width.max(1), physical.height.max(1));
        let mut renderer = Renderer::new(w, h);
        renderer.background = self.background.to_oxideav();
        let video = renderer.render(&frame);
        Pixmap::from_owned_video_frame(
            video,
            PhysicalSize::new(w, h),
            oxideav_core::PixelFormat::Rgba,
        )
        .expect("the rasterizer produces an RGBA frame")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{Rect, Size};

    #[test]
    fn previous_frame_is_cleared_even_where_no_sprite_lands() {
        use crate::render::ImageOptions;
        use std::sync::Arc;

        let size = PhysicalSize::new(128, 10);
        let mut target = Pixmap::from_rgba8(size, vec![213; 128 * 10 * 4]);
        let original = target.as_bytes().as_ptr();
        let sheet = Arc::new(Pixmap::from_rgba8(
            PhysicalSize::new(90, 6),
            (0..90 * 6)
                .flat_map(|i| {
                    [
                        i as u8,
                        (i / 90) as u8,
                        8,
                        if i % 90 == 45 { 100 } else { 255 },
                    ]
                })
                .collect(),
        ));
        for background in [
            Color::TRANSPARENT,
            Color::rgba(25, 40, 80, 128),
            Color::WHITE,
        ] {
            let renderer = SoftwareRenderer::new().background(background);
            for (x, y) in [(-7., -2.), (70., 7.), (4., 2.), (129., 12.)] {
                let mut scene = Scene::new(Size::new(128., 10.));
                scene.draw_image_region(
                    Rect::from_xywh(3., 1., 82., 4.),
                    Rect::from_xywh(x, y, 82., 4.),
                    &sheet,
                    &ImageOptions::new(),
                );
                let expected = renderer.render(scene.clone(), ScaleFactor::IDENTITY);
                renderer.render_into(&scene, &mut target);
                assert_eq!(target.as_bytes().as_ptr(), original);
                assert_eq!(target, expected);
                if x == -7. {
                    assert_eq!(target.pixel(0, 0), sheet.pixel(10, 3));
                    assert_ne!(target.pixel(35, 0).unwrap()[3], 0);
                }
            }
        }
    }

    #[test]
    fn a_background_image_replaces_the_clear_only_when_opaque() {
        use crate::render::ImageOptions;
        use std::sync::Arc;
        let size = PhysicalSize::new(257, 2);
        let mut target = Pixmap::new(size);
        let renderer = SoftwareRenderer::new().background(Color::WHITE);
        for alpha in [255, 0, 128] {
            let mut data = [255, 0, 0, 255].repeat(514);
            data[512 * 4 + 3] = alpha;
            let image = Arc::new(Pixmap::from_rgba8(size, data));
            let mut scene = Scene::new(Size::new(257., 2.));
            scene.draw_image_with(
                Rect::from_xywh(0., 0., 257., 2.),
                &image,
                &ImageOptions::new(),
            );
            renderer.render_into(&scene, &mut target);
            assert_eq!(target.pixel(1, 0), Some([255, 0, 0, 255]));
            assert_eq!(
                target.pixel(255, 1),
                Some([255, 255 - alpha, 255 - alpha, 255])
            );
        }
    }

    #[test]
    fn repeated_draws_replace_the_target_and_allow_empty_buffers() {
        let renderer = SoftwareRenderer::new();
        let mut scene = Scene::new(Size::new(12., 4.));
        scene.fill_rect(Rect::from_xywh(0., 0., 12., 4.), Color::WHITE);
        let mut target = Pixmap::new(PhysicalSize::new(24, 8));
        renderer.render_into(&scene, &mut target);
        assert_eq!(target.pixel(23, 7), Some([255; 4]));
        renderer.render_into(&Scene::new(Size::new(12., 4.)), &mut target);
        assert_eq!(target.pixel(23, 7), Some([0; 4]));
        let mut empty = Pixmap::new(PhysicalSize::new(0, 12));
        renderer.render_into(&scene, &mut empty);
        assert_eq!(empty.size(), PhysicalSize::new(0, 12));
    }

    #[test]
    fn fills_pixel_at_expected_location() {
        // 100x100 logical, 1x scale. Fill the whole canvas red, then check a
        // center pixel made it through the oxideav rasterizer.
        let mut scene = Scene::new(Size::new(100.0, 100.0));
        scene.fill_rect(
            Rect::from_xywh(0.0, 0.0, 100.0, 100.0),
            Color::rgb(255, 0, 0),
        );
        let pm = SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY);

        assert_eq!(pm.size(), PhysicalSize::new(100, 100));
        let [r, g, b, a] = pm.pixel(50, 50).unwrap();
        assert_eq!((r, g, b, a), (255, 0, 0, 255));
    }

    /// A translucent background stays translucent (a transparent window
    /// shows what is behind it through), and what is drawn over it composites
    /// as straight alpha: half-white over 50%-black is opaque-ish grey.
    #[test]
    fn a_translucent_background_keeps_its_alpha() {
        let mut s = Scene::new(Size::new(4.0, 2.0));
        s.fill_rect(
            Rect::from_xywh(2.0, 0.0, 2.0, 2.0),
            Color::rgba(255, 255, 255, 128),
        );
        let pm = SoftwareRenderer::new()
            .background(Color::rgba(0, 0, 0, 128))
            .render(s, ScaleFactor::IDENTITY);
        assert_eq!(pm.pixel(0, 0), Some([0, 0, 0, 128]));
        let [r, g, b, a] = pm.pixel(3, 1).unwrap();
        assert!((190..=193).contains(&a), "alpha {a}");
        assert!(r == g && g == b && (168..=172).contains(&r), "grey {r}");
    }

    #[test]
    fn fractional_rectangles_cover_only_the_intersection_with_each_pixel() {
        use crate::render::ImageOptions;
        use std::sync::Arc;
        let transparent = Arc::new(Pixmap::new(PhysicalSize::new(1, 1)));
        let pixel = Rect::from_xywh(0.0, 0.0, 1.0, 1.0);
        let r = SoftwareRenderer::new().background(Color::rgb(24, 64, 112));
        for (x, y, w, h) in [
            (3.25, 4.5, 0.5, 0.25),
            (3.9, 0.25, 0.5, 8.0),
            (-1.5, 3.75, 16.0, 7.0),
            (3.5, 5.0, 15.125, 0.75),
            (0.5, 0.5, 19.0, 19.0),
            (-0.75, -0.25, 22.0, 24.0),
        ] {
            for alpha in [85, 255] {
                let mut s = Scene::new(Size::new(20.0, 20.0));
                s.fill_round_rect(Rect::from_xywh(1.0, 1.0, 18.0, 18.0), 3.0, Color::WHITE);
                s.fill_rect(Rect::from_xywh(x, y, w, h), Color::rgba(246, 92, 45, alpha));
                let reference = r.render(s.clone(), ScaleFactor::IDENTITY);
                s.draw_image_region(pixel, pixel, &transparent, &ImageOptions::new());
                let got = r.render(s, ScaleFactor::IDENTITY);
                let worst = got
                    .as_bytes()
                    .iter()
                    .zip(reference.as_bytes())
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap();
                assert!(
                    worst <= 3,
                    "rect {x},{y} {w}x{h}, alpha {alpha}: off by {worst}"
                );
            }
        }
    }

    #[test]
    fn hidpi_scale_doubles_resolution() {
        let scene = Scene::new(Size::new(100.0, 80.0));
        let pm = SoftwareRenderer::new().render(scene, ScaleFactor::new(2.0));
        assert_eq!(pm.size(), PhysicalSize::new(200, 160));
    }

    #[test]
    fn render_region_matches_full_render_within_the_region() {
        // A scene with two distinct colored squares far apart.
        let make = || {
            let mut s = Scene::new(Size::new(100.0, 100.0));
            s.fill_rect(
                Rect::from_xywh(10.0, 10.0, 20.0, 20.0),
                Color::rgb(255, 0, 0),
            );
            s.fill_rect(
                Rect::from_xywh(70.0, 70.0, 20.0, 20.0),
                Color::rgb(0, 0, 255),
            );
            s
        };
        let r = SoftwareRenderer::new().background(Color::rgb(0, 0, 0));
        let full = r.render(make(), ScaleFactor::IDENTITY);

        // Re-render just the 1x-scale region around the red square.
        let view = Rect::from_xywh(10.0, 10.0, 20.0, 20.0);
        let region = r.render_region(make(), view, PhysicalSize::new(20, 20));
        assert_eq!(region.size(), PhysicalSize::new(20, 20));

        // Every region pixel equals the full render at the same absolute spot.
        for y in 0..20u32 {
            for x in 0..20u32 {
                assert_eq!(
                    region.pixel(x, y),
                    full.pixel(10 + x, 10 + y),
                    "mismatch at region ({x},{y})"
                );
            }
        }
        // And the region actually captured the red square, not background.
        assert_eq!(region.pixel(10, 10), Some([255, 0, 0, 255]));
    }

    /// A heavy scene is rasterized band by band, each band with only what
    /// crosses it, and the result is the one-pass result — at a
    /// fractional scale, with anti-aliased edges, strokes and glyphs
    /// straddling the bands.
    #[test]
    fn banded_render_matches_one_pass() {
        use crate::geometry::Point;
        use crate::render::{Path, StrokeStyle};
        let font = crate::render::Font::system_default();
        let make = || {
            let mut s = Scene::new(Size::new(120.0, 200.0));
            for i in 0..600 {
                let (x, y) = ((i % 20) as f64 * 6.1, (i / 20) as f64 * 6.7);
                let c = Color::rgb((i * 7) as u8, (i * 13) as u8, 90);
                s.fill_round_rect(Rect::from_xywh(x + 0.3, y + 0.2, 5.2, 5.9), 1.5, c);
            }
            let mut wave = Path::new();
            wave.move_to(Point::new(0.0, 60.0));
            wave.cubic_to(
                Point::new(40.0, 20.0),
                Point::new(80.0, 120.0),
                Point::new(120.0, 64.0),
            );
            s.stroke_path(
                &wave,
                Color::WHITE,
                &StrokeStyle::new(2.5).dashed(&[3.0, 2.0]),
            );
            if let Some(font) = &font {
                s.fill_text(
                    "Bands",
                    Point::new(7.3, 41.6),
                    &crate::render::TextPaint::new(font, 19.0, Color::BLACK),
                );
            }
            s
        };
        assert!(make().primitive_count() > BAND_PRIMITIVES);
        let r = SoftwareRenderer::new().background(Color::rgb(30, 30, 30));
        let scale = ScaleFactor::new(1.5);
        let physical = scale.to_physical(Size::new(120.0, 200.0));
        let banded = r.render(make(), scale);
        let one_pass = r.rasterize_frame(make().into_vector_frame(), physical);
        assert_eq!(banded.size(), one_pass.size());
        // Equal up to float rounding: each band maps logical to physical
        // pixels through its own offset, which can move an edge's coverage by
        // a hair.
        let mut worst = 0;
        for y in 0..physical.height {
            for x in 0..physical.width {
                let (a, b) = (banded.pixel(x, y).unwrap(), one_pass.pixel(x, y).unwrap());
                for c in 0..4 {
                    worst = worst.max(a[c].abs_diff(b[c]));
                }
            }
        }
        assert!(worst <= 3, "banded and one-pass differ by up to {worst}");
    }
}
