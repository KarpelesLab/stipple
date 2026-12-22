//! The corners of a frame the GPU presents straight to the window, for a
//! backend that colors what is around its frames from them: Android's system
//! bars, and the window around the content rectangle, take the color of the
//! frame's top-left pixel (and, edge to edge, the bars' icons go dark or
//! light by what is under them). Through a `Surface` the backend reads them
//! from the pixmap; the GPU's frame is never read back, so those pixels are
//! drawn on the CPU, each alone, when a frame may have changed them
//! ([`Window::gpu_frame`](crate::platform::Window::gpu_frame)).

use crate::geometry::{PhysicalSize, Rect, ScaleFactor};
use crate::render::{Color, Scene, SoftwareRenderer};

/// Whether a frame that changes `dirty` (physical pixels, `None` for all of
/// it) of the last one may change its top-left or bottom-left pixel, `height`
/// rows down.
pub(super) fn reaches_left(dirty: Option<[i32; 4]>, height: i32) -> bool {
    dirty.is_none_or(|[x0, y0, _, y1]| x0 <= 0 && (y0 <= 0 || y1 >= height))
}

/// The pixel at (`x`, `y`) of the frame the CPU draws of `scene` (straight
/// RGBA), without the frame: that one pixel rasterized, of what reaches it.
pub(super) fn pixel(
    scene: &Scene,
    background: Color,
    scale: ScaleFactor,
    x: u32,
    y: u32,
) -> Option<[u8; 4]> {
    // Where the whole frame puts that pixel (see
    // `SoftwareRenderer::render_at`: the scene fitted to the frame's whole
    // pixels, centered).
    let logical = scene.logical_size();
    let physical = scale.to_physical(logical);
    let (pw, ph) = (physical.width.max(1) as f64, physical.height.max(1) as f64);
    if logical.width <= 0.0 || logical.height <= 0.0 {
        return None;
    }
    let s = (pw / logical.width).min(ph / logical.height);
    let (e, f) = (
        (pw - logical.width * s) / 2.0,
        (ph - logical.height * s) / 2.0,
    );
    let view = Rect::from_xywh((x as f64 - e) / s, (y as f64 - f) / s, 1.0 / s, 1.0 / s);
    SoftwareRenderer::new()
        .background(background)
        .render_area(scene, view, PhysicalSize::new(1, 1))
        .pixel(0, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Size;

    #[test]
    fn a_pixel_is_the_cpu_frames() {
        let background = Color::rgb(18, 14, 28);
        let scale = ScaleFactor::new(2.625);
        let mut scene = Scene::new(Size::new(120.0, 50.0));
        // A scrim over most of it, and something else in the bottom corner.
        scene.fill_rect(
            Rect::from_xywh(0.0, 0.0, 120.0, 40.0),
            Color::rgba(0, 0, 0, 0x40),
        );
        scene.fill_rect(
            Rect::from_xywh(0.0, 40.0, 30.0, 10.0),
            Color::rgb(200, 180, 90),
        );
        let frame = SoftwareRenderer::new()
            .background(background)
            .render(scene.clone(), scale);
        let size = frame.size();
        for (x, y) in [
            (0, 0),
            (0, size.height - 1),
            (size.width - 1, 0),
            (size.width - 1, size.height - 1),
            (40, 110),
        ] {
            assert_eq!(
                pixel(&scene, background, scale, x, y),
                frame.pixel(x, y),
                "at ({x}, {y})"
            );
        }
        // Not the background the GPU clears with, and not one color.
        assert_ne!(frame.pixel(0, 0), Some([18, 14, 28, 255]));
        assert_ne!(frame.pixel(0, 0), frame.pixel(0, size.height - 1));
    }

    #[test]
    fn only_a_frame_that_reaches_a_left_corner_is_read() {
        assert!(reaches_left(None, 131));
        assert!(reaches_left(Some([0, 0, 10, 10]), 131));
        assert!(reaches_left(Some([0, 100, 10, 131]), 131));
        assert!(!reaches_left(Some([0, 1, 315, 130]), 131));
        assert!(!reaches_left(Some([1, 0, 315, 131]), 131));
    }
}
