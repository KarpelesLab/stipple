//! Pictures drawn over a video's picture: straight-alpha RGBA images,
//! each placed in a space laid over the picture's box (the area the frame
//! fills in the view, its letterboxing left out), drawn by the view with
//! the frame.
//!
//! An ASS script's events come here typeset at the picture's own device
//! pixels, one image each, drawn without resampling. Picture subtitles
//! (PGS, VobSub: timed images in their own canvas, say 1920×1080) would
//! come the same way, in a space of their canvas's size, scaled into the
//! picture.

use crate::geometry::{PhysicalSize, Rect, Size};
use crate::render::{Pixmap, Scene};
use std::sync::Arc;

/// One image over the picture.
#[derive(Clone, Debug)]
pub(crate) struct OverlayImage {
    /// Where it goes, in the overlay's space (its pixels, for the
    /// picture's device pixels).
    pub rect: Rect,
    /// Its pixels, straight alpha. Kept by the caller while they don't
    /// change: the same `Arc` drawn again is the same texture on a GPU,
    /// uploaded once.
    pub pixmap: Arc<Pixmap>,
}

/// The picture's size in device pixels at `scale` (physical per logical
/// pixel): the space an overlay drawn at the screen's resolution is in.
pub(crate) fn device_size(picture: Rect, scale: f64) -> PhysicalSize {
    let px = |v: f64| (v * scale).round().clamp(0.0, f64::from(u32::MAX)) as u32;
    PhysicalSize::new(px(picture.width()), px(picture.height()))
}

/// Draw `images`, in the space `space` laid over `picture`, into `scene`
/// (whose scale is its device pixels per logical pixel), in order.
///
/// A space of the picture's device size ([`device_size`]) is the picture
/// at the screen's pixels: each image is drawn pixel for pixel, its corner
/// on a device pixel. Another space is stretched to the picture.
pub(crate) fn draw(scene: &mut Scene, picture: Rect, space: Size, images: &[OverlayImage]) {
    if images.is_empty() || !(space.width > 0.0 && space.height > 0.0) {
        return;
    }
    let scale = scene.scale();
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let device = device_size(picture, scale);
    let exact = space == Size::new(f64::from(device.width), f64::from(device.height));
    let (fx, fy, ox, oy) = if exact {
        // The picture's corner on a device pixel, so the images' pixels
        // land on the screen's.
        (
            1.0 / scale,
            1.0 / scale,
            (picture.min_x() * scale).round() / scale,
            (picture.min_y() * scale).round() / scale,
        )
    } else {
        (
            picture.width() / space.width,
            picture.height() / space.height,
            picture.min_x(),
            picture.min_y(),
        )
    };
    for image in images {
        let r = image.rect;
        let rect = Rect::from_xywh(
            ox + r.min_x() * fx,
            oy + r.min_y() * fy,
            r.width() * fx,
            r.height() * fy,
        );
        if rect.width() > 0.0 && rect.height() > 0.0 {
            scene.draw_image(rect, image.pixmap.clone());
        }
    }
}
