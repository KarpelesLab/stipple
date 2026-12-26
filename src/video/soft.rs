//! Software decoding through oxideav's codec registry, pure Rust: MPEG-1/2
//! (`oxideav-mpeg12video`, always), and H.264 (`oxideav-h264`), HEVC
//! (`oxideav-h265`), AV1 (`oxideav-av1`) and VP9 (`oxideav-vp9`) with the
//! features of those names. Their frames come out in presentation order as
//! planar Y'CbCr (8 to 12 bits, 4:2:0, 4:2:2 or 4:4:4). Those the renderers
//! take as they are (8- and 10-bit 4:2:0 in BT.601, BT.709 or BT.2020) are
//! handed over as YUV pictures, their planes moved out of the frame, with
//! the stream's transfer and primaries (a PQ or HLG one tone mapped as it's
//! drawn), and converted as they're drawn (by the GPU renderers in their
//! shaders); the others are converted here to RGBA and handed over as
//! pixels.
//!
//! H.264, HEVC, AV1 and VP9 frames carry their packet's time and are described
//! by the decoder (`Decoder::output_params`: the visible size, the layout,
//! the color signal); MPEG-1/2's count frames and describe nothing, so each
//! takes the smallest time of those fed and its planes say its layout.
//!
//! An HDR or wide-gamut frame converted here (4:2:2, 4:4:4, 12 bits) is
//! converted as the renderers convert a YUV picture: at its full depth, a
//! PQ or HLG one tone mapped (from the peak luminance its stream says, as
//! far as it's known when the frame comes out) and BT.2020's primaries
//! mapped to BT.709's, so it looks as the 4:2:0 frames handed over do.

use super::VideoError;
use super::nv12;
use super::player::{Coded, Decoded, FrameDecoder, context, decode_err};
use crate::geometry::PhysicalSize;
use crate::platform::external::{Mapper, YuvColor};
use crate::render::external::{YuvColorSpace, YuvPrimaries, YuvTransfer};
use crate::render::{ExternalImage, Pixmap, YuvFormat};
use oxideav_core::{
    CodecParameters, ColorRange, ColorSignal, Decoder, Error, ExecutionContext, Frame, Packet,
    PixelFormat, TimeBase, VideoFrame, VideoPlane,
};
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

/// The codecs decoded here in this build.
pub(super) fn decodes(codec: &str) -> bool {
    matches!(codec, "mpeg1video" | "mpeg2video")
        || (cfg!(feature = "h264") && codec == "h264")
        || (cfg!(feature = "hevc") && matches!(codec, "hevc" | "h265"))
        || (cfg!(feature = "av1") && codec == "av1")
        || (cfg!(feature = "vp9") && codec == "vp9")
}

