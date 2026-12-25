//! Software decoding through oxideav's codec registry, pure Rust: MPEG-1/2
//! (`oxideav-mpeg12video`, always), and H.264 (`oxideav-h264`), HEVC
//! (`oxideav-h265`) and AV1 (`oxideav-av1`) with the features of those
//! names. Their frames come out in presentation order as planar Y'CbCr
//! (8 to 12 bits, 4:2:0, 4:2:2 or 4:4:4), converted here to RGBA and
//! handed over as pixels.
//!
//! H.264, HEVC and AV1 frames carry their packet's time and are described
//! by the decoder (`Decoder::output_params`: the visible size, the layout,
//! the color signal); MPEG-1/2's count frames and describe nothing, so each
//! takes the smallest time of those fed and its planes say its layout.

use super::VideoError;
use super::player::{Coded, Decoded, FrameDecoder, context, decode_err};
use crate::geometry::PhysicalSize;
use crate::render::{ExternalImage, Pixmap};
use oxideav_core::{
    CodecParameters, ColorRange, ColorSignal, Decoder, Error, ExecutionContext, Frame, Packet,
    PixelFormat, TimeBase, VideoFrame, VideoPlane,
};
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::Arc;
use std::time::Duration;

/// The codecs decoded here in this build.
pub(super) fn decodes(codec: &str) -> bool {
    matches!(codec, "mpeg1video" | "mpeg2video")
        || (cfg!(feature = "h264") && codec == "h264")
        || (cfg!(feature = "hevc") && matches!(codec, "hevc" | "h265"))
        || (cfg!(feature = "av1") && codec == "av1")
}

/// The feature that brings `codec`'s software decoder.
pub(super) fn feature_for(codec: &str) -> Option<&'static str> {
    match codec {
        "h264" => Some("h264"),
        "hevc" | "h265" => Some("hevc"),
        "av1" => Some("av1"),
        _ => None,
    }
}

/// The threads a decoder may use: a 1080p AV1 or HEVC stream needs
/// several to keep up, and more than 8 buy little for one video while each
/// holds pictures in flight.
fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().min(8))
}

/// The microsecond time base packets are handed over in.
const MICROS: TimeBase = TimeBase::new(1, 1_000_000);

pub(super) struct SoftDecoder {
    decoder: Box<dyn Decoder>,
    /// The decoder stamps each frame with its packet's time (H.264, HEVC,
    /// AV1); else (MPEG-1/2) `times` gives them.
    stamped: bool,
    /// The presentation times of the packets fed and not matched to a
    /// frame yet, smallest first: frames come out in presentation order,
    /// so each takes the smallest.
    times: BinaryHeap<Reverse<Duration>>,
    last: Option<Duration>,
    frame_time: Duration,
    /// What the decoder says its frames are, and the generation it said it
    /// in (asked again when that moves).
    shape: Option<Shape>,
    generation: u64,
    /// The container's color signal, for what the bitstream leaves open.
    signal: ColorSignal,
    out: Vec<Decoded>,
}

impl SoftDecoder {
    pub(super) fn new(params: &CodecParameters, frame_time: Duration) -> Result<Self, VideoError> {
        let mut decoder = context().codecs.first_decoder(params).map_err(decode_err)?;
        decoder.set_execution_context(&ExecutionContext::with_threads(threads()));
        let stamped = !matches!(params.codec_id.as_str(), "mpeg1video" | "mpeg2video");
        Ok(Self {
            decoder,
            stamped,
            times: BinaryHeap::new(),
            last: None,
            frame_time,
            shape: None,
            generation: 0,
            signal: params.color_signal,
            out: Vec::new(),
        })
    }

    fn next_time(&mut self, stamp: Option<i64>) -> Duration {
        let guess = || self.last.map_or(Duration::ZERO, |t| t + self.frame_time);
        let time = if self.stamped {
            stamp.map_or_else(guess, |us| Duration::from_micros(us.max(0) as u64))
        } else {
            match self.times.pop() {
                Some(Reverse(t)) => t,
                None => guess(),
            }
        };
        self.last = Some(time);
        time
    }

    fn drain(&mut self) -> Result<(), VideoError> {
        loop {
            match self.decoder.receive_frame() {
                Ok(Frame::Video(v)) => {
                    let time = self.next_time(v.pts);
                    let generation = self.decoder.output_params_generation();
                    if self.shape.is_none() || generation != self.generation {
                        self.generation = generation;
                        let p = self.decoder.output_params();
                        self.shape = Some(Shape::of(p.as_ref(), self.signal));
                    }
                    let shape = self.shape.unwrap_or_else(|| Shape::of(None, self.signal));
                    if let Some(image) = to_image(&v, &shape) {
                        self.out.push(Decoded {
                            time,
                            image: Arc::new(image),
                        });
                    }
                }
                // The frames after it are of a new shape (a new sequence).
                Ok(Frame::StreamParams(p)) => {
                    self.generation = self.decoder.output_params_generation();
                    self.shape = Some(Shape::of(Some(&p), self.signal));
                }
                Ok(_) => {}
                Err(Error::NeedMore | Error::Eof) => return Ok(()),
                Err(e) => return Err(decode_err(e)),
            }
        }
    }
}

