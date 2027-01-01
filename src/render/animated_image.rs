//! Time-based playback of composited bitmap frames.

use super::{ImageError, Pixmap, image_formats};
use crate::geometry::PhysicalSize;
use oxideav_core::RuntimeContext;
use oxideav_image::OpenOptions;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug)]
struct Frame {
    pixmap: Arc<Pixmap>,
    // Exclusive end within one play. Ends strictly increase.
    end: Duration,
}

/// A decoded animation with its frame delays and play count. Clones
/// share all pixels. Each viewer can choose its own start time.
///
/// Use [`animated_image`](crate::widgets::animated_image) for playback,
/// or [`frame_at`](Self::frame_at) to sample it yourself. For a still
/// preview [`Pixmap::decode`] stops at the first frame.
#[derive(Clone, Debug)]
pub struct AnimatedImage {
    frames: Arc<[Frame]>,
    plays: u32,
}

impl AnimatedImage {
    /// Decode a GIF, APNG, animated WebP or still image. Each frame
    /// is a complete RGBA canvas. Missing and zero delays use 100 ms.
    /// A file without a loop count plays once.
    pub fn decode(bytes: &[u8]) -> Result<Self, ImageError> {
        Self::decode_with(image_formats(), bytes)
    }

    /// Decode through a custom `oxideav` format registry.
    pub fn decode_with(formats: &RuntimeContext, bytes: &[u8]) -> Result<Self, ImageError> {
        Self::from_file(oxideav_image::decode_bytes(formats, bytes)?)
    }

    /// As [`Self::decode`], with a pixel budget across *all* frames.
    /// Returns an error if the animation exceeds the budget.
    pub fn decode_limited(bytes: &[u8], max_pixels: u64) -> Result<Self, ImageError> {
        let options = OpenOptions::new().with_max_pixels(max_pixels);
        Self::from_file(oxideav_image::decode_bytes_with(
            image_formats(),
            bytes,
            &options,
        )?)
    }

    fn from_file(file: oxideav_image::ImageFile) -> Result<Self, ImageError> {
        let plays = file.loop_count().unwrap_or(1);
        Self::build(
            file.into_iter().map(|image| {
                let delay = image.delay().unwrap_or_default();
                Ok((Arc::new(Pixmap::from_decoded(image)?), delay))
            }),
            plays,
        )
    }

    /// Build a single play from complete pictures and their display
    /// times. Zero means 100 ms. Requires at least one picture, all the
    /// same size, and a total duration that fits in a [`Duration`].
    pub fn from_frames(
        frames: impl IntoIterator<Item = (Arc<Pixmap>, Duration)>,
    ) -> Result<Self, ImageError> {
        Self::build(frames.into_iter().map(Ok), 1)
    }

    fn build(
        pictures: impl Iterator<Item = Result<(Arc<Pixmap>, Duration), ImageError>>,
        plays: u32,
    ) -> Result<Self, ImageError> {
        let mut frames: Vec<Frame> = Vec::new();
        let mut end = Duration::ZERO;
        for item in pictures {
            let (pixmap, delay) = item?;
            if frames
                .first()
                .is_some_and(|f| f.pixmap.size() != pixmap.size())
            {
                return Err(ImageError::Decode("animation frames differ in size".into()));
            }
            let delay = if delay.is_zero() {
                Duration::from_millis(100)
            } else {
                delay
            };
            end = end
                .checked_add(delay)
                .ok_or_else(|| ImageError::Decode("animation duration overflow".into()))?;
            frames.push(Frame { pixmap, end });
        }
        if frames.is_empty() {
            return Err(ImageError::Decode("animation has no frames".into()));
        }
        Ok(Self {
            frames: frames.into(),
            plays,
        })
    }

    /// The dimensions of every frame, in pixels.
    pub fn size(&self) -> PhysicalSize {
        self.frames[0].pixmap.size()
    }

    /// Number of frames in one play.
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    /// A zero-based frame, or `None` past the end.
    pub fn frame(&self, index: usize) -> Option<&Arc<Pixmap>> {
        self.frames.get(index).map(|f| &f.pixmap)
    }

    /// How long frame `index` stays on screen during a play.
    pub fn frame_delay(&self, index: usize) -> Option<Duration> {
        let frame = self.frames.get(index)?;
        let start = if index == 0 {
            Duration::ZERO
        } else {
            self.frames[index - 1].end
        };
        Some(frame.end - start)
    }

    /// The duration of one play, including the final frame.
    pub fn duration(&self) -> Duration {
        self.frames.last().unwrap().end
    }