/// The feature that brings `codec`'s software decoder.
pub(super) fn feature_for(codec: &str) -> Option<&'static str> {
    match codec {
        "h264" => Some("h264"),
        "hevc" | "h265" => Some("hevc"),
        "av1" => Some("av1"),
        "vp9" => Some("vp9"),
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
    /// The peak luminance the stream says, in cd/m² (0: not said yet),
    /// shared with whoever reads it from the stream ([`sharing_peak`]).
    ///
    /// [`sharing_peak`]: Self::sharing_peak
    peak: Arc<AtomicU16>,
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
            peak: Arc::default(),
            out: Vec::new(),
        })
    }

    /// Take the stream's peak luminance from `peak` (cd/m², 0 while not
    /// said), which whoever reads the stream's light levels sets: the
    /// frames converted here are tone mapped from it, the YUV pictures
    /// handed over say it.
    pub(super) fn sharing_peak(mut self, peak: Arc<AtomicU16>) -> Self {
        self.peak = peak;
        self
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
                    let peak = self.peak.load(Ordering::Relaxed);
                    if let Some(image) = to_image(v, &shape, peak) {
                        self.out.push(Decoded { time, image });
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
    /// H.273 transfer characteristics and colour primaries.
    transfer: u8,
    primaries: u8,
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
            transfer: signal.transfer.code_point(),
            primaries: signal.primaries.code_point(),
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

/// The color space the renderers convert H.273 matrix coefficients `code`
/// (full range or not) in, as [`Matrix::of`] takes them: BT.709, BT.601,
/// BT.2020, and unspecified and unknown ones by `height`. `None` for those
/// only [`Matrix`] has: FCC, SMPTE 240M, and G, B, R coded as they are.
pub(super) fn color_space(code: u8, full: bool, height: usize) -> Option<YuvColorSpace> {
    use YuvColorSpace::*;
    let (limited, full_range) = match code {
        0 | 4 | 7 => return None,
        1 => (Bt709Limited, Bt709Full),
        5 | 6 => (Bt601Limited, Bt601Full),
        9 | 10 => (Bt2020Limited, Bt2020Full),
        _ if height > 576 => (Bt709Limited, Bt709Full),
        _ => (Bt601Limited, Bt601Full),
    };
    Some(if full { full_range } else { limited })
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

/// A decoded frame as an image: its planes as a YUV picture where the
/// renderers take its layout and matrix ([`to_yuv`]), else its RGBA pixels,
/// converted by what the decoder says it is where it says (any other layout
/// through oxideav's conversion), else as 8-bit planar Y'CbCr whose planes
/// say their size. `peak`: the stream's peak luminance (cd/m², 0 where not
/// said).
fn to_image(mut v: VideoFrame, shape: &Shape, peak: u16) -> Option<Arc<ExternalImage>> {
    if let Some(image) = to_yuv(&mut v, shape, peak) {
        return Some(image);
    }
    to_pixels(&v, shape, peak).map(Arc::new)
}

/// The frame's planes as a YUV picture the renderers convert, moved out of
/// it (not copied): 8- and 10-bit 4:2:0, planar or NV12 (what
/// [`YuvFormat::from_pixel_format`] takes; an undescribed frame's planes
/// saying they're 8-bit 4:2:0), in a matrix [`color_space`] has, with the
/// stream's transfer, primaries and peak luminance. `None`, the frame as it
/// was, for any other layout or matrix, or planes that don't hold the
/// picture.
fn to_yuv(v: &mut VideoFrame, shape: &Shape, peak: u16) -> Option<Arc<ExternalImage>> {
    let planes = v.image_planes();
    let format = match shape.format {
        Some(format) => YuvFormat::from_pixel_format(format)?,
        None if planes.len() >= 3 && guess_subsampling(planes)? == (1, 1) => YuvFormat::I420,
        None => return None,
    };
    let (w, h) = match shape.size {
        Some(s) => s,
        None => {
            let y = planes.first()?;
            let w = y.stride / format.bytes_per_sample();
            (w, y.data.len().checked_div(y.stride)?)
        }
    };
    let space = color_space(shape.matrix, shape.full, h)?;
    let (transfer, primaries) = nv12::transfer_and_primaries(shape.transfer, shape.primaries);
    let color = YuvColor {
        space,
        transfer,
        primaries,
        peak,
    };
    let size = PhysicalSize::new(u32::try_from(w).ok()?, u32::try_from(h).ok()?);
    let lent: Vec<(&[u8], usize)> = planes
        .iter()
        .map(|p| (p.data.as_slice(), p.stride))
        .collect();
    if !nv12::fits(format, size, &lent) {
        return None;
    }
    let taken = v
        .planes
        .drain(..format.planes())
        .map(|p| (p.data, p.stride))
        .collect();
    nv12::from_planes(format, size, taken, color)
}

/// A decoded frame as an image of its RGBA pixels (see [`to_image`]): an
/// HDR or wide-gamut one in a matrix [`color_space`] has converted at its
/// full depth and tone mapped, any other by its [`Matrix`] at 8 bits.
fn to_pixels(v: &VideoFrame, shape: &Shape, peak: u16) -> Option<ExternalImage> {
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
    let (transfer, primaries) = nv12::transfer_and_primaries(shape.transfer, shape.primaries);
    let plain = transfer == YuvTransfer::Sdr && primaries == YuvPrimaries::Bt709;
    let pixels = match color_space(shape.matrix, shape.full, h) {
        Some(space) if !plain => {
            let color = YuvColor {
                space,
                transfer,
                primaries,
                peak,
            };
            let mapper = color.mapper(per_code(layout.bits));
            planar_to_rgba_mapped(planes, (w, h), layout, &mapper)?
        }
        _ => {
            let color = Matrix::of(shape.matrix, shape.full, Some(h));
            planar_to_rgba(planes, (w, h), layout, color)?
        }
    };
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

/// Convert `w`×`h` pixels of `planes` (Y', Cb, Cr; or Y' alone) to RGBA
/// by `color`, their samples narrowed to 8 bits (rounded). `None` if a
/// plane is smaller than the size says.
fn planar_to_rgba(
    planes: &[VideoPlane],
    size: (usize, usize),
    layout: Layout,
    color: Matrix,
) -> Option<Vec<u8>> {
    let shift = layout.bits - 8;
    let narrow = |s: u16| ((u32::from(s) + ((1 << shift) >> 1)) >> shift).min(255) as i32;
    each_sample(planes, size, layout, |y, cb, cr| {
        color.rgb(narrow(y), narrow(cb), narrow(cr))
    })
}

/// Convert `w`×`h` pixels of `planes` (Y', Cb, Cr; or Y' alone) of an HDR
/// or wide-gamut picture to RGBA at their full depth, through `mapper`
/// (made for codes of `layout`'s depth), as the renderers convert a YUV
/// picture's: tone mapped, mapped to BT.709's primaries.
fn planar_to_rgba_mapped(
    planes: &[VideoPlane],
    size: (usize, usize),
    layout: Layout,
    mapper: &Mapper,
) -> Option<Vec<u8>> {
    each_sample(planes, size, layout, |y, cb, cr| {
        mapper.rgb(f32::from(y), f32::from(cb), f32::from(cr))
    })
}

/// What the matrix's weights are scaled by for samples of `bits` bits:
/// their codes over 255 times 2^(bits − 8) (the 8-bit levels' scale).
fn per_code(bits: u32) -> f32 {
    1.0 / (255u32 << (bits - 8)) as f32
}

/// `w`×`h` pixels of `planes` as RGBA, each pixel's Y', Cb and Cr codes
/// (at `layout`'s depth; neutral chroma for a gray picture) through `rgb`.
/// `None` if a plane is smaller than the size says.
fn each_sample(
    planes: &[VideoPlane],
    (w, h): (usize, usize),
    layout: Layout,
    rgb: impl Fn(u16, u16, u16) -> [u8; 3],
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
    let sample = |row: &[u8], i: usize| -> u16 {
        if layout.bytes == 1 {
            u16::from(row[i])
        } else {
            u16::from_le_bytes([row[2 * i], row[2 * i + 1]])
        }
    };
    let neutral = 128u16 << (layout.bits - 8);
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
                    let [r, g, b] = rgb(sample(yr, x), sample(br, i), sample(rr, i));
                    *px = [r, g, b, 255];
                }
            }
            _ => {
                for (x, px) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let [r, g, b] = rgb(sample(yr, x), neutral, neutral);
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

    /// A described frame: `format`, `w`×`h`, H.273 matrix `matrix`.
    fn shape(format: PixelFormat, (w, h): (usize, usize), matrix: u8, full: bool) -> Shape {
        Shape {
            size: Some((w, h)),
            format: Some(format),
            matrix,
            full,
            transfer: 2,
            primaries: 2,
        }
    }

    fn frame(planes: Vec<VideoPlane>) -> VideoFrame {
        VideoFrame { pts: None, planes }
    }

    /// The renderers convert in the matrix the CPU did: each color space
    /// given for a matrix and range draws (on the software renderer) as
    /// [`Matrix`] converted, within a step of rounding; the matrices only
    /// [`Matrix`] has are left to it.
    #[test]
    fn the_color_spaces_convert_as_the_matrices_did() {
        let samples = [
            (16u8, 128u8, 128u8),
            (235, 128, 128),
            (81, 90, 240),
            (63, 102, 240),
            (145, 54, 34),
            (200, 30, 90),
            (0, 255, 0),
        ];
        for code in [1u8, 2, 3, 5, 6, 8, 9, 10, 14] {
            for full in [false, true] {
                for h in [480usize, 1080] {
                    let color = color_space(code, full, h).expect("a color space");
                    let m = Matrix::of(code, full, Some(h));
                    for (y, cb, cr) in samples {
                        let one = crate::render::YuvImage::from_planes(
                            YuvFormat::I420,
                            PhysicalSize::new(1, 1),
                            vec![(vec![y], 1), (vec![cb], 1), (vec![cr], 1)],
                        )
                        .unwrap()
                        .color_space(color);
                        let got = one.to_pixmap().pixel(0, 0).unwrap();
                        let want = m.rgb(i32::from(y), i32::from(cb), i32::from(cr));
                        for c in 0..3 {
                            assert!(
                                got[c].abs_diff(want[c]) <= 1,
                                "matrix {code} full {full} at {h} lines, {y} {cb} {cr}: \
                                 {got:?} vs {want:?}"
                            );
                        }
                    }
                }
            }
        }
        assert_eq!(
            color_space(1, false, 480),
            Some(YuvColorSpace::Bt709Limited)
        );
        assert_eq!(color_space(6, true, 1080), Some(YuvColorSpace::Bt601Full));
        assert_eq!(
            color_space(9, false, 2160),
            Some(YuvColorSpace::Bt2020Limited)
        );
        assert_eq!(
            color_space(2, false, 1080),
            Some(YuvColorSpace::Bt709Limited)
        );
        for code in [0, 4, 7] {
            assert_eq!(color_space(code, false, 480), None, "matrix {code}");
        }
    }

    /// 8- and 10-bit 4:2:0 frames, planar or NV12, described or not, are
    /// handed over as their planes, moved out of the frame (the bytes the
    /// decoder wrote are the picture's), in the stream's matrix and range.
    #[test]
    fn four_two_zero_frames_are_handed_over_as_their_planes() {
        // 4×2: chroma 2×1.
        let y = vec![235u8, 235, 16, 16, 235, 235, 16, 16];
        let (cb, cr) = (vec![128u8, 128], vec![128u8, 128]);
        let at = [y.as_ptr(), cb.as_ptr(), cr.as_ptr()];
        let v = frame(vec![plane(4, y), plane(2, cb), plane(2, cr)]);
        let image = to_image(v, &shape(PixelFormat::Yuv420P, (4, 2), 1, false), 0).unwrap();
        let yuv = image.yuv_image().expect("a YUV picture");
        assert_eq!(yuv.format(), YuvFormat::I420);
        assert_eq!(yuv.size(), PhysicalSize::new(4, 2));
        assert_eq!(yuv.yuv_color_space(), YuvColorSpace::Bt709Limited);
        let read = yuv.read();
        let now = [0, 1, 2].map(|i| read.packed8(i).as_ptr());
        assert_eq!(now, at, "the decoder's planes, not copies");
        drop(read);
        let px = image.pixmap().unwrap();
        assert_eq!(px.pixel(0, 0), Some([255, 255, 255, 255]));
        assert_eq!(px.pixel(3, 1), Some([0, 0, 0, 255]));

        // JPEG's full range; luma rows padded to 3 bytes, kept so.
        let v = frame(vec![
            plane(3, vec![0, 0, 9, 0, 0]),
            plane(1, vec![128]),
            plane(1, vec![128]),
        ]);
        // (`Shape::of` takes a J format as full range, whatever it says.)
        let image = to_image(v, &shape(PixelFormat::YuvJ420P, (2, 2), 2, true), 0).unwrap();
        let yuv = image.yuv_image().unwrap();
        assert_eq!(yuv.yuv_color_space(), YuvColorSpace::Bt601Full);
        assert_eq!(yuv.stride(0), 3, "the decoder's stride");
        assert_eq!(&yuv.read().packed8(0)[..], &[0; 4]);

        // 10 bits, BT.2020: white.
        let ten = |v: u16, n: usize| v.to_le_bytes().repeat(n);
        let v = frame(vec![
            plane(4, ten(940, 4)),
            plane(2, ten(512, 1)),
            plane(2, ten(512, 1)),
        ]);
        let image = to_image(v, &shape(PixelFormat::Yuv420P10Le, (2, 2), 9, false), 0).unwrap();
        let yuv = image.yuv_image().unwrap();
        assert_eq!(yuv.format(), YuvFormat::I010);
        assert_eq!(yuv.yuv_color_space(), YuvColorSpace::Bt2020Limited);
        assert_eq!(
            image.pixmap().unwrap().pixel(1, 1),
            Some([255, 255, 255, 255])
        );

        // NV12.
        let (y, uv) = (vec![16u8; 4], vec![128u8, 128]);
        let at = (y.as_ptr(), uv.as_ptr());
        let v = frame(vec![plane(2, y), plane(2, uv)]);
        let image = to_image(v, &shape(PixelFormat::Nv12, (2, 2), 6, false), 0).unwrap();
        let yuv = image.yuv_image().unwrap();
        assert_eq!(yuv.format(), YuvFormat::Nv12);
        let read = yuv.read();
        assert_eq!((read.packed8(0).as_ptr(), read.packed8(1).as_ptr()), at);
        drop(read);

        // Undescribed (MPEG-1/2): 8-bit 4:2:0 by its planes, its matrix
        // by its height.
        let v = frame(vec![
            plane(4, vec![126; 8]),
            plane(2, vec![128; 2]),
            plane(2, vec![128; 2]),
        ]);
        let image = to_image(v, &Shape::of(None, ColorSignal::default()), 0).unwrap();
        let yuv = image.yuv_image().unwrap();
        assert_eq!(yuv.format(), YuvFormat::I420);
        assert_eq!(yuv.size(), PhysicalSize::new(4, 2));
        assert_eq!(yuv.yuv_color_space(), YuvColorSpace::Bt601Limited);
    }

    /// A stream's transfer and primaries ride on its pictures: PQ and HLG
    /// (an HDR stream's primaries, unsaid, taken as BT.2020's), a wide
    /// gamut SDR stream's BT.2020, and an SDR one's BT.709 as before; from
    /// the decoder's description, the container's signal filling in what it
    /// leaves open.
    #[test]
    fn hdr_streams_say_their_transfer_and_primaries() {
        use crate::render::external::{YuvPrimaries, YuvTransfer};
        use oxideav_core::CodecId;
        let ten = |v: u16, n: usize| v.to_le_bytes().repeat(n);
        let frame10 = || {
            frame(vec![
                plane(4, ten(940, 4)),
                plane(2, ten(512, 1)),
                plane(2, ten(512, 1)),
            ])
        };
        for (transfer, primaries, want) in [
            (16u8, 9u8, (YuvTransfer::Pq, YuvPrimaries::Bt2020)),
            (18, 2, (YuvTransfer::Hlg, YuvPrimaries::Bt2020)),
            (16, 1, (YuvTransfer::Pq, YuvPrimaries::Bt709)),
            (14, 9, (YuvTransfer::Sdr, YuvPrimaries::Bt2020)),
            (1, 1, (YuvTransfer::Sdr, YuvPrimaries::Bt709)),
            (2, 2, (YuvTransfer::Sdr, YuvPrimaries::Bt709)),
        ] {
            let mut s = shape(PixelFormat::Yuv420P10Le, (2, 2), 9, false);
            (s.transfer, s.primaries) = (transfer, primaries);
            let image = to_image(frame10(), &s, 0).unwrap();
            let yuv = image.yuv_image().unwrap();
            let got = (yuv.yuv_transfer(), yuv.yuv_primaries());
            assert_eq!(got, want, "transfer {transfer}, primaries {primaries}");
            assert_eq!(
                image.yuv_transfer(),
                want.0,
                "the frame's image says so too"
            );
        }
        // The decoder says PQ; the container, BT.2020's primaries.
        let mut p = CodecParameters::video(CodecId::new("hevc"));
        p.width = Some(2);
        p.height = Some(2);
        p.pixel_format = Some(PixelFormat::Yuv420P10Le);
        p.color_signal = ColorSignal::from_code_points(2, 16, 9, false);
        let s = Shape::of(Some(&p), ColorSignal::from_code_points(9, 2, 2, false));
        let yuv = to_image(frame10(), &s, 0)
            .unwrap()
            .yuv_image()
            .unwrap()
            .clone();
        assert_eq!(yuv.yuv_transfer(), YuvTransfer::Pq);
        assert_eq!(yuv.yuv_primaries(), YuvPrimaries::Bt2020);
        assert_eq!(yuv.yuv_color_space(), YuvColorSpace::Bt2020Limited);
        // PQ's 940 is 10000 cd/m2: tone mapped, white.
        assert_eq!(yuv.to_pixmap().pixel(1, 1), Some([255, 255, 255, 255]));
    }

    /// HDR and wide-gamut frames converted here (4:4:4, 4:2:2, 12 bits)
    /// look as the 4:2:0 ones handed over do: a flat picture of each, in
    /// PQ, HLG or SDR BT.2020, comes to the pixels the software renderer
    /// draws the same picture's 10-bit 4:2:0 planes as (12-bit codes four
    /// times the 10-bit ones, within a step of rounding); a PQ one tone
    /// mapped from the peak the stream says, an HLG one from its display's.
    #[test]
    fn hdr_frames_converted_here_look_as_the_four_two_zero_ones() {
        let at = |v: u16, n: usize| v.to_le_bytes().repeat(n);
        // A bright orange, PQ's highlights (over the knee), and a dim gray.
        for (y, cb, cr) in [(700u16, 420u16, 640u16), (600, 512, 512), (300, 500, 530)] {
            for (transfer, primaries) in [(16u8, 9u8), (18, 9), (14, 9), (16, 1)] {
                for peak in [0u16, 400, 4000] {
                    let mut s = shape(PixelFormat::Yuv420P10Le, (4, 2), 9, false);
                    (s.transfer, s.primaries) = (transfer, primaries);
                    let four_two_zero = to_image(
                        frame(vec![
                            plane(8, at(y, 8)),
                            plane(4, at(cb, 2)),
                            plane(4, at(cr, 2)),
                        ]),
                        &s,
                        peak,
                    )
                    .unwrap();
                    let yuv = four_two_zero.yuv_image().expect("4:2:0: handed over");
                    let want = yuv.to_pixmap();
                    for (format, sub, shift) in [
                        (PixelFormat::Yuv444P10Le, 1, 0),
                        (PixelFormat::Yuv422P10Le, 2, 0),
                        (PixelFormat::Yuv444P12Le, 1, 2),
                        (PixelFormat::Yuv420P12Le, 2, 2),
                    ] {
                        s.format = Some(format);
                        let cw = 4 / sub;
                        let ch = if format == PixelFormat::Yuv420P12Le {
                            1
                        } else {
                            2
                        };
                        let image = to_image(
                            frame(vec![
                                plane(8, at(y << shift, 8)),
                                plane(cw * 2, at(cb << shift, cw * ch)),
                                plane(cw * 2, at(cr << shift, cw * ch)),
                            ]),
                            &s,
                            peak,
                        )
                        .unwrap();
                        assert!(image.yuv_image().is_none(), "{format:?}: converted here");
                        let got = image.pixmap().unwrap();
                        let far = got
                            .as_bytes()
                            .iter()
                            .zip(want.as_bytes())
                            .map(|(a, b)| a.abs_diff(*b))
                            .max();
                        let within = if shift == 0 { 0 } else { 1 };
                        assert!(
                            far <= Some(within),
                            "{format:?} ({y}, {cb}, {cr}) transfer {transfer} primaries \
                             {primaries} peak {peak}: {:?} vs {:?}",
                            got.pixel(0, 0),
                            want.pixel(0, 0)
                        );
                    }
                }
            }
        }
        // The peak moves a PQ frame's highlights, here as there: PQ's 650
        // (about 466 cd/m²) is white from a 400 cd/m² peak, under it from
        // the nominal 1000 (252, BT.2390 gives), further under from 4000
        // (236). (700, about 790 cd/m², is 254.9 from 1000: white too.)
        let mut s = shape(PixelFormat::Yuv444P10Le, (1, 1), 9, false);
        (s.transfer, s.primaries) = (16, 9);
        let one = |peak| {
            let image = to_image(
                frame(vec![
                    plane(2, at(650, 1)),
                    plane(2, at(512, 1)),
                    plane(2, at(512, 1)),
                ]),
                &s,
                peak,
            )
            .unwrap();
            image.pixmap().unwrap().pixel(0, 0).unwrap()[1]
        };
        assert_eq!(one(400), 255);
        assert!(
            one(4000) < one(0) && one(0) < 255,
            "{} {}",
            one(4000),
            one(0)
        );
    }

    /// 4:2:2, 4:4:4, 12 bits, gray, the matrices the renderers don't have
    /// and planes that don't hold a whole 4:2:0 picture are converted here
    /// to RGBA, as before.
    #[test]
    fn other_layouts_and_matrices_are_converted_here() {
        let gray = |n: usize| vec![126u8; n];
        let cases: Vec<(Shape, Vec<VideoPlane>)> = vec![
            (
                shape(PixelFormat::Yuv422P, (2, 2), 1, false),
                vec![plane(2, gray(4)), plane(1, gray(2)), plane(1, gray(2))],
            ),
            (
                shape(PixelFormat::Yuv444P, (2, 2), 1, false),
                vec![plane(2, gray(4)), plane(2, gray(4)), plane(2, gray(4))],
            ),
            (
                shape(PixelFormat::Yuv420P12Le, (2, 2), 1, false),
                vec![plane(4, gray(8)), plane(2, gray(2)), plane(2, gray(2))],
            ),
            (
                shape(PixelFormat::Gray8, (2, 2), 1, false),
                vec![plane(2, gray(4))],
            ),
            // FCC's matrix, SMPTE 240M's, G, B, R.
            (
                shape(PixelFormat::Yuv420P, (2, 2), 4, false),
                vec![plane(2, gray(4)), plane(1, gray(1)), plane(1, gray(1))],
            ),
            (
                shape(PixelFormat::Yuv420P, (2, 2), 7, false),
                vec![plane(2, gray(4)), plane(1, gray(1)), plane(1, gray(1))],
            ),
            (
                shape(PixelFormat::Yuv420P, (2, 2), 0, false),
                vec![plane(2, gray(4)), plane(1, gray(1)), plane(1, gray(1))],
            ),
            // 3×3 with its chroma cropped to the even size (1×1, not 2×2):
            // the column and row before stand in.
            (
                shape(PixelFormat::Yuv420P, (3, 3), 1, false),
                vec![plane(3, gray(9)), plane(1, gray(1)), plane(1, gray(1))],
            ),
        ];
        for (i, (shape, planes)) in cases.into_iter().enumerate() {
            let image = to_image(frame(planes), &shape, 0).unwrap_or_else(|| panic!("case {i}"));
            assert!(image.yuv_image().is_none(), "case {i}: {shape:?}");
            assert!(image.pixmap().is_some(), "case {i}");
        }
    }

    fn on_cpu(image: &Arc<ExternalImage>) -> Pixmap {
        use crate::geometry::{Rect, ScaleFactor, Size};
        use crate::render::{Color, Scene, SoftwareRenderer};
        let size = image.size();
        let (w, h) = (size.width as f64, size.height as f64);
        let mut scene = Scene::new(Size::new(w, h));
        scene.draw_external(Rect::from_xywh(0.0, 0.0, w, h), image);
        SoftwareRenderer::new()
            .background(Color::BLACK)
            .render(scene, ScaleFactor::IDENTITY)
    }

    /// A 10-bit HDR10 clip (HEVC Main 10, PQ, BT.2020, tagged in its VUI
    /// and its `colr`) decoded here: every frame an I010 picture in
    /// BT.2020's limited range, PQ and BT.2020's primaries, which the
    /// software renderer draws tone mapped: 100 cd/m², just over the tone
    /// curve's knee, about as the sRGB of its light over SDR white (203
    /// cd/m²), 203 cd/m² through the curve (78% of white), 1000 cd/m²
    /// white.
    ///
    /// Made with ffmpeg 9 and x265 from `gray.yuv`, three 64×48 frames of
    /// 10-bit limited-range grays 509, 573 and 723 (PQ's 100, 203 and 1000
    /// cd/m²) in stripes 24, 24 and 16 wide, chroma neutral:
    ///
    /// ```text
    /// ffmpeg -color_primaries bt2020 -color_trc smpte2084 -colorspace bt2020nc \
    ///   -color_range tv -f rawvideo -pix_fmt yuv420p10le -s 64x48 -r 10 -i gray.yuv \
    ///   -c:v libx265 -profile:v main10 -pix_fmt yuv420p10le -x265-params \
    ///   qp=4:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc:range=limited \
    ///   -tag:v hvc1 -movflags +write_colr gray-pq-hevc10.mp4
    /// ```
    #[cfg(feature = "hevc")]
    #[test]
    fn a_ten_bit_pq_clip_arrives_as_hdr_and_is_tone_mapped() {
        use super::super::Source;
        use super::super::player::Stream;
        use crate::render::external::{YuvPrimaries, YuvTransfer};
        let clip: &[u8] = include_bytes!("testdata/gray-pq-hevc10.mp4");
        let mut s = Stream::open(Source::Bytes(clip.into()), false).unwrap();
        assert_eq!(s.decoder_name(), "software");
        let srgb = |l: f64| ((1.055 * l.powf(1.0 / 2.4) - 0.055) * 255.0).round() as u8;
        let stripes = [(12, srgb(100.0 / 203.0)), (36, srgb(0.7835)), (56, 255)];
        let mut frames = 0;
        while let Some(f) = s.next().unwrap() {
            let yuv = f
                .image
                .yuv_image()
                .unwrap_or_else(|| panic!("frame {frames} is {:?}, not YUV", f.image));
            assert_eq!(yuv.format(), YuvFormat::I010);
            assert_eq!(yuv.size(), PhysicalSize::new(64, 48));
            assert_eq!(yuv.yuv_color_space(), YuvColorSpace::Bt2020Limited);
            assert_eq!(yuv.yuv_transfer(), YuvTransfer::Pq);
            assert_eq!(yuv.yuv_primaries(), YuvPrimaries::Bt2020);
            let px = on_cpu(&f.image);
            for (x, want) in stripes {
                let p = px.pixel(x, 24).unwrap();
                for c in 0..3 {
                    assert!(
                        p[c].abs_diff(want) <= 3,
                        "frame {frames} at {x}: {p:?} vs {want}"
                    );
                }
            }
            frames += 1;
        }
        assert_eq!(frames, 3);
    }

    /// The committed clips decoded here: every frame a YUV picture (I420
    /// in BT.601's limited range: 160×120, nothing signaled), drawn by the
    /// software renderer as the RGBA this module converted its planes to
    /// before, within a step or two of rounding.
    #[test]
    fn the_committed_clips_arrive_as_yuv_and_look_as_before() {
        use super::super::Source;
        use super::super::player::Stream;
        #[allow(unused_mut)]
        let mut clips: Vec<(&str, &[u8])> =
            vec![("MPEG-2", include_bytes!("testdata/bars-mpeg2.mkv"))];
        #[cfg(feature = "h264")]
        clips.push(("H.264", include_bytes!("testdata/bars-h264.mp4")));
        #[cfg(feature = "hevc")]
        clips.push(("HEVC", include_bytes!("testdata/bars-hevc.mp4")));
        #[cfg(feature = "av1")]
        clips.push(("AV1", include_bytes!("testdata/bars-av1.mp4")));
        for (name, clip) in clips {
            let mut s = Stream::open(Source::Bytes(clip.into()), false).unwrap();
            assert_eq!(s.decoder_name(), "software", "{name}");
            let mut frames = 0;
            while let Some(f) = s.next().unwrap() {
                let yuv = f
                    .image
                    .yuv_image()
                    .unwrap_or_else(|| panic!("{name}: frame {frames} is {:?}, not YUV", f.image));
                assert_eq!(yuv.format(), YuvFormat::I420, "{name}");
                assert_eq!(yuv.yuv_color_space(), YuvColorSpace::Bt601Limited, "{name}");
                let size = yuv.size();
                assert_eq!(size, PhysicalSize::new(160, 120), "{name}");
                let (w, h) = (size.width as usize, size.height as usize);
                let read = yuv.read();
                let planes: Vec<VideoPlane> = (0..3)
                    .map(|i| {
                        let pw = YuvFormat::I420.plane_size(i, size).width as usize;
                        plane(pw, read.packed8(i).into_owned())
                    })
                    .collect();
                drop(read);
                let layout = Layout::of(PixelFormat::Yuv420P).unwrap();
                let before =
                    planar_to_rgba(&planes, (w, h), layout, Matrix::of(2, false, Some(h))).unwrap();
                let before = Arc::new(ExternalImage::from_pixels(Arc::new(Pixmap::from_rgba8(
                    size, before,
                ))));
                let (now, then) = (on_cpu(&f.image), on_cpu(&before));
                let far = now
                    .as_bytes()
                    .iter()
                    .zip(then.as_bytes())
                    .map(|(a, b)| a.abs_diff(*b))
                    .max();
                assert!(far <= Some(2), "{name}: frame {frames} is off by {far:?}");
                frames += 1;
            }
            assert_eq!(frames, 10, "{name}");
        }
    }
}
