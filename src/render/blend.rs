//! Blend modes: how what is drawn is combined with what is already there.
//!
//! Everything is worked out on **premultiplied** colors (each color channel
//! times its alpha), `s` the source and `d` the destination, per channel:
//!
//! | mode       | color                  | alpha                  |
//! |------------|------------------------|------------------------|
//! | `Normal`   | `s + d·(1 − sₐ)`       | `sₐ + dₐ·(1 − sₐ)`     |
//! | `Add`      | `min(1, s + d)`        | `min(1, sₐ + dₐ)`      |
//! | `Multiply` | `d·(s + 1 − sₐ)`       | `dₐ`                   |
//! | `Screen`   | `s + d·(1 − s)`        | `sₐ + dₐ·(1 − sₐ)`     |
//!
//! Each is one fixed-function blend state on a GPU (`ONE, ONE`;
//! `DST_COLOR, ONE_MINUS_SRC_ALPHA`; `ONE, ONE_MINUS_SRC_COLOR`), so the GPU
//! renderers need no shader of their own for them, and the software
//! renderer computes the same sums (see [`Mix`]). Coverage (an antialiased
//! edge) and opacity scale the source before it is blended, as with
//! `Normal`: a pixel half covered gets half the effect.

/// How what is drawn is combined with what is already there (see
/// [`Scene::push_blend`](crate::render::Scene::push_blend)).
///
/// With `src` what is drawn and `dst` what is under it, both as colors
/// `0.0..=1.0`, over an opaque `dst`:
///
/// - [`Normal`](Self::Normal): `src` over `dst` (source-over), the default.
/// - [`Add`](Self::Add): `dst + src·alpha`, clamped. Light adds up: glows,
///   fire, sparks, beams. Black adds nothing.
/// - [`Multiply`](Self::Multiply): `dst·src` (at `alpha`: `dst` where `src`
///   is transparent). It only darkens: shadows, tinted light. White changes
///   nothing.
/// - [`Screen`](Self::Screen): `1 − (1 − dst)·(1 − src·alpha)`. It only
///   lightens, without the hard clamp of `Add`: soft glows, fog, highlights.
///   Black changes nothing.
///
/// Where `dst` is translucent or empty (a layer being drawn, a transparent
/// window): `Add` and `Screen` add their own alpha like `Normal` does
/// (`Add`'s is summed and clamped), so a glow drawn over nothing is the glow
/// itself; `Multiply` leaves `dst`'s alpha as it is and scales its color, so
/// it draws nothing where nothing is drawn yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BlendMode {
    /// Source-over: what is drawn covers what is under it, by its alpha.
    #[default]
    Normal,
    /// Additive: colors add up and clamp at white.
    Add,
    /// Multiply: colors multiply, darkening what is under.
    Multiply,
    /// Screen: the inverses multiply, lightening what is under.
    Screen,
}

/// One blend mode's arithmetic on 8-bit pixels: the destination is a
/// straight-alpha RGBA pixel (what a [`Pixmap`](crate::render::Pixmap)
/// holds), the source a premultiplied color at alpha `sa`, each `0..=255`.
///
/// A type per mode, so the blits (`render::blit`) are compiled once for
/// each and the source-over ones stay what they were.
pub(crate) trait Mix {
    /// Blend the premultiplied `(sr, sg, sb)` at alpha `sa` onto `d`.
    fn premul(d: &mut [u8; 4], sr: u32, sg: u32, sb: u32, sa: u32);

    /// Blend the straight-alpha `(r, g, b)` at alpha `sa` onto `d`.
    #[inline(always)]
    fn px(d: &mut [u8; 4], r: u32, g: u32, b: u32, sa: u32) {
        if sa == 0 {
            return;
        }
        Self::premul(
            d,
            (r * sa + 127) / 255,
            (g * sa + 127) / 255,
            (b * sa + 127) / 255,
            sa,
        );
    }

    /// Blend a row of straight-alpha pixels onto `dst`.
    #[inline(always)]
    fn row(dst: &mut [[u8; 4]], src: &[[u8; 4]]) {
        for (d, p) in dst.iter_mut().zip(src) {
            Self::px(d, p[0] as u32, p[1] as u32, p[2] as u32, p[3] as u32);
        }
    }
}

