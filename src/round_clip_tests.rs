//! Rounded corners on pictures (#122): an element's `.radius(r)` rounds the
//! picture it shows, and with `.clip()` the children it clips, antialiased,
//! drawn by the software renderer. The issue's three snippets, a round
//! avatar, and rounded clips nested in each other and in a plain one.

use crate::core::{BoxStyle, Element, LayoutNode, layout, paint};
use crate::geometry::{Insets, PhysicalSize, Rect, ScaleFactor, Size};
use crate::render::{Color, ImageFit, Pixmap, Scene, SoftwareRenderer};
use crate::widgets::{column, image, row};
use std::sync::Arc;

/// What shows where nothing is drawn.
const BACKGROUND: Color = Color::rgb(0, 0, 255);
const BLUE: [u8; 4] = [0, 0, 255, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];

/// A solid green `w`×`h` picture.
fn picture(w: u32, h: u32) -> Arc<Pixmap> {
    let data = [0, 255, 0, 255].repeat((w * h) as usize);
    Arc::new(Pixmap::from_rgba8(PhysicalSize::new(w, h), data))
}

/// The box of the first node (in paint order) whose corners are rounded.
fn rounded(node: &LayoutNode) -> Option<Rect> {
    if node.decoration.radius > 0.0 {
        return Some(node.bounds);
    }
    node.children.iter().find_map(rounded)
}

/// `el` laid out 10 pixels in from the top-left of a 400×240 window over
/// [`BACKGROUND`], rendered at 1x: the frame, and the rounded element's box.
fn render(el: Element) -> (Pixmap, Rect) {
    let (w, h) = (400.0, 240.0);
    let root = column(vec![el]).padding(Insets::uniform(10.0));
    let tree = layout(&root, Rect::from_xywh(0.0, 0.0, w, h), None);
    let bounds = rounded(&tree).expect("a rounded element");
    let mut scene = Scene::new(Size::new(w, h));
    paint(&tree, &mut scene, None);
    let out = SoftwareRenderer::new()
        .background(BACKGROUND)
        .render(scene, ScaleFactor::IDENTITY);
    (out, bounds)
}

fn at(out: &Pixmap, x: f64, y: f64) -> [u8; 4] {
    out.pixel(x as u32, y as u32).unwrap()
}

/// Neither the picture's green nor the background's blue, but some of both:
/// a pixel the rounded edge crosses.
fn partly(px: [u8; 4], what: &str) {
    assert!(
        (24..=232).contains(&px[1]) && (24..=232).contains(&px[2]),
        "{what}: {px:?} is not partly covered"
    );
}

/// The corners of a `b` whose corners are rounded by 10: outside the
/// rounding, the background; the middle, the picture; one row down and four
/// in from the top-left corner, a pixel the arc crosses.
fn rounded_by_ten(out: &Pixmap, b: Rect) {
    let (x0, y0, x1, y1) = (b.min_x(), b.min_y(), b.max_x() - 1.0, b.max_y() - 1.0);
    for (x, y) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
        assert_eq!(at(out, x, y), BLUE, "the corner pixel ({x}, {y})");
    }
    // The next pixel along the diagonal is still outside a 10-pixel
    // rounding.
    assert_eq!(at(out, x0 + 1.0, y0 + 1.0), BLUE);
    assert_eq!(at(out, x1 - 1.0, y1 - 1.0), BLUE);
    let mid = b.center();
    assert_eq!(at(out, mid.x, mid.y), GREEN, "the middle");
    // Along the edges, away from the corners: the picture.
    assert_eq!(at(out, mid.x, y0), GREEN, "the top edge");
    assert_eq!(at(out, x0, mid.y), GREEN, "the left edge");
    partly(at(out, x0 + 4.0, y0 + 1.0), "top-left arc");
    partly(at(out, x1 - 4.0, y1 - 1.0), "bottom-right arc");
}

#[test]
fn a_rounded_thumbnail_has_rounded_corners() {
    let thumb = picture(32, 18);
    let el = image(&thumb)
        .fit(ImageFit::Cover)
        .width(320.0)
        .height(180.0)
        .radius(10.0)
        .clip();
    let (out, b) = render(el);
    assert_eq!((b.width(), b.height()), (320.0, 180.0));
    rounded_by_ten(&out, b);
}

#[test]
fn a_picture_with_a_radius_is_rounded_without_a_clip_too() {
    // As its fill would be: the radius alone rounds the picture.
    let thumb = picture(32, 18);
    let el = image(&thumb)
        .fit(ImageFit::Fill)
        .width(320.0)
        .height(180.0)
        .radius(10.0);
    let (out, b) = render(el);
    rounded_by_ten(&out, b);
}

#[test]
fn a_round_avatar_is_a_disc() {
    let face = picture(8, 8);
    let el = image(&face)
        .fit(ImageFit::Cover)
        .width(40.0)
        .height(40.0)
        .radius(20.0)
        .clip();
    let (out, b) = render(el);
    let (x0, y0) = (b.min_x(), b.min_y());
    assert_eq!((b.width(), b.height()), (40.0, 40.0));
    // The square's corners, and well along its diagonal, are outside the
    // disc: a rounded square would have the picture at (4, 4).
    for (dx, dy) in [
        (0.0, 0.0),
        (39.0, 0.0),
        (0.0, 39.0),
        (39.0, 39.0),
        (4.0, 4.0),
    ] {
        assert_eq!(at(&out, x0 + dx, y0 + dy), BLUE, "({dx}, {dy}) is outside");
    }
    assert_eq!(at(&out, x0 + 35.0, y0 + 35.0), BLUE);
    for (dx, dy) in [
        (20.0, 20.0),
        (8.0, 8.0),
        (31.0, 31.0),
        (20.0, 1.0),
        (1.0, 20.0),
    ] {
        assert_eq!(at(&out, x0 + dx, y0 + dy), GREEN, "({dx}, {dy}) is inside");
    }
    // Row 1 meets the circle a little past x = 12.
    partly(at(&out, x0 + 12.0, y0 + 1.0), "the disc's edge");
    partly(at(&out, x0 + 27.0, y0 + 38.0), "the disc's edge, below");
}

