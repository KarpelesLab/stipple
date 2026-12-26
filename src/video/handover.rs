//! A platform decoder that refuses the stream after it started, handed
//! over to the software one. [`Handover`] wraps the platform's decoder
//! where this build has a software decoder for the codec: it keeps the
//! packets of the last two groups of pictures (from the sync sample before
//! the last one), and when the platform's decoder fails on a packet, at
//! the end or at a seek, it opens the software decoder, feeds it those
//! packets again and goes on with it. It feeds them from the last sync
//! sample, or from the one before where the platform's decoder hasn't
//! given a frame of the last group yet: it may still have held the end of
//! the group before (the reference frame a B-frame decoder gives once the
//! next one comes), which would be lost. Frames the platform's decoder
//! gave already aren't given twice.
//!
//! The player then says `"software"` ([`Video::decoder`](super::Video::decoder))
//! from the next frame shown, and the reason is written to stderr, as a
//! failure is.

use super::VideoError;
use super::player::{Coded, Decoded, FrameDecoder};
use std::time::Duration;

/// The packets kept, at most: past this (a stream that marks no sync
/// sample, very long groups of pictures) the older group is let go of,
/// then the last one too until the next sync sample, and a failure
/// meanwhile fails the video.
const KEEP: usize = 64 << 20;

/// Packets in a row a platform decoder couldn't decode (skipped, as
/// players skip bad data) that make it a decoder refusing the stream,
/// where a software one takes over: it then fails rather than skip on.
#[cfg_attr(
    not(any(target_os = "macos", target_os = "ios", target_os = "windows")),
    allow(dead_code)
)]
pub(super) const REFUSED_RUN: u32 = 8;

/// A frame of the software decoder this close to one the platform's gave
/// is that frame again (the decoders round times differently:
/// microseconds, 100 ns).
const SAME: Duration = Duration::from_millis(1);

/// A packet kept to be fed again.
struct Kept {
    data: Vec<u8>,
    pts: Option<Duration>,
    key: bool,
}

/// Opens the decoder the stream is handed over to.
pub(super) type Software = Box<dyn FnOnce() -> Result<Box<dyn FrameDecoder>, VideoError> + Send>;

pub(super) struct Handover {
    decoder: Box<dyn FrameDecoder>,
    /// Until the stream is handed over: what opens the software decoder.
    software: Option<Software>,
    /// The packets fed since the sync sample before the last one (or the
    /// start, or the last seek), where the last one is among them, and
    /// their size.
    kept: Vec<Kept>,
    last_key: usize,
    bytes: usize,
    /// More than [`KEEP`] in the last group: nothing to hand over until
    /// the next.
    overflow: bool,
    /// The times of the frames given since the first packet kept was fed,
    /// and where those given since the last sync sample was fed start.
    given: Vec<Duration>,
    given_since_key: usize,
    /// Once handed over: the times of frames given already, which the
    /// software decoder gives again.
    repeated: Vec<Duration>,
    out: Vec<Decoded>,
}

fn message(e: &VideoError) -> &str {
    match e {
        VideoError::Unsupported(m) | VideoError::Decode(m) | VideoError::Io(m) => m,
    }
}

impl Handover {
    /// `decoder` (the platform's), handed over to what `software` opens
    /// when it fails.
    pub(super) fn new(decoder: Box<dyn FrameDecoder>, software: Software) -> Self {
        Self {
            decoder,
            software: Some(software),
            kept: Vec::new(),
            last_key: 0,
            bytes: 0,
            overflow: false,
            given: Vec::new(),
            given_since_key: 0,
            repeated: Vec::new(),
            out: Vec::new(),
        }
    }