/// The destination premultiplied.
#[inline(always)]
fn dst_premul(d: &[u8; 4]) -> [u32; 4] {
    let a = d[3] as u32;
    if a == 255 {
        return [d[0] as u32, d[1] as u32, d[2] as u32, 255];
    }
    [
        (d[0] as u32 * a + 127) / 255,
        (d[1] as u32 * a + 127) / 255,
        (d[2] as u32 * a + 127) / 255,
        a,
    ]
}

/// Store the premultiplied `o` in `d` as straight alpha.
#[inline(always)]
fn store(d: &mut [u8; 4], o: [u32; 4]) {
    let a = o[3].min(255);
    if a == 255 {
        *d = [
            o[0].min(255) as u8,
            o[1].min(255) as u8,
            o[2].min(255) as u8,
            255,
        ];
    } else if a != 0 {
        let un = |c: u32| ((c * 255 + a / 2) / a).min(255) as u8;
        *d = [un(o[0]), un(o[1]), un(o[2]), a as u8];
    }
}

/// [`BlendMode::Add`].
pub(crate) struct Add;

impl Mix for Add {
    #[inline(always)]
    fn premul(d: &mut [u8; 4], sr: u32, sg: u32, sb: u32, sa: u32) {
        if sa == 0 {
            return;
        }
        let p = dst_premul(d);
        let oa = (p[3] + sa).min(255);
        store(
            d,
            [
                (p[0] + sr).min(oa),
                (p[1] + sg).min(oa),
                (p[2] + sb).min(oa),
                oa,
            ],
        );
    }
}

/// [`BlendMode::Multiply`].
pub(crate) struct Multiply;

impl Mix for Multiply {
    #[inline(always)]
    fn premul(d: &mut [u8; 4], sr: u32, sg: u32, sb: u32, sa: u32) {
        if sa == 0 || d[3] == 0 {
            return;
        }
        let p = dst_premul(d);
        let inv = 255 - sa.min(255);
        let m = |c: u32, s: u32| (c * (s.min(sa) + inv) + 127) / 255;
        store(d, [m(p[0], sr), m(p[1], sg), m(p[2], sb), p[3]]);
    }
}

/// [`BlendMode::Screen`].
pub(crate) struct Screen;

impl Mix for Screen {
    #[inline(always)]
    fn premul(d: &mut [u8; 4], sr: u32, sg: u32, sb: u32, sa: u32) {
        if sa == 0 {
            return;
        }
        let p = dst_premul(d);
        let sc = |c: u32, s: u32| {
            let s = s.min(255);
            s + (c * (255 - s) + 127) / 255
        };
        store(d, [sc(p[0], sr), sc(p[1], sg), sc(p[2], sb), sc(p[3], sa)]);
    }
}

/// Call the generic function `$f::<M>($args)` with the [`Mix`] of `$mode`
/// (`$over` for [`BlendMode::Normal`]).
macro_rules! with_mix {
    ($mode:expr, $over:ty, $f:ident($($a:expr),* $(,)?)) => {
        match $mode {
            $crate::render::BlendMode::Normal => $f::<$over>($($a),*),
            $crate::render::BlendMode::Add => $f::<$crate::render::blend::Add>($($a),*),
            $crate::render::BlendMode::Multiply => {
                $f::<$crate::render::blend::Multiply>($($a),*)
            }
            $crate::render::BlendMode::Screen => $f::<$crate::render::blend::Screen>($($a),*),
        }
    };
}
pub(crate) use with_mix;

#[cfg(test)]
mod tests {
    use super::*;

    fn mix<M: Mix>(d: [u8; 4], s: [u8; 4]) -> [u8; 4] {
        let mut d = d;
        M::px(&mut d, s[0] as u32, s[1] as u32, s[2] as u32, s[3] as u32);
        d
    }