#[test]
fn a_rounded_container_clips_its_picture() {
    let thumb = picture(32, 18);
    let el = Element::layers(vec![image(&thumb).fit(ImageFit::Cover)])
        .width(320.0)
        .height(180.0)
        .radius(10.0)
        .clip();
    let (out, b) = render(el);
    assert_eq!((b.width(), b.height()), (320.0, 180.0));
    rounded_by_ten(&out, b);
}

/// A green box `w` wide and 180 high.
fn green(w: f64) -> Element {
    Element::boxed(BoxStyle::filled(Color::rgb(0, 255, 0)))
        .width(w)
        .height(180.0)
}

#[test]
fn a_rounded_card_clips_children_that_overflow_it() {
    // A child twice the card's width (a row's children keep their widths),
    // past its right edge: only the rounded card shows.
    let el = row(vec![green(640.0)])
        .width(320.0)
        .height(180.0)
        .radius(10.0)
        .clip();
    let (out, b) = render(el);
    rounded_by_ten(&out, b);
    assert_eq!(at(&out, b.max_x() + 5.0, b.center().y), BLUE, "past it");
}

#[test]
fn a_rounded_card_without_a_clip_lets_children_overflow() {
    // The radius alone rounds the card's own fill and picture, not its
    // children: `.clip()` is what clips them.
    let el = row(vec![green(640.0)])
        .width(320.0)
        .height(180.0)
        .radius(10.0);
    let (out, b) = render(el);
    assert_eq!(at(&out, b.min_x(), b.min_y()), GREEN);
    assert_eq!(at(&out, b.max_x() + 5.0, b.center().y), GREEN);
}

/// Render `scene` (40×40) at `scale` over [`BACKGROUND`].
fn raster(scene: Scene, scale: f64) -> Pixmap {
    SoftwareRenderer::new()
        .background(BACKGROUND)
        .render(scene, ScaleFactor::new(scale))
}

#[test]
fn rounded_clips_nest_with_plain_ones() {
    // A disc, around a band (rows 2 to 38), around a box rounded by 12
    // whose left edge is at 16: what shows is in all three.
    let all = Rect::from_xywh(0.0, 0.0, 40.0, 40.0);
    let mut s = Scene::new(Size::new(40.0, 40.0));
    s.push_round_clip(all, 20.0);
    s.push_clip(Rect::from_xywh(0.0, 2.0, 40.0, 36.0));
    s.push_round_clip(Rect::from_xywh(16.0, 0.0, 28.0, 40.0), 12.0);
    s.fill_rect(all, Color::rgb(0, 255, 0));
    s.pop_clip();
    s.pop_clip();
    s.pop_clip();
    let out = raster(s, 1.0);
    assert_eq!(out.pixel(30, 20), Some(GREEN), "inside all three");
    assert_eq!(out.pixel(24, 1), Some(BLUE), "above the band only");
    assert_eq!(out.pixel(16, 2), Some(BLUE), "past the box's corner only");
    assert_eq!(out.pixel(10, 20), Some(BLUE), "left of the box");
    assert_eq!(out.pixel(39, 8), Some(BLUE), "outside the disc only");
}

#[test]
fn a_rounded_clip_is_antialiased_at_any_scale() {
    // At 2x the 10-pixel rounding is 20 device pixels: still smooth.
    let mut s = Scene::new(Size::new(40.0, 40.0));
    s.push_round_clip(Rect::from_xywh(0.0, 0.0, 40.0, 40.0), 10.0);
    s.fill_rect(Rect::from_xywh(0.0, 0.0, 40.0, 40.0), Color::rgb(0, 255, 0));
    s.pop_clip();
    let out = raster(s, 2.0);
    assert_eq!(out.pixel(0, 0), Some(BLUE));
    assert_eq!(out.pixel(40, 40), Some(GREEN));
    // Row 1 meets a 20-pixel arc a little past x = 12, as for the disc.
    let px = out.pixel(12, 1).unwrap();
    partly(px, "the arc at 2x");
}

#[test]
fn a_rounded_clip_is_recorded_and_a_zero_radius_is_a_plain_one() {
    use crate::render::DrawCmd;
    let r = Rect::from_xywh(0.0, 0.0, 30.0, 20.0);
    let mut s = Scene::new(Size::new(40.0, 40.0));
    s.push_round_clip(r, 50.0);
    s.pop_clip();
    s.push_round_clip(r, 0.0);
    s.pop_clip();
    assert_eq!(
        s.commands(),
        [
            // Clamped to half the shorter side.
            DrawCmd::PushRoundClip {
                rect: r,
                radius: 10.0
            },
            DrawCmd::PopClip,
            DrawCmd::PushClip(r),
            DrawCmd::PopClip,
        ]
    );
}