    /// Take the decoder's frames: the platform's noted, the software's
    /// given only where the platform's weren't.
    fn take(&mut self) {
        let mut frames = self.decoder.receive();
        if self.software.is_some() {
            if !self.overflow {
                self.given.extend(frames.iter().map(|f| f.time));
            }
        } else if !self.repeated.is_empty() {
            let repeated = &mut self.repeated;
            frames.retain(
                |f| match repeated.iter().position(|t| t.abs_diff(f.time) < SAME) {
                    Some(i) => {
                        repeated.swap_remove(i);
                        false
                    }
                    None => true,
                },
            );
        }
        self.out.extend(frames);
    }

    /// Let go of the group before the last one: the last starts the
    /// packets kept.
    fn drop_older(&mut self) {
        let older = self.kept.drain(..self.last_key);
        self.bytes -= older.map(|k| k.data.len()).sum::<usize>();
        self.last_key = 0;
        self.given.drain(..self.given_since_key);
        self.given_since_key = 0;
    }

    /// Forget every packet kept (a seek, or more than [`KEEP`]).
    fn forget(&mut self) {
        self.kept = Vec::new();
        self.last_key = 0;
        self.bytes = 0;
        self.given = Vec::new();
        self.given_since_key = 0;
    }

    /// Keep `packet` to feed again: from a sync sample on, the group
    /// before the last one let go of.
    fn keep(&mut self, packet: &Coded<'_>) {
        if packet.key {
            self.drop_older();
            self.last_key = self.kept.len();
            self.given_since_key = self.given.len();
            self.overflow = false;
        }
        if self.overflow {
            return;
        }
        self.bytes += packet.data.len();
        if self.bytes > KEEP {
            self.drop_older();
        }
        if self.bytes > KEEP {
            self.overflow = true;
            self.forget();
            return;
        }
        self.kept.push(Kept {
            data: packet.data.to_vec(),
            pts: packet.pts,
            key: packet.key,
        });
    }

    /// The platform's decoder failed with `e`: open the software decoder
    /// and feed it the packets kept (or say `e`, where there's nothing to
    /// hand over).
    fn hand_over(&mut self, e: VideoError) -> Result<(), VideoError> {
        if self.overflow || self.software.is_none() {
            return Err(e);
        }
        // What it gave on the way to failing is shown all the same (and
        // noted as given).
        self.take();
        let Some(software) = self.software.take() else {
            return Err(e);
        };
        let from = self.decoder.name();
        let decoder = software().map_err(|s| {
            VideoError::Decode(format!(
                "{from}: {}; and in software: {}",
                message(&e),
                message(&s)
            ))
        })?;
        eprintln!(
            "stipple: video: {from} refused the stream ({}): decoding on in software",
            message(&e)
        );
        self.decoder = decoder;
        // From the last sync sample once a frame of its group has come
        // out (all of the group before has then: those come out in
        // presentation order, or in decode order, before it); else from
        // the one before.
        let key = self.kept.get(self.last_key).and_then(|k| k.pts);
        let since_key = &self.given[self.given_since_key..];
        let from_last = key.is_some_and(|k| since_key.iter().any(|&t| t + SAME >= k));
        let kept = std::mem::take(&mut self.kept);
        let skip = if from_last { self.last_key } else { 0 };
        self.repeated = std::mem::take(&mut self.given);
        self.forget();
        for p in kept.iter().skip(skip) {
            self.decoder.send(Coded {
                data: &p.data,
                pts: p.pts,
                key: p.key,
            })?;
            self.take();
        }
        Ok(())
    }
}

impl FrameDecoder for Handover {
    fn send(&mut self, packet: Coded<'_>) -> Result<(), VideoError> {
        if self.software.is_some() {
            self.keep(&packet);
            if let Err(e) = self.decoder.send(packet) {
                // (The packet is among those kept.)
                return self.hand_over(e);
            }
        } else {
            self.decoder.send(packet)?;
        }
        self.take();
        Ok(())
    }

    fn receive(&mut self) -> Vec<Decoded> {
        self.take();
        std::mem::take(&mut self.out)
    }

    fn flush(&mut self) -> Result<(), VideoError> {
        if let Err(e) = self.decoder.flush() {
            self.hand_over(e)?;
            self.decoder.flush()?;
        }
        self.take();
        Ok(())
    }