impl FrameDecoder for SoftDecoder {
    fn send(&mut self, packet: Coded<'_>) -> Result<(), VideoError> {
        let pts = packet
            .pts
            .unwrap_or_else(|| self.last.map_or(Duration::ZERO, |t| t + self.frame_time));
        if !self.stamped {
            self.times.push(Reverse(pts));
        }
        let us = i64::try_from(pts.as_micros()).unwrap_or(i64::MAX);
        let p = Packet::new(0, MICROS, packet.data.to_vec()).with_pts(us);
        // A packet that won't decode is skipped, as players do.
        let _ = self.decoder.send_packet(&p);
        self.drain()
    }

    fn receive(&mut self) -> Vec<Decoded> {
        std::mem::take(&mut self.out)
    }

    fn flush(&mut self) -> Result<(), VideoError> {
        self.decoder.flush().map_err(decode_err)?;
        self.drain()
    }

    fn reset(&mut self) -> Result<(), VideoError> {
        self.times.clear();
        self.last = None;
        self.out.clear();
        self.decoder.reset().map_err(decode_err)
    }

    fn reorder_depth(&self) -> usize {
        0
    }

    fn name(&self) -> &'static str {
        "software"
    }
}

/// What a decoder says its frames are.
#[derive(Clone, Copy, Debug)]
struct Shape {
    /// The visible size, where stated.
    size: Option<(usize, usize)>,
    format: Option<PixelFormat>,
    /// H.273 matrix coefficients, and full range or not.
    matrix: u8,
    full: bool,
}

impl Shape {
    /// From a decoder's description (`None`: it gives none), the
    /// container's color signal filling in what it leaves open.
    fn of(p: Option<&CodecParameters>, container: ColorSignal) -> Shape {
        let size = match p.map(|p| (p.width, p.height)) {
            Some((Some(w), Some(h))) if w > 0 && h > 0 => Some((w as usize, h as usize)),
            _ => None,
        };
        let format = p.and_then(|p| p.pixel_format);
        let signal = p.map_or(container, |p| p.color_signal.or(container));
        let full = signal.range == ColorRange::Full
            || matches!(
                format,
                Some(PixelFormat::YuvJ420P | PixelFormat::YuvJ422P | PixelFormat::YuvJ444P)
            );
        Shape {
            size,
            format,
            matrix: signal.matrix.code_point(),
            full,
        }
    }
}

/// How samples become RGB: H.273's matrix coefficients and range, in
/// 16.16 fixed point for 8-bit samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Matrix {
    /// Luma's offset and scale.
    y0: i32,
    ys: i32,
    /// Chroma's weights in R (from Cr), G (from Cb and Cr) and B (from Cb).
    rv: i32,
    gu: i32,
    gv: i32,
    bu: i32,
    /// G, B and R coded as they are (H.273 matrix 0).
    identity: bool,
}

impl Matrix {
    /// For H.273 matrix coefficients `code` (unspecified and unknown ones:
    /// BT.601 up to 576 lines, BT.709 above, as video nearly always is),
    /// full or limited range.
    pub(super) fn of(code: u8, full: bool, height: Option<usize>) -> Matrix {
        let (kr, kb) = match code {
            1 => (0.2126, 0.0722),
            4 => (0.30, 0.11),
            5 | 6 => (0.299, 0.114),
            7 => (0.212, 0.087),
            9 | 10 => (0.2627, 0.0593),
            _ if height.is_some_and(|h| h > 576) => (0.2126, 0.0722),
            _ => (0.299, 0.114),
        };
        let kg = 1.0 - kr - kb;
        let (y0, ys, cs) = if full {
            (0, 1.0, 1.0)
        } else {
            (16, 255.0 / 219.0, 255.0 / 224.0)
        };
        let fixed = |v: f64| (v * 65536.0).round() as i32;
        Matrix {
            y0,
            ys: fixed(ys),
            rv: fixed(2.0 * (1.0 - kr) * cs),
            gu: fixed(-2.0 * kb * (1.0 - kb) / kg * cs),
            gv: fixed(-2.0 * kr * (1.0 - kr) / kg * cs),
            bu: fixed(2.0 * (1.0 - kb) * cs),
            identity: code == 0,
        }
    }