    #[test]
    fn add_sums_and_clamps() {
        let d = [100, 150, 200, 255];
        assert_eq!(mix::<Add>(d, [100, 150, 100, 255]), [200, 255, 255, 255]);
        // At half alpha, half the source is added.
        assert_eq!(mix::<Add>(d, [200, 0, 100, 128]), [200, 150, 250, 255]);
        // Black, and nothing, add nothing.
        assert_eq!(mix::<Add>(d, [0, 0, 0, 255]), d);
        assert_eq!(mix::<Add>(d, [255, 255, 255, 0]), d);
        // Over nothing: the source itself. Alpha sums.
        assert_eq!(mix::<Add>([0; 4], [255, 0, 255, 128]), [255, 0, 255, 128]);
        assert_eq!(
            mix::<Add>([255, 0, 0, 128], [0, 0, 255, 128]),
            [128, 0, 128, 255]
        );
    }

    #[test]
    fn multiply_darkens_and_keeps_alpha() {
        let d = [200, 100, 50, 255];
        assert_eq!(mix::<Multiply>(d, [128, 255, 0, 255]), [100, 100, 0, 255]);
        // White, and nothing, change nothing.
        assert_eq!(mix::<Multiply>(d, [255, 255, 255, 255]), d);
        assert_eq!(mix::<Multiply>(d, [0, 0, 0, 0]), d);
        // Half-transparent black: half way to black.
        assert_eq!(mix::<Multiply>(d, [0, 0, 0, 128]), [100, 50, 25, 255]);
        // Nothing to darken: nothing drawn. A translucent destination keeps
        // its alpha.
        assert_eq!(mix::<Multiply>([0; 4], [10, 20, 30, 255]), [0; 4]);
        assert_eq!(
            mix::<Multiply>([200, 100, 50, 128], [0, 255, 255, 255]),
            [0, 100, 50, 128]
        );
    }

    #[test]
    fn screen_lightens() {
        let d = [100, 0, 255, 255];
        // 100 + 100 − 100·100/255 = 161.
        assert_eq!(mix::<Screen>(d, [100, 200, 9, 255]), [161, 200, 255, 255]);
        // Black, and nothing, change nothing; white gives white.
        assert_eq!(mix::<Screen>(d, [0, 0, 0, 255]), d);
        assert_eq!(mix::<Screen>(d, [9, 9, 9, 0]), d);
        assert_eq!(mix::<Screen>(d, [255; 4]), [255; 4]);
        // Over nothing: the source itself.
        assert_eq!(
            mix::<Screen>([0; 4], [255, 0, 255, 128]),
            [255, 0, 255, 128]
        );
    }

    // --- through the software renderer ---

    use crate::geometry::{Affine, PhysicalSize, Point, Rect, ScaleFactor, Size, Vec2};
    use crate::render::{BlendMode, Color, ImageOptions, Path, Pixmap, Scene, SoftwareRenderer};
    use std::sync::Arc;

    const GREY: Color = Color::rgb(100, 100, 100);

    fn all(n: f64) -> Rect {
        Rect::from_xywh(0.0, 0.0, n, n)
    }

    /// A 20×20 scene filled `bg`, with `draw` inside a `mode` scope.
    fn blended(bg: Color, mode: BlendMode, draw: impl Fn(&mut Scene)) -> Pixmap {
        let mut s = Scene::new(Size::new(20.0, 20.0));
        s.fill_rect(all(20.0), bg);
        s.push_blend(mode);
        draw(&mut s);
        s.pop_blend();
        SoftwareRenderer::new().render(s, ScaleFactor::IDENTITY)
    }