    fn reset(&mut self) -> Result<(), VideoError> {
        self.out.clear();
        self.forget();
        self.overflow = false;
        self.repeated.clear();
        if let Err(e) = self.decoder.reset() {
            // Nothing to feed again: the software decoder starts where
            // the seek lands.
            self.hand_over(e)?;
            self.out.clear();
        }
        Ok(())
    }

    fn reorder_depth(&self) -> usize {
        self.decoder.reorder_depth()
    }

    fn name(&self) -> &'static str {
        self.decoder.name()
    }
}

#[cfg(test)]
thread_local! {
    /// A decoder made on this thread for a codec the software decoders
    /// take is, in place of the platform's, [`Refusing`]: it decodes in
    /// software and refuses the stream once it has given this many frames.
    pub(super) static REFUSE_AFTER: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
}

/// A stand-in for a platform decoder that takes the stream and refuses it
/// later: the software decoder, failing every packet (and the end) once
/// it has given `after` frames, and the end where it would give more (the
/// frames it held are lost, as a platform decoder's are).
#[cfg(test)]
pub(super) struct Refusing {
    inner: super::soft::SoftDecoder,
    after: usize,
    given: usize,
    /// The frames the end gave, to be received.
    end: Vec<Decoded>,
}

#[cfg(test)]
impl Refusing {
    pub(super) fn new(
        params: &oxideav_core::CodecParameters,
        frame_time: Duration,
        after: usize,
    ) -> Result<Self, VideoError> {
        Ok(Self {
            inner: super::soft::SoftDecoder::new(params, frame_time)?,
            after,
            given: 0,
            end: Vec::new(),
        })
    }

