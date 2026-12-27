//! The element showing a video: [`video_view`], and [`VideoView`] to set
//! how it draws subtitles.

use super::Video;
use super::subtitles::{self, SubtitleLook};
use crate::core::{BoxStyle, CanvasId, Cx, Element, Role};
use crate::geometry::Rect;
use crate::render::{Color, ImageOptions, Scene};
use std::time::Duration;

/// The canvas ids video views take: this plus the video's number, out of
/// the way of the small numbers apps choose (and of the camera's).
const CANVAS_BASE: u32 = 0x71DE_0000;

/// The current frame of `video`, as large as fits the element's box with
/// its aspect kept (centered, black bars filling the rest), black until the
/// first frame, and over it the video's subtitles
/// ([`Video::set_subtitles`]) in the default [`SubtitleLook`]. It grows to
/// fill its parent by default; size it like any element.
///
/// It repaints by itself as frames come, without the view being rebuilt.
/// On a GPU renderer a hardware decoder's buffer is drawn as it is (an
/// `IOSurface` on Metal), and a picture decoded into memory (a software
/// decoder's, one read back) goes up as its YUV planes, converted in the
/// shader; the software renderer converts each frame once.
/// [`VideoView`] draws the subtitles in another look.
pub fn video_view<S: 'static>(cx: &Cx<S>, video: &Video) -> Element {
    VideoView::new(video).view(cx)
}

/// A [`video_view`] with its options: how it draws subtitles.
///
/// ```no_run
/// use stipple::prelude::*;
/// use stipple::video::{SubtitleLook, Video, VideoView};
///
/// fn view(video: &Video, cx: &mut Cx<Video>) -> Element {
///     VideoView::new(video)
///         .subtitle_look(SubtitleLook::new().background(None).outline(Some(Color::BLACK)))
///         .view(cx)
/// }
/// # let _ = view;
/// ```
#[derive(Debug)]
pub struct VideoView {
    video: Video,
    look: SubtitleLook,
}

impl VideoView {
    /// A view of `video`, subtitles in the default look.
    pub fn new(video: &Video) -> Self {
        Self {
            video: video.clone(),
            look: SubtitleLook::default(),
        }
    }

    /// Draw the subtitles as `look` says.
    pub fn subtitle_look(mut self, look: SubtitleLook) -> Self {
        self.look = look;
        self
    }

    /// The element.
    ///
    /// The subtitles are drawn by the view, with the frame: the cues active
    /// at the frame showing (at the position a stream's seek waits at), so
    /// they follow a pause, a seek and the playback rate; or, for an ASS
    /// script (`Video::set_ass_subtitles`, the `ass` feature), its events
    /// showing then, typeset over the picture at the screen's pixels. They're
    /// also in the accessibility tree as an alert (a polite live region),
    /// named by their text, which a screen reader announces as each cue
    /// comes: the view asks for a rebuild when the cues showing change.
    pub fn view<S: 'static>(self, cx: &Cx<S>) -> Element {
        let video = self.video;
        let look = self.look;
        let id = CanvasId(CANVAS_BASE.wrapping_add(video.id()));
        let handle = cx.handle();
        video.set_wake(id.0, Box::new(move || handle.invalidate_canvas(id)));
        let shared = video.shared().clone();
        #[allow(unused_mut)]
        let mut spoken = subtitles::for_tree(&shared, video.position());
        #[cfg(feature = "ass")]
        {
            let typeset = super::typeset::for_tree(&shared, video.position());
            if !typeset.is_empty() {
                if !spoken.is_empty() {
                    spoken.push('\n');
                }
                spoken.push_str(&typeset);
            }
        }
        let rebuild = cx.handle();
        let canvas = Element::canvas(id, move |c| {
            let size = c.size();
            let bounds = Rect::from_xywh(0.0, 0.0, size.width, size.height);
            c.fill_rect(bounds, Color::BLACK);
            let (frame, at) = {
                let st = shared.lock();
                let at = st
                    .target
                    .or_else(|| st.frame.as_ref().map(|f| f.timestamp))
                    .unwrap_or(Duration::ZERO);
                (st.frame.clone(), at)
            };
            #[cfg(feature = "ass")]
            let video_size = frame.as_ref().map(|f| f.image.size());
            let picture = frame
                .and_then(|frame| draw_contained(c, bounds, &frame.image))
                .unwrap_or(bounds);
            let (showing, stale) = subtitles::for_paint(&shared, at);
            if let Some((subs, active)) = &showing {
                let cues: Vec<_> = active.iter().map(|&i| &subs.cues()[i]).collect();
                subtitles::draw(c, picture, &cues, &look);
            }
            #[cfg(feature = "ass")]
            let stale = super::typeset::paint(c, &shared, picture, at, video_size) || stale;
            if stale {
                rebuild.update(|_| {});
            }
        })
        .grow(1.0);
        let mut layers = vec![canvas];
        if !spoken.is_empty() {
            layers.push(
                Element::boxed(BoxStyle::default())
                    .role(Role::Alert)
                    .a11y_label(spoken),
            );
        }
        Element::layers(layers).grow(1.0)
    }
}

/// Draw `image` as large as fits `bounds`, centered, its aspect kept;
/// where it went (`None` for an image of no size or no room). A YUV
/// picture in memory is drawn as one
/// ([`Scene::draw_yuv_image_region`](crate::render::Scene::draw_yuv_image_region),
/// which `draw_external_region` hands it to).
pub(crate) fn draw_contained(
    scene: &mut Scene,
    bounds: Rect,
    image: &std::sync::Arc<crate::render::ExternalImage>,
) -> Option<Rect> {
    let size = image.size();
    let (w, h) = (size.width as f64, size.height as f64);
    if w <= 0.0 || h <= 0.0 || bounds.width() <= 0.0 || bounds.height() <= 0.0 {
        return None;
    }
    let s = (bounds.width() / w).min(bounds.height() / h);
    let center = bounds.center();
    let dst = Rect::from_xywh(center.x - w * s / 2.0, center.y - h * s / 2.0, w * s, h * s);
    scene.draw_external_region(
        Rect::from_xywh(0.0, 0.0, w, h),
        dst,
        image,
        &ImageOptions::new(),
    );
    Some(dst)
}
