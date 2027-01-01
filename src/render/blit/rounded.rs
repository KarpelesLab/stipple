//! Reuse the antialiased coverage of upright, solid rounded rectangles.
//! Switches in a long list typically have just two shapes (track and
//! thumb). Keep the color and the integer pixel origin out of the key.

use super::{Compositor, Over, empty, intersect, mask_row, with_mix};
use crate::render::lower;
use oxideav_core::{Group, Node, Paint, PathNode, Rgba, Transform2D};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

const CACHE_BYTES: usize = 2 << 20;
const MAX_PIXELS: usize = 128 << 10;

/// Subpixel bounds, then the two device radii. Represented exactly as
/// f32 bits so that even a small movement updates the edge coverage.
#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct Key([u32; 6], usize, usize);

#[derive(Default)]
struct Cache {
    masks: HashMap<Key, Rc<[u8]>>,
    bytes: usize,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

impl Compositor<'_> {
    pub(super) fn rounded(
        &mut self,
        p: &PathNode,
        t: &Transform2D,
        clip: [i32; 4],
        c: Rgba,
    ) -> bool {
        let Some((bounds, radius)) = lower::as_round_rect(&p.path) else {
            return false;
        };
        let [l, top, r, b] = lower::map_bounds(t, bounds);
        let rect = [
            l.floor() as i32,
            top.floor() as i32,
            r.ceil() as i32,
            b.ceil() as i32,
        ];
        let visible = intersect(rect, clip);
        if c.a == 0 || empty(visible) {
            return true;
        }
        let width = rect[2].abs_diff(rect[0]) as usize;
        let height = rect[3].abs_diff(rect[1]) as usize;
        if width.saturating_mul(height) > MAX_PIXELS {
            return false;
        }
        let (x, y) = (rect[0] as f32, rect[1] as f32);
        let key = Key(
            [
                l - x,
                top - y,
                r - x,
                b - y,
                radius * t.a.abs(),
                radius * t.d.abs(),
            ]
            .map(f32::to_bits),
            width,
            height,
        );
        let cached = CACHE.with(|cache| cache.borrow().masks.get(&key).cloned());
        let mask = cached.unwrap_or_else(|| {
            let white = crate::render::Color::WHITE;
            let shape = Node::Group(Group {
                transform: *t,
                children: vec![Node::Path(
                    PathNode::new(p.path.clone()).with_fill(Paint::Solid(white.into())),
                )],
                ..Group::new()
            });
            let pixels = (self.raster)(vec![shape], rect, crate::render::Color::TRANSPARENT);
            let alpha: Rc<[u8]> = pixels
                .as_bytes()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| p[3])
                .collect();
            CACHE.with(|cache| {
                let mut cache = cache.borrow_mut();
                let bytes = alpha.len() + 96;
                if cache.bytes + bytes > CACHE_BYTES {
                    cache.masks.clear();
                    cache.bytes = 0;
                }
                cache.bytes += bytes;
                cache.masks.insert(key, alpha.clone());
            });
            alpha
        });
        self.flush();
        self.start();
        let stride = self.out.stride();
        let mode = self.mode;
        let dst = self.out.as_bytes_mut();
        let color = [c.r, c.g, c.b, c.a].map(u32::from);
        let n = (visible[2] - visible[0]) as usize;
        for y in visible[1]..visible[3] {
            let at = y as usize * stride + visible[0] as usize * 4;
            let start = (y - rect[1]) as usize * width + (visible[0] - rect[0]) as usize;
            let row = &mut dst[at..at + n * 4];
            let coverage = &mask[start..start + n];
            with_mix!(mode, Over, mask_row(row, coverage, color));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use crate::geometry::{PhysicalSize, Rect, Size};
    use crate::render::{Color, ImageOptions, Pixmap, Scene, SoftwareRenderer};
    use std::sync::Arc;

    #[test]
    fn repeated_boxes_keep_subpixel_coverage_clip_and_color() {
        let mut boxes = Scene::new(Size::new(120.0, 90.0));
        for (x, y, radius, color) in [
            (4.25, 3.0, 5.0, Color::rgb(215, 40, 92)),
            (4.25, 31.0, 5.0, Color::rgb(82, 200, 26)),
            (4.75, 59.0, 5.0, Color::rgba(35, 220, 241, 127)),
            (58.25, 3.0, 10.5, Color::WHITE),
        ] {
            boxes.fill_round_rect(Rect::from_xywh(x, y, 44.0, 21.0), radius, color);
        }
        let renderer = SoftwareRenderer::new().background(Color::rgb(17, 27, 41));
        // With no sprite the scene goes straight to the reference rasterizer.
        // Add an invisible one to exercise the software compositor as well.
        let transparent = Arc::new(Pixmap::new(PhysicalSize::new(1, 1)));
        let pixel = Rect::from_xywh(0.0, 0.0, 1.0, 1.0);
        for scale in [1.0, 1.5, 2.0, 3.0] {
            for view in [
                Rect::from_xywh(0.0, 0.0, 120.0, 90.0),
                Rect::from_xywh(10.0, 8.0, 64.0, 48.0),
            ] {
                let size = PhysicalSize::new(
                    (view.width() * scale) as u32,
                    (view.height() * scale) as u32,
                );
                // Include the invisible sprite even when culling the view
                // would otherwise leave only the reference renderer.
                let mut cached = boxes.clone();
                cached.draw_image_region(pixel, view, &transparent, &ImageOptions::new());
                let reference = renderer.render_area(&boxes, view, size);
                let actual = renderer.render_area(&cached, view, size);
                let worst = reference
                    .as_bytes()
                    .iter()
                    .zip(actual.as_bytes())
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap();
                assert!(worst <= 3, "{scale}x, {view:?}: off by {worst}");
            }
        }
    }
}