    #[inline(always)]
    fn rgb(&self, y: i32, u: i32, v: i32) -> [u8; 3] {
        if self.identity {
            return [v as u8, y as u8, u as u8];
        }
        let l = self.ys * (y - self.y0) + 32768;
        let (u, v) = (u - 128, v - 128);
        let c = |x: i32| (x >> 16).clamp(0, 255) as u8;
        [
            c(l + self.rv * v),
            c(l + self.gu * u + self.gv * v),
            c(l + self.bu * u),
        ]
    }
}

/// The planar layouts converted here: bytes a sample, significant bits,
/// chroma subsampling (as shifts), and whether there's chroma at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Layout {
    bytes: usize,
    bits: u32,
    sub: (u32, u32),
    gray: bool,
}

impl Layout {
    fn of(format: PixelFormat) -> Option<Layout> {
        use PixelFormat::*;
        let (bits, sub, gray) = match format {
            Yuv420P | YuvJ420P => (8, (1, 1), false),
            Yuv422P | YuvJ422P => (8, (1, 0), false),
            Yuv444P | YuvJ444P => (8, (0, 0), false),
            Yuv420P10Le => (10, (1, 1), false),
            Yuv422P10Le => (10, (1, 0), false),
            Yuv444P10Le => (10, (0, 0), false),
            Yuv420P12Le => (12, (1, 1), false),
            Yuv422P12Le => (12, (1, 0), false),
            Yuv444P12Le => (12, (0, 0), false),
            Gray8 => (8, (0, 0), true),
            Gray10Le => (10, (0, 0), true),
            Gray12Le => (12, (0, 0), true),
            _ => return None,
        };
        Some(Layout {
            bytes: if bits > 8 { 2 } else { 1 },
            bits,
            sub,
            gray,
        })
    }
}

/// A decoded frame as an image of its RGBA pixels: by what the decoder
/// says it is where it says (any other layout through oxideav's
/// conversion), else as 8-bit planar Y'CbCr whose planes say their size.
fn to_image(v: &VideoFrame, shape: &Shape) -> Option<ExternalImage> {
    let planes = v.image_planes();
    let (layout, size) = match shape.format {
        Some(format) => match Layout::of(format) {
            Some(layout) => (layout, shape.size),
            None => {
                let (w, h) = shape.size?;
                let size = PhysicalSize::new(w as u32, h as u32);
                let pixels = Pixmap::from_video_frame(v, size, format).ok()?;
                return Some(ExternalImage::from_pixels(Arc::new(pixels)));
            }
        },
        None => (
            Layout {
                bytes: 1,
                bits: 8,
                sub: guess_subsampling(planes)?,
                gray: planes.len() < 3,
            },
            None,
        ),
    };
    let (w, h) = match size {
        Some(s) => s,
        None => {
            let y = planes.first()?;
            (y.stride / layout.bytes, y.data.len().checked_div(y.stride)?)
        }
    };
    let color = Matrix::of(shape.matrix, shape.full, Some(h));
    let pixels = planar_to_rgba(planes, (w, h), layout, color)?;
    let pixmap = Pixmap::from_rgba8(PhysicalSize::new(w as u32, h as u32), pixels);
    Some(ExternalImage::from_pixels(Arc::new(pixmap)))
}

/// An undescribed frame's chroma subsampling, from its planes' sizes.
fn guess_subsampling(planes: &[VideoPlane]) -> Option<(u32, u32)> {
    let [y, cb, ..] = planes else {
        return Some((0, 0));
    };
    let (w, h) = (y.stride, y.data.len().checked_div(y.stride)?);
    let (cw, ch) = (cb.stride, cb.data.len().checked_div(cb.stride)?);
    if cw == 0 || ch == 0 {
        return None;
    }
    Some((u32::from(cw < w), u32::from(ch < h)))
}