    fn near(got: Option<[u8; 4]>, want: [u8; 4]) -> bool {
        got.is_some_and(|g| g.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 2))
    }

    #[test]
    fn a_scope_blends_rects_one_by_one() {
        let half = Rect::from_xywh(0.0, 0.0, 10.0, 20.0);
        let draw = |s: &mut Scene| {
            s.fill_rect(all(20.0), Color::rgb(50, 0, 0));
            s.fill_rect(half, Color::rgb(50, 200, 0));
        };
        let out = blended(GREY, BlendMode::Add, draw);
        assert_eq!(out.pixel(5, 5), Some([200, 255, 100, 255]));
        assert_eq!(out.pixel(15, 5), Some([150, 100, 100, 255]));
        let out = blended(Color::rgb(200, 100, 50), BlendMode::Multiply, |s| {
            s.fill_rect(half, Color::rgb(128, 255, 0));
            // Half-transparent black: half way to black.
            s.fill_rect(
                Rect::from_xywh(10.0, 0.0, 10.0, 20.0),
                Color::rgba(0, 0, 0, 128),
            );
        });
        assert_eq!(out.pixel(5, 5), Some([100, 100, 0, 255]));
        assert_eq!(out.pixel(15, 5), Some([100, 50, 25, 255]));
        let out = blended(GREY, BlendMode::Screen, |s| {
            s.fill_rect(half, Color::rgb(100, 255, 0));
        });
        assert_eq!(out.pixel(5, 5), Some([161, 255, 100, 255]));
        assert_eq!(out.pixel(15, 5), Some([100, 100, 100, 255]));
    }

    /// What the rasterizer draws (a rect off the pixel grid, a path) blends
    /// primitive by primitive too, and by its coverage at an edge.
    #[test]
    fn rasterized_primitives_blend_one_by_one() {
        let out = blended(GREY, BlendMode::Add, |s| {
            let mut tri = Path::new();
            tri.move_to(Point::new(0.0, 0.0));
            tri.line_to(Point::new(20.0, 0.0));
            tri.line_to(Point::new(0.0, 20.0));
            tri.close();
            s.fill_path(&tri, Color::rgb(40, 0, 0));
            s.fill_path(&tri, Color::rgb(40, 0, 0));
            // Half a pixel in: the edge column is half covered.
            s.fill_rect(Rect::from_xywh(2.5, 2.0, 4.0, 4.0), Color::rgb(0, 100, 0));
        });
        assert!(near(out.pixel(3, 10), [180, 100, 100, 255]), "twice added");
        assert!(near(out.pixel(18, 18), [100, 100, 100, 255]), "outside");
        assert!(near(out.pixel(4, 3), [180, 200, 100, 255]), "the rect");
        assert!(near(out.pixel(2, 3), [180, 150, 100, 255]), "its edge");
    }

    /// Image regions go through the same arithmetic on every blit path:
    /// unscaled, scaled as hard pixels, bilinear, rotated, tinted.
    #[test]
    fn image_regions_blend() {
        let px = [100u8, 50, 0, 255];
        let sheet = Arc::new(Pixmap::from_rgba8(PhysicalSize::new(2, 2), px.repeat(4)));
        let src = Rect::from_xywh(0.0, 0.0, 2.0, 2.0);
        let options = [
            ImageOptions::new().nearest(),
            ImageOptions::new(),
            ImageOptions::new().rotate(0.3),
        ];
        for (i, opts) in options.iter().enumerate() {
            let draw = |s: &mut Scene| {
                s.draw_image_region(src, Rect::from_xywh(4.0, 4.0, 12.0, 12.0), &sheet, opts);
                s.draw_image_region(src, Rect::from_xywh(4.0, 4.0, 2.0, 2.0), &sheet, opts);
            };
            let add = blended(GREY, BlendMode::Add, draw);
            assert!(near(add.pixel(10, 10), [200, 150, 100, 255]), "add {i}");
            assert!(near(add.pixel(1, 1), [100, 100, 100, 255]), "add {i}");
            let mul = blended(GREY, BlendMode::Multiply, draw);
            assert!(near(mul.pixel(10, 10), [39, 20, 0, 255]), "multiply {i}");
            let screen = blended(GREY, BlendMode::Screen, draw);
            assert!(
                near(screen.pixel(10, 10), [161, 130, 100, 255]),
                "screen {i}"
            );
        }
        // Unscaled, on whole pixels, twice: added twice.
        let add = blended(GREY, BlendMode::Add, |s| {
            for _ in 0..2 {
                s.draw_image_region(
                    src,
                    Rect::from_xywh(4.0, 4.0, 2.0, 2.0),
                    &sheet,
                    &options[0],
                );
            }
        });
        assert_eq!(add.pixel(5, 5), Some([255, 200, 100, 255]));
        // Tinted and faded: the tint and the opacity scale the source.
        let add = blended(GREY, BlendMode::Add, |s| {
            let opts = ImageOptions::new()
                .nearest()
                .tint(Color::rgb(255, 0, 0))
                .opacity(0.5);
            s.draw_image_region(src, Rect::from_xywh(4.0, 4.0, 8.0, 8.0), &sheet, &opts);
        });
        assert!(near(add.pixel(8, 8), [150, 100, 100, 255]));
    }

    /// A translucent layer in a scope is drawn on its own and blended once:
    /// two shapes of a shadow don't darken twice where they overlap. Without
    /// the layer they do.
    #[test]
    fn a_layer_in_a_scope_blends_as_one() {
        let shapes = |s: &mut Scene| {
            s.fill_rect(Rect::from_xywh(0.0, 0.0, 12.0, 20.0), Color::BLACK);
            s.fill_rect(Rect::from_xywh(8.0, 0.0, 12.0, 20.0), Color::BLACK);
        };
        let out = blended(Color::rgb(200, 200, 200), BlendMode::Multiply, |s| {
            s.push_layer(Affine::IDENTITY, 0.5);
            shapes(s);
            s.pop_layer();
        });
        let (alone, overlap) = (out.pixel(2, 5).unwrap(), out.pixel(10, 5).unwrap());
        assert_eq!(alone, overlap);
        assert!(near(Some(alone), [100, 100, 100, 255]), "{alone:?}");
        let out = blended(Color::rgb(200, 200, 200), BlendMode::Multiply, |s| {
            s.fill_rect(
                Rect::from_xywh(0.0, 0.0, 12.0, 20.0),
                Color::rgba(0, 0, 0, 128),
            );
            s.fill_rect(
                Rect::from_xywh(8.0, 0.0, 12.0, 20.0),
                Color::rgba(0, 0, 0, 128),
            );
        });
        assert!(near(out.pixel(2, 5), [100, 100, 100, 255]));
        assert!(near(out.pixel(10, 5), [50, 50, 50, 255]));
    }

    /// An inner scope replaces the outer one's mode, and the outer one is
    /// back after it; scopes left open are closed.
    #[test]
    fn scopes_nest() {
        let mut s = Scene::new(Size::new(30.0, 10.0));
        s.fill_rect(Rect::from_xywh(0.0, 0.0, 30.0, 10.0), GREY);
        s.push_blend(BlendMode::Add);
        s.fill_rect(Rect::from_xywh(0.0, 0.0, 10.0, 10.0), Color::rgb(50, 0, 0));
        s.push_blend(BlendMode::Normal);
        s.pop_clip(); // not a clip: ignored
        s.pop_layer(); // nor a layer
        s.fill_rect(Rect::from_xywh(10.0, 0.0, 10.0, 10.0), Color::rgb(50, 0, 0));
        s.pop_blend();
        s.fill_rect(Rect::from_xywh(20.0, 0.0, 10.0, 10.0), Color::rgb(0, 50, 0));
        assert!(s.has_effects());
        let out = SoftwareRenderer::new().render(s, ScaleFactor::IDENTITY);
        assert_eq!(out.pixel(5, 5), Some([150, 100, 100, 255]));
        assert_eq!(out.pixel(15, 5), Some([50, 0, 0, 255]));
        assert_eq!(out.pixel(25, 5), Some([100, 150, 100, 255]));
    }

    /// Over nothing (a transparent frame): `Add` and `Screen` are the
    /// source itself, `Multiply` draws nothing.
    #[test]
    fn blending_over_nothing() {
        for (mode, want) in [
            (BlendMode::Add, [255, 0, 255, 128]),
            (BlendMode::Screen, [255, 0, 255, 128]),
            (BlendMode::Multiply, [0, 0, 0, 0]),
        ] {
            let mut s = Scene::new(Size::new(8.0, 8.0));
            s.push_blend(mode);
            s.fill_rect(all(8.0), Color::rgba(255, 0, 255, 128));
            s.pop_blend();
            let out = SoftwareRenderer::new().render(s, ScaleFactor::IDENTITY);
            assert_eq!(out.pixel(4, 4), Some(want), "{mode:?}");
        }
    }

    /// A scope inside a translucent layer blends with the layer's content
    /// only (the layer is drawn on its own), then the layer is drawn over.
    #[test]
    fn a_scope_in_a_layer_blends_within_it() {
        let mut s = Scene::new(Size::new(20.0, 20.0));
        s.fill_rect(all(20.0), Color::rgb(0, 0, 200));
        s.push_layer(Affine::IDENTITY, 0.5);
        s.fill_rect(Rect::from_xywh(0.0, 0.0, 10.0, 20.0), Color::rgb(100, 0, 0));
        s.push_blend(BlendMode::Add);
        s.fill_rect(all(20.0), Color::rgb(100, 0, 0));
        s.pop_blend();
        s.pop_layer();
        let out = SoftwareRenderer::new().render(s, ScaleFactor::IDENTITY);
        // Left: (200, 0, 0) at half over the blue; right: (100, 0, 0).
        assert!(
            near(out.pixel(5, 5), [100, 0, 100, 255]),
            "{:?}",
            out.pixel(5, 5)
        );
        assert!(
            near(out.pixel(15, 5), [50, 0, 100, 255]),
            "{:?}",
            out.pixel(15, 5)
        );
    }

    /// A clip that isn't an upright rect still clips blended content.
    #[test]
    fn a_rotated_clip_clips_a_scope() {
        let turn = Affine::translate(Vec2::new(-10.0, -10.0))
            .then(Affine::rotate(std::f64::consts::FRAC_PI_4))
            .then(Affine::translate(Vec2::new(10.0, 10.0)));
        let mut s = Scene::new(Size::new(20.0, 20.0));
        s.fill_rect(all(20.0), GREY);
        s.push_layer(turn, 1.0);
        s.push_clip(Rect::from_xywh(6.0, 6.0, 8.0, 8.0));
        s.push_blend(BlendMode::Add);
        s.fill_rect(all(20.0), Color::rgb(50, 0, 0));
        s.fill_rect(all(20.0), Color::rgb(50, 0, 0));
        s.pop_blend();
        s.pop_clip();
        s.pop_layer();
        let out = SoftwareRenderer::new().render(s, ScaleFactor::IDENTITY);
        assert!(near(out.pixel(10, 10), [200, 100, 100, 255]), "inside");
        assert!(
            near(out.pixel(10, 6), [200, 100, 100, 255]),
            "the diamond's tip"
        );
        assert!(
            near(out.pixel(6, 6), [100, 100, 100, 255]),
            "outside the diamond"
        );
    }

    /// An area of a blended scene is the same pixels as that area of the
    /// whole.
    #[test]
    fn an_area_render_matches() {
        let sheet = Arc::new(Pixmap::from_rgba8(
            PhysicalSize::new(1, 1),
            vec![90, 60, 30, 200],
        ));
        let make = || {
            let mut s = Scene::new(Size::new(40.0, 40.0));
            s.fill_rect(all(40.0), GREY);
            s.push_blend(BlendMode::Screen);
            let mut p = Path::new();
            p.move_to(Point::new(3.0, 4.0));
            p.line_to(Point::new(37.0, 9.0));
            p.line_to(Point::new(11.0, 35.0));
            p.close();
            s.fill_path(&p, Color::rgb(0, 120, 200));
            let src = Rect::from_xywh(0.0, 0.0, 1.0, 1.0);
            let dst = Rect::from_xywh(8.0, 8.0, 20.0, 20.0);
            s.draw_image_region(src, dst, &sheet, &ImageOptions::new());
            s.pop_blend();
            s
        };
        let r = SoftwareRenderer::new().background(Color::BLACK);
        let full = r.render(make(), ScaleFactor::IDENTITY);
        let view = Rect::from_xywh(10.0, 6.0, 16.0, 12.0);
        let area = r.render_area(&make(), view, PhysicalSize::new(16, 12));
        for y in 0..12 {
            for x in 0..16 {
                assert_eq!(area.pixel(x, y), full.pixel(10 + x, 6 + y), "at {x},{y}");
            }
        }
    }
}