    fn check(&self, more: usize) -> Result<(), VideoError> {
        if self.given + more > self.after || self.given >= self.after {
            Err(VideoError::Decode(
                "the test decoder refuses the stream".into(),
            ))
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
impl FrameDecoder for Refusing {
    fn send(&mut self, packet: Coded<'_>) -> Result<(), VideoError> {
        self.check(0)?;
        self.inner.send(packet)
    }
    fn receive(&mut self) -> Vec<Decoded> {
        let mut frames = std::mem::take(&mut self.end);
        frames.extend(self.inner.receive());
        self.given += frames.len();
        frames
    }
    fn flush(&mut self) -> Result<(), VideoError> {
        self.check(0)?;
        self.inner.flush()?;
        // The frames it held: refused where they'd take it past `after`
        // (nine given of ten: it refuses the end).
        let end = self.inner.receive();
        self.check(end.len())?;
        self.end = end;
        Ok(())
    }
    fn reset(&mut self) -> Result<(), VideoError> {
        self.inner.reset()
    }
    fn reorder_depth(&self) -> usize {
        // As a platform decoder giving its frames in decode order.
        2
    }
    fn name(&self) -> &'static str {
        "refusing"
    }
}

#[cfg(test)]
mod tests {
    use super::REFUSE_AFTER;
    use crate::geometry::{PhysicalSize, Rect, ScaleFactor, Size};
    use crate::render::{Color, ExternalImage, Scene, SoftwareRenderer};
    use crate::video::player::Stream;
    use crate::video::{Source, Video, VideoOptions, VideoStatus};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// MPEG-2 in Matroska, ten frames at 10 per second, closed groups of
    /// pictures from 0, 0.4 and 0.8 s with B-frames; red and blue halves
    /// for half a second, then lime and yellow (see `tests.rs`).
    const MPEG2: &[u8] = include_bytes!("testdata/bars-mpeg2.mkv");

    /// Refusing after `after` frames on this thread while `f` runs.
    fn refusing<T>(after: usize, f: impl FnOnce() -> T) -> T {
        REFUSE_AFTER.with(|r| r.set(Some(after)));
        let out = f();
        REFUSE_AFTER.with(|r| r.set(None));
        out
    }

    /// The left half's color of `image`, drawn in software.
    fn left(image: &Arc<ExternalImage>) -> [u8; 3] {
        let size = image.size();
        let (w, h) = (f64::from(size.width), f64::from(size.height));
        let mut scene = Scene::new(Size::new(w, h));
        scene.draw_external(Rect::from_xywh(0.0, 0.0, w, h), image);
        let p = SoftwareRenderer::new()
            .background(Color::BLACK)
            .render(scene, ScaleFactor::IDENTITY);
        let px = p.pixel(size.width / 4, size.height / 2).expect("a pixel");
        [px[0], px[1], px[2]]
    }

    fn about(px: [u8; 3], want: [u8; 3]) -> bool {
        (0..3).all(|i| px[i].abs_diff(want[i]) <= 40)
    }

    /// However many frames the platform's decoder gave before refusing
    /// (none: it refuses the first packet; nine: it refuses the end), the
    /// stream decodes on in software from the last sync sample: every
    /// frame once, in order, each its right picture.
    #[test]
    fn a_decoder_that_refuses_the_stream_partway_hands_it_to_software() {
        for after in 0..=10 {
            let mut s = refusing(after, || Stream::open(Source::Bytes(MPEG2.into()), true))
                .expect("the clip opens");
            assert_eq!(s.decoder_name(), "refusing");
            let mut times = Vec::new();
            while let Some(f) = s.next().unwrap() {
                let want = if f.time < Duration::from_millis(500) {
                    [255, 0, 0]
                } else {
                    [0, 255, 0]
                };
                let px = left(&f.image);
                assert!(
                    about(px, want),
                    "refusing after {after}: the frame at {:?} is {px:?}",
                    f.time
                );
                times.push(f.time.as_millis());
            }
            assert_eq!(
                times,
                (0..10).map(|i| i * 100).collect::<Vec<_>>(),
                "refusing after {after}"
            );
            // Ten frames given: it never refused.
            let by = if after < 10 { "software" } else { "refusing" };
            assert_eq!(s.decoder_name(), by, "refusing after {after}");

            // A seek after it: the software decoder's, or the platform's
            // that refuses again at once (it gave ten).
            let f = s.seek(Duration::from_millis(700)).unwrap().unwrap();
            assert_eq!(f.time, Duration::from_millis(700));
            assert!(about(left(&f.image), [0, 255, 0]));
            assert_eq!(s.decoder_name(), "software", "refusing after {after}");
        }
    }

    /// The player plays on through the handover, to the end, and says
    /// the software decoder decodes it from then on.
    #[test]
    fn the_player_plays_on_in_software_and_says_so() {
        let video = refusing(4, || {
            Video::open(MPEG2, VideoOptions::new()).expect("the clip opens")
        });
        // Paused at the first frame (nothing more is decoded meanwhile):
        // the platform's decoder, which gave four frames.
        let wait = |what: &str, ok: &dyn Fn() -> bool| {
            let start = Instant::now();
            while !ok() {
                if let VideoStatus::Failed(e) = video.status() {
                    panic!("waiting for {what}: the video failed: {e}");
                }
                assert!(start.elapsed() < Duration::from_secs(120), "no {what}");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait("the first frame", &|| {
            video.frame().is_some() && video.status() == VideoStatus::Paused
        });
        assert_eq!(video.decoder(), "refusing");
        let shown = Arc::new(Mutex::new(Vec::new()));
        let seen = shown.clone();
        video.on_frame(move |f| seen.lock().unwrap().push(f.timestamp));
        video.play();
        wait("the end", &|| video.status() == VideoStatus::Ended);
        assert_eq!(video.decoder(), "software");
        assert_eq!(video.size(), PhysicalSize::new(160, 120));
        assert_eq!(video.position(), Duration::from_millis(900));
        let times = shown.lock().unwrap().clone();
        assert!(
            times.windows(2).all(|w| w[0] < w[1]),
            "out of order or twice: {times:?}"
        );
    }
}