/// Convert `w`×`h` pixels of `planes` (Y', Cb, Cr; or Y' alone) to RGBA.
/// `None` if a plane is smaller than the size says.
fn planar_to_rgba(
    planes: &[VideoPlane],
    (w, h): (usize, usize),
    layout: Layout,
    color: Matrix,
) -> Option<Vec<u8>> {
    if w == 0 || h == 0 {
        return None;
    }
    let y = planes.first()?;
    let (cb, cr) = if layout.gray {
        (None, None)
    } else {
        (Some(planes.get(1)?), Some(planes.get(2)?))
    };
    let (sx, sy) = layout.sub;
    let (cw, ch) = ((w + (1 << sx) - 1) >> sx, (h + (1 << sy) - 1) >> sy);
    // The rows a plane has, at least the ones the picture needs.
    let rows = |p: &VideoPlane, width: usize, need: usize| -> Option<usize> {
        let row = width * layout.bytes;
        let n = p.data.len().checked_div(p.stride)?;
        // (A last row may stop where its samples do.)
        let n = if p.data.len() >= n * p.stride + row {
            n + 1
        } else {
            n
        };
        (p.stride >= row && n > 0).then(|| n.min(need))
    };
    let y_rows = rows(y, w, h)?;
    let c_rows = match cb.zip(cr) {
        Some((cb, cr)) => {
            // An odd last column or row may be missing from chroma
            // (cropped to the even size): the one before stands in.
            let cw_have = (cb.stride.min(cr.stride) / layout.bytes).min(cw);
            if cw_have == 0 {
                return None;
            }
            Some((rows(cb, cw_have, ch)?.min(rows(cr, cw_have, ch)?), cw_have))
        }
        None => None,
    };
    if y_rows < h {
        return None;
    }
    let shift = layout.bits - 8;
    let sample = |row: &[u8], i: usize| -> i32 {
        if layout.bytes == 1 {
            i32::from(row[i])
        } else {
            let s = u32::from(u16::from_le_bytes([row[2 * i], row[2 * i + 1]]));
            ((s + ((1 << shift) >> 1)) >> shift).min(255) as i32
        }
    };
    let mut out = vec![0u8; w * h * 4];
    for (r, line) in out.chunks_exact_mut(w * 4).enumerate() {
        let yr = &y.data[r * y.stride..r * y.stride + w * layout.bytes];
        match (cb, cr, c_rows) {
            (Some(cb), Some(cr), Some((c_rows, c_have))) => {
                let c = (r >> sy).min(c_rows - 1);
                let br = &cb.data[c * cb.stride..c * cb.stride + c_have * layout.bytes];
                let rr = &cr.data[c * cr.stride..c * cr.stride + c_have * layout.bytes];
                for (x, px) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let i = (x >> sx).min(c_have - 1);
                    let [r, g, b] = color.rgb(sample(yr, x), sample(br, i), sample(rr, i));
                    *px = [r, g, b, 255];
                }
            }
            _ => {
                for (x, px) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let [r, g, b] = color.rgb(sample(yr, x), 128, 128);
                    *px = [r, g, b, 255];
                }
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plane(stride: usize, data: Vec<u8>) -> VideoPlane {
        VideoPlane { stride, data }
    }

    /// Limited range BT.709 grey, white and black, and BT.601's red, at
    /// 8 and 10 bits, 4:2:0 with an odd size and padded rows.
    #[test]
    fn planar_frames_convert_by_their_matrix_range_and_depth() {
        let bt709 = Matrix::of(1, false, None);
        let bt601 = Matrix::of(6, false, None);
        // 3×3 at 4:2:0: chroma 2×2, rows padded to 4 and 3 bytes.
        let y = plane(4, vec![16, 126, 235, 0, 16, 126, 235, 0, 16, 126, 235, 0]);
        let cb = plane(3, vec![128, 128, 0, 128, 128, 0]);
        let cr = plane(3, vec![128, 128, 0, 128, 128, 0]);
        let layout = Layout::of(PixelFormat::Yuv420P).unwrap();
        let px = planar_to_rgba(&[y, cb, cr], (3, 3), layout, bt709).unwrap();
        assert_eq!(
            &px[0..12],
            &[0, 0, 0, 255, 128, 128, 128, 255, 255, 255, 255, 255]
        );
        assert_eq!(&px[24..36], &px[0..12]);

        // BT.601 limited red (81, 90, 240), as 10-bit samples.
        let ten = |v: u16| (v << 2).to_le_bytes().to_vec();
        let layout = Layout::of(PixelFormat::Yuv444P10Le).unwrap();
        let px = planar_to_rgba(
            &[plane(2, ten(81)), plane(2, ten(90)), plane(2, ten(240))],
            (1, 1),
            layout,
            bt601,
        )
        .unwrap();
        assert!(px[0] >= 250 && px[1] <= 3 && px[2] <= 3, "{px:?}");

        // A plane shorter than the size: nothing, not a panic.
        let layout = Layout::of(PixelFormat::Gray8).unwrap();
        assert!(planar_to_rgba(&[plane(2, vec![0; 3])], (2, 2), layout, bt709).is_none());
        assert!(planar_to_rgba(&[plane(2, vec![16; 4])], (2, 2), layout, bt709).is_some());
    }

    /// The identity matrix keeps G, B, R; full range keeps luma as it is.
    #[test]
    fn identity_and_full_range() {
        let m = Matrix::of(0, true, None);
        assert_eq!(m.rgb(10, 20, 30), [30, 10, 20]);
        let full = Matrix::of(1, true, None);
        assert_eq!(full.rgb(200, 128, 128), [200, 200, 200]);
        // Unspecified: BT.601 at standard definition, BT.709 above.
        assert_eq!(Matrix::of(2, false, Some(480)), Matrix::of(6, false, None));
        assert_eq!(Matrix::of(2, false, Some(1080)), Matrix::of(1, false, None));
    }
}