    /// Total number of plays. Zero means forever.
    pub fn plays(&self) -> u32 {
        self.plays
    }

    /// Override the total number of plays. Zero repeats forever.
    pub fn set_plays(&mut self, plays: u32) {
        self.plays = plays;
    }

    /// The zero-based frame visible at `elapsed` since the start.
    pub fn frame_index_at(&self, elapsed: Duration) -> usize {
        self.position(elapsed).0
    }

    /// The picture visible at `elapsed` since the start. A finite
    /// animation holds its final picture after it ends.
    pub fn frame_at(&self, elapsed: Duration) -> &Arc<Pixmap> {
        &self.frames[self.frame_index_at(elapsed)].pixmap
    }

    /// Time left until the next frame change, or `None` for a still
    /// image or the last picture of the final play.
    pub fn next_frame_in(&self, elapsed: Duration) -> Option<Duration> {
        self.position(elapsed).1
    }

    pub(crate) fn sample(&self, elapsed: Duration) -> (&Arc<Pixmap>, Option<Duration>) {
        let (index, next) = self.position(elapsed);
        (&self.frames[index].pixmap, next)
    }

    fn position(&self, elapsed: Duration) -> (usize, Option<Duration>) {
        let last = self.frames.len() - 1;
        if last == 0 {
            return (0, None);
        }
        // Compute the phase from the original start even when the window
        // skipped several plays. No rounding drift or total-time overflow.
        let period = self.duration().as_nanos();
        let play = elapsed.as_nanos() / period;
        if self.plays != 0 && play >= u128::from(self.plays) {
            return (last, None);
        }
        let phase = elapsed.as_nanos() % period;
        let index = self.frames.partition_point(|f| f.end.as_nanos() <= phase);
        if index == last && play + 1 == u128::from(self.plays) {
            return (last, None);
        }
        let left = self.frames[index].end.as_nanos() - phase;
        let next = Duration::new((left / 1_000_000_000) as u64, (left % 1_000_000_000) as u32);
        (index, Some(next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::time::test_clock;
    use crate::prelude::*;

    // Three 4x3 canvases. A red field, then a green top-left pixel,
    // then a blue bottom-right pixel. Later packets may be subrects.
    const GIF: &[u8] = include_bytes!("../../tests/fixtures/animation/pixels.gif");
    const APNG: &[u8] = include_bytes!("../../tests/fixtures/animation/pixels.png");
    const WEBP: &[u8] = include_bytes!("../../tests/fixtures/animation/pixels.webp");
    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn formats_agree_on_compositing_timing_and_number_of_plays() {
        for data in [GIF, APNG, WEBP] {
            let animation = AnimatedImage::decode(data).unwrap();
            assert_eq!(animation.frame_count(), 3);
            assert_eq!(animation.size(), PhysicalSize::new(4, 3));
            assert_eq!(animation.plays(), 3);
            assert_eq!(animation.duration(), MS(250));
            for (index, delay) in [40, 90, 120].into_iter().enumerate() {
                assert_eq!(animation.frame_delay(index), Some(MS(delay)));
                let frame = animation.frame(index).unwrap();
                let red = [255, 0, 0, 255];
                assert_eq!(frame.pixel(2, 1), Some(red));
                assert_eq!(
                    frame.pixel(0, 0),
                    Some(if index > 0 { [0, 255, 0, 255] } else { red })
                );
                assert_eq!(
                    frame.pixel(3, 2),
                    Some(if index == 2 { [0, 0, 255, 255] } else { red })
                );
            }
            assert!(animation.frame(3).is_none());
            assert_eq!(animation.frame_delay(3), None);
            assert_eq!(Pixmap::decode(data).unwrap(), **animation.frame(0).unwrap());
        }
    }

    #[test]
    fn budgets_include_only_the_frames_requested() {
        for data in [GIF, APNG, WEBP] {
            assert!(Pixmap::decode_limited(data, 11).is_err());
            assert!(Pixmap::decode_limited(data, 12).is_ok());
            assert!(AnimatedImage::decode_limited(data, 35).is_err());
            assert_eq!(
                AnimatedImage::decode_limited(data, 36)
                    .unwrap()
                    .frame_count(),
                3
            );
        }
        assert!(matches!(
            AnimatedImage::decode(b"???"),
            Err(ImageError::UnknownFormat)
        ));
    }

    #[test]
    fn boundaries_skip_missed_frames_and_leave_the_last_picture_visible() {
        let animation = AnimatedImage::decode(GIF).unwrap();
        for (elapsed, index, delay) in [
            (0, 0, Some(40)),
            (39, 0, Some(1)),
            (40, 1, Some(90)),
            (129, 1, Some(1)),
            (130, 2, Some(120)),
            (249, 2, Some(1)),
            (250, 0, Some(40)),
            (490, 2, Some(10)),
            (540, 1, Some(90)),
            (630, 2, None),
            (750, 2, None),
            (903, 2, None),
        ] {
            assert_eq!(animation.frame_index_at(MS(elapsed)), index);
            assert_eq!(animation.next_frame_in(MS(elapsed)), delay.map(MS));
            assert!(Arc::ptr_eq(
                animation.frame_at(MS(elapsed)),
                animation.frame(index).unwrap()
            ));
        }
        assert_eq!(animation.frame_index_at(Duration::MAX), 2);
        let mut looping = animation.clone();
        looping.set_plays(0);
        assert_eq!(animation.plays(), 3);
        assert_eq!(looping.frame_index_at(MS(750)), 0);
        assert_eq!(looping.next_frame_in(MS(123_750)), Some(MS(40)));
        assert_eq!(
            looping.next_frame_in(Duration::MAX),
            Some(Duration::from_nanos(1))
        );
        assert!(Arc::ptr_eq(
            animation.frame(0).unwrap(),
            looping.frame(0).unwrap()
        ));
    }

    #[test]
    fn manual_frames_validate_shapes_and_duration_and_stills_need_no_wake() {
        let a = Arc::new(Pixmap::new(PhysicalSize::new(1, 1)));
        let b = Arc::new(Pixmap::new(PhysicalSize::new(2, 1)));
        assert!(AnimatedImage::from_frames([]).is_err());
        assert!(AnimatedImage::from_frames([(a.clone(), MS(1)), (b, MS(1))]).is_err());
        assert!(
            AnimatedImage::from_frames([(a.clone(), Duration::MAX), (a.clone(), MS(1))]).is_err()
        );
        let mut still = AnimatedImage::from_frames([(a.clone(), Duration::ZERO)]).unwrap();
        assert_eq!(still.duration(), MS(100));
        assert_eq!(still.plays(), 1);
        still.set_plays(0);
        assert_eq!(still.next_frame_in(Duration::ZERO), None);
        let huge =
            AnimatedImage::from_frames([(a.clone(), MS(20)), (a, Duration::MAX - MS(20))]).unwrap();
        assert_eq!(huge.duration(), Duration::MAX);
        assert_eq!(huge.next_frame_in(MS(5)), Some(MS(15)));
    }

    #[test]
    fn nested_memos_resume_playback_when_reduced_motion_is_turned_off() {
        let mut animation = AnimatedImage::decode(WEBP).unwrap();
        animation.set_plays(0);
        let mut app = App::new(animation, |clip, cx| {
            cx.memo("card", (), |cx| {
                cx.memo("animation", (), |cx| {
                    animated_image(cx, clip, Duration::ZERO)
                })
            })
        })
        .logical_size(Size::new(4., 3.))
        .no_font();
        for reduced in [true, true, false, true, false] {
            crate::anim::set_reduced_motion(Some(reduced));
            app.render_once();
            assert_eq!(app.next_frame_delay().is_none(), reduced);
        }
        crate::anim::set_reduced_motion(None);
    }

    #[test]
    fn widget_asks_only_for_visible_changes_and_respects_reduced_motion() {
        crate::anim::set_reduced_motion(Some(false));
        let mut animation = AnimatedImage::decode(APNG).unwrap();
        animation.set_plays(1);
        let start = crate::anim::now() + MS(100);
        let mut app = App::new(animation, move |a, cx| animated_image(cx, a, start))
            .logical_size(Size::new(4.0, 3.0))
            .no_font();
        assert_eq!(app.render_once().pixel(0, 0), Some([255, 0, 0, 255]));
        assert!(!app.animating());
        assert_eq!(app.next_frame_delay(), Some(MS(140)));
        test_clock::advance(MS(160));
        assert_eq!(app.render_once().pixel(0, 0), Some([0, 255, 0, 255]));
        assert_eq!(app.next_frame_delay(), Some(MS(70)));
        crate::anim::set_reduced_motion(Some(true));
        assert_eq!(app.render_once().pixel(0, 0), Some([255, 0, 0, 255]));
        assert_eq!(app.next_frame_delay(), None);
        crate::anim::set_reduced_motion(Some(false));
        test_clock::advance(MS(70));
        assert_eq!(app.render_once().pixel(3, 2), Some([0, 0, 255, 255]));
        assert_eq!(app.next_frame_delay(), None);
        crate::anim::set_reduced_motion(None);
    }
}
