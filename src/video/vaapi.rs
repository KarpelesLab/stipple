//! H.264, HEVC (Main, Main 10), AV1 (profile 0, 8 and 10 bits) and VP9
//! (profiles 0 and 2: 4:2:0, 8 and 10 bits) through VA-API (Linux), the
//! GPU's hardware decoder, by `oxideav-vaapi` (libva loaded at run time;
//! its front ends fill the picture, matrix and slice parameters from
//! `oxideav-bitstream`'s parsers). A VP9 frame at a size of its own
//! (reference scaling) is a picture the bridge doesn't decode: the stream
//! goes on in software from its last key frame, where the `vp9` feature
//! brings that decoder.
//!
//! Each picture is read back from its surface once (`vaGetImage`, NV12 or
//! P010) and handed over as those planes, in the color the container
//! signals (its matrix and range, and an HDR stream's transfer and
//! primaries: tone mapped as it's drawn), converted as they're drawn (by
//! the GPU renderers in their shaders). Exporting the surface
//! itself as a `dma-buf` (`vaExportSurfaceHandle`) would skip that copy,
//! but the bridge reuses a picture's surface as soon as the next one is
//! decoded unless the picture is a reference, while the player holds a few
//! frames ahead and the renderer the last ones; that needs surfaces the
//! player can keep.

use super::nal::{parse_avcc, parse_hvcc, split_units};
use super::player::{Coded, Decoded, FrameDecoder};
use super::records::{Vp9Layout, av1_config_obus, vp9_layout};
use super::{VideoError, nv12};
use crate::geometry::PhysicalSize;
use oxideav_core::CodecParameters;
use oxideav_vaapi::Display;
use oxideav_vaapi::av1::Av1Decoder;
use oxideav_vaapi::h264::H264Decoder;
use oxideav_vaapi::hevc::HevcDecoder;
use oxideav_vaapi::session::{DecodeError, Planes};
use oxideav_vaapi::vp9::Vp9Decoder;
use std::collections::VecDeque;
use std::path::Path;
use std::time::Duration;

/// The bridge's front end for the stream's codec. (`None` only while it
/// is being opened again, and after that failed.)
enum Front {
    H264(Option<Box<H264Decoder>>),
    Hevc(Option<Box<HevcDecoder>>),
    Av1(Option<Box<Av1Decoder>>),
    /// With the size and layout the track says, which the session is made
    /// for before the first key frame.
    Vp9(Option<Box<Vp9Decoder>>, (u32, u32), Vp9Layout),
}

/// A picture the front end returned: where to read it, and what it is.
struct Picture {
    /// The visible rectangle: left, top, width, height.
    crop: (u32, u32, u32, u32),
    /// More than 8 bits: read as P010.
    deep: bool,
    /// Decoded to be shown (not only referred to).
    shown: bool,
    /// The front end's own record, to read it with.
    of: Pic,
}

enum Pic {
    H264(oxideav_vaapi::h264::H264Picture),
    Hevc(oxideav_vaapi::hevc::HevcPicture),
    Av1(oxideav_vaapi::av1::Av1Picture),
    Vp9(oxideav_vaapi::vp9::Vp9Picture),
}

pub(super) struct VaDecoder {
    front: Front,
    /// H.264 and HEVC: the parameter sets, fed again after a reopen, and
    /// the units' length size. AV1: its configuration OBUs.
    sets: Vec<Vec<u8>>,
    len_size: usize,
    /// H.264's pictures come out in decode order, one per packet: each
    /// takes the oldest packet's time.
    times: VecDeque<Duration>,
    /// HEVC's picture is finished when the next one starts: the time of
    /// the packet whose picture is in progress.
    current: Option<Duration>,
    last: Duration,
    out: Vec<Decoded>,
    /// A software decoder takes the stream over if this one refuses it: a
    /// picture the bridge can't decode is an error rather than skipped.
    strict: bool,
    /// The container's color signal (the bridge doesn't say the
    /// bitstream's): the pictures' matrix, range, transfer and primaries.
    signal: oxideav_core::ColorSignal,
}

// The display and session are libva handles used by one thread at a time
// (the player's), as the bridge's own registry decoder does.
unsafe impl Send for VaDecoder {}

fn va_err(e: impl std::fmt::Display) -> VideoError {
    VideoError::Decode(format!("VA-API: {e}"))
}

/// A decoder whose display couldn't be opened again.
fn closed() -> VideoError {
    VideoError::Decode("VA-API: the decoder is closed".into())
}

/// The first render node libva initializes on.
fn open_display() -> Result<Display, VideoError> {
    let mut why = String::from("no /dev/dri render node");
    for n in 128..136 {
        let path = format!("/dev/dri/renderD{n}");
        if !Path::new(&path).exists() {
            continue;
        }
        match Display::open_drm(Path::new(&path)) {
            Ok(d) => return Ok(d),
            Err(e) => why = format!("{path}: {e}"),
        }
    }
    Err(VideoError::Unsupported(format!("no VA-API device ({why})")))
}

/// What a driver that won't take the stream says, as the player hears it:
/// another decoder may.
fn refused(e: DecodeError) -> VideoError {
    match e {
        DecodeError::Unsupported(m) => VideoError::Unsupported(format!("VA-API: {m}")),
        // The driver wouldn't make the configuration, the surfaces or the
        // context (out of decoders or of memory, as a busy GPU is): there's
        // no decoding with it, though it lists the profile.
        DecodeError::Va(e) => {
            VideoError::Unsupported(format!("VA-API: no decoder for the stream ({e})"))
        }
        e => va_err(e),
    }
}

/// A picture the bridge can't decode (a feature of the stream it doesn't
/// do): skipped, or where a software decoder takes over (`strict`), the
/// decoder refusing the stream.
fn skipped(strict: bool, why: String) -> Result<(), VideoError> {
    if strict {
        Err(VideoError::Unsupported(format!("VA-API: {why}")))
    } else {
        Ok(())
    }
}

/// The end-of-sequence NAL unit: the picture after it starts a new coded
/// video sequence (its RASL pictures skipped), as after a seek.
const HEVC_EOS: [u8; 2] = [36 << 1, 1];

impl VaDecoder {
    /// `strict`: a software decoder takes the stream over if this one
    /// refuses it.
    pub(super) fn new(params: &CodecParameters, strict: bool) -> Result<Self, VideoError> {
        let codec = params.codec_id.as_str();
        let (front, sets, len_size) = match codec {
            "h264" => {
                let (sets, len) = parse_avcc(&params.extradata).ok_or_else(|| {
                    VideoError::Unsupported("H.264 without its configuration record".into())
                })?;
                (Front::H264(None), sets, len as usize)
            }
            "hevc" | "h265" => {
                let (sets, len) = parse_hvcc(&params.extradata).ok_or_else(|| {
                    VideoError::Unsupported("HEVC without its configuration record".into())
                })?;
                (Front::Hevc(None), sets, len as usize)
            }
            "av1" => {
                let obus = av1_config_obus(&params.extradata).to_vec();
                (Front::Av1(None), vec![obus], 0)
            }
            "vp9" => {
                let size = (params.width.unwrap_or(0), params.height.unwrap_or(0));
                let layout = vp9_layout(params.pixel_format);
                (Front::Vp9(None, size, layout), Vec::new(), 0)
            }
            other => return Err(VideoError::Unsupported(format!("VA-API: {other}"))),
        };
        let mut me = Self {
            front,
            sets,
            len_size,
            times: VecDeque::new(),
            current: None,
            last: Duration::ZERO,
            out: Vec::new(),
            strict,
            signal: params.color_signal,
        };
        me.open()?;
        Ok(me)
    }

    /// Open a display and the front end on it, feed it the stream's
    /// configuration and make the session (a driver that can't decode the
    /// stream says so here).
    fn open(&mut self) -> Result<(), VideoError> {
        let display = open_display()?;
        let sets = self.sets.iter().map(Vec::as_slice);
        match &mut self.front {
            Front::H264(d) => {
                let d = d.insert(Box::new(H264Decoder::new(display)));
                d.decode(sets).map_err(va_err)?;
                d.prepare().map_err(refused)
            }
            Front::Hevc(d) => {
                let d = d.insert(Box::new(HevcDecoder::new(display)));
                d.decode(sets).map_err(va_err)?;
                d.prepare().map_err(refused)
            }
            Front::Av1(d) => {
                let d = d.insert(Box::new(Av1Decoder::new(display)));
                let seq = Av1Decoder::find_sequence_header(&self.sets[0])
                    .map_err(va_err)?
                    .ok_or_else(|| {
                        VideoError::Unsupported(
                            "VA-API: AV1 without a sequence header in its configuration".into(),
                        )
                    })?;
                d.prepare(seq).map_err(refused)
            }
            Front::Vp9(d, (w, h), layout) => {
                let d = d.insert(Box::new(Vp9Decoder::new(display)));
                // (A key frame of another size or layout makes its own
                // session.)
                let r = Vp9Decoder::requirements(layout.profile, layout.bit_depth, *w, *h)
                    .map_err(refused)?;
                d.prepare(r).map_err(refused)
            }
        }
    }

    /// Close the display and open another (a seek the decoder couldn't
    /// just carry on from): the old one first, so the driver never has
    /// two of this video's (`nvidia-vaapi-driver` can be told to refuse a
    /// second, `NVD_MAX_INSTANCES`).
    fn reopen(&mut self) -> Result<(), VideoError> {
        match &mut self.front {
            Front::H264(d) => *d = None,
            Front::Hevc(d) => *d = None,
            Front::Av1(d) => *d = None,
            Front::Vp9(d, ..) => *d = None,
        }
        self.open()
    }

    /// Read the pictures back and keep them, each at `time` (or the
    /// oldest packet's, for H.264's).
    fn take(&mut self, pictures: Vec<Picture>, time: Option<Duration>) -> Result<(), VideoError> {
        for pic in pictures {
            let time = match time {
                Some(t) => t,
                None => self.times.pop_front().unwrap_or(self.last),
            };
            self.last = time;
            let (_, _, w, h) = pic.crop;
            let (w, h) = (w as usize, h as usize);
            if w == 0 || h == 0 || !pic.shown {
                continue;
            }
            let bytes = if pic.deep { 2 } else { 1 };
            let (ls, cs) = (w * bytes, w.div_ceil(2) * 2 * bytes);
            let mut luma = vec![0u8; ls * h];
            let mut chroma = vec![0u8; cs * h.div_ceil(2)];
            let mut planes = Planes::new(&mut luma, ls, &mut chroma, cs);
            let read = match (&mut self.front, &pic.of) {
                (Front::H264(Some(d)), Pic::H264(p)) => d.read(p, &mut planes),
                (Front::Hevc(Some(d)), Pic::Hevc(p)) => d.read(p, &mut planes),
                (Front::Av1(Some(d)), Pic::Av1(p)) => d.read(p, &mut planes),
                (Front::Vp9(Some(d), ..), Pic::Vp9(p)) => d.read(p, &mut planes),
                _ => return Err(closed()),
            };
            read.map_err(va_err)?;
            // The planes read back are the frame's (P010: each sample's 10
            // bits at the top of 16), converted as it's drawn.
            let size = PhysicalSize::new(w as u32, h as u32);
            let color = nv12::signaled_color(self.signal, size.height);
            let format = if pic.deep {
                crate::render::YuvFormat::P010
            } else {
                crate::render::YuvFormat::Nv12
            };
            let taken = vec![(luma, ls), (chroma, cs)];
            if let Some(image) = nv12::from_planes(format, size, taken, color) {
                self.out.push(Decoded { time, image });
            }
        }
        Ok(())
    }
}

fn h264_pictures(v: Vec<oxideav_vaapi::h264::H264Picture>) -> Vec<Picture> {
    v.into_iter()
        .map(|p| Picture {
            crop: p.crop,
            deep: false,
            shown: true,
            of: Pic::H264(p),
        })
        .collect()
}

fn hevc_pictures(v: Vec<oxideav_vaapi::hevc::HevcPicture>) -> Vec<Picture> {
    v.into_iter()
        .map(|p| Picture {
            crop: p.crop,
            deep: p.bit_depth > 8,
            shown: p.output,
            of: Pic::Hevc(p),
        })
        .collect()
}

fn av1_picture(p: oxideav_vaapi::av1::Av1Picture) -> Picture {
    Picture {
        crop: (0, 0, p.width, p.height),
        deep: p.bit_depth > 8,
        shown: true,
        of: Pic::Av1(p),
    }
}

fn vp9_picture(p: oxideav_vaapi::vp9::Vp9Picture) -> Picture {
    Picture {
        crop: (0, 0, p.width, p.height),
        deep: p.bit_depth > 8,
        shown: true,
        of: Pic::Vp9(p),
    }
}

impl FrameDecoder for VaDecoder {
    fn send(&mut self, packet: Coded<'_>) -> Result<(), VideoError> {
        let pts = packet.pts.unwrap_or(self.last + Duration::from_millis(33));
        let (len_size, strict) = (self.len_size, self.strict);
        match &mut self.front {
            Front::H264(d) => {
                self.times.push_back(pts);
                let units = split_units(packet.data, len_size);
                match d.as_mut().ok_or_else(closed)?.decode(units) {
                    Ok(pictures) => self.take(h264_pictures(pictures), None),
                    // A picture this bridge can't decode (field coding) is
                    // skipped, or handed to the software decoder.
                    Err(DecodeError::Unsupported(m)) => skipped(strict, m),
                    Err(e) => Err(va_err(e)),
                }
            }
            Front::Hevc(d) => {
                let units = split_units(packet.data, len_size);
                let done = d.as_mut().ok_or_else(closed)?.decode(units);
                // What this packet finished is the last one's picture.
                let time = self.current.replace(pts).unwrap_or(pts);
                match done {
                    Ok(pictures) => self.take(hevc_pictures(pictures), Some(time)),
                    Err(DecodeError::Unsupported(m)) => skipped(strict, m),
                    Err(e) => Err(va_err(e)),
                }
            }
            Front::Av1(d) => match d.as_mut().ok_or_else(closed)?.decode(packet.data) {
                // One temporal unit a packet, showing at most one frame.
                Ok(Some(p)) => self.take(vec![av1_picture(p)], Some(pts)),
                Ok(None) => Ok(()),
                Err(DecodeError::Unsupported(m)) => skipped(strict, m),
                Err(e) => Err(va_err(e)),
            },
            Front::Vp9(d, ..) => match d.as_mut().ok_or_else(closed)?.decode(packet.data) {
                // One frame (or superframe) a packet, showing at most one.
                Ok(Some(p)) => self.take(vec![vp9_picture(p)], Some(pts)),
                Ok(None) => Ok(()),
                Err(DecodeError::Unsupported(m)) => skipped(strict, m),
                Err(e) => Err(va_err(e)),
            },
        }
    }

    fn receive(&mut self) -> Vec<Decoded> {
        std::mem::take(&mut self.out)
    }

    fn flush(&mut self) -> Result<(), VideoError> {
        match &mut self.front {
            Front::H264(d) => {
                let pictures = d.as_mut().ok_or_else(closed)?.flush().map_err(va_err)?;
                self.take(h264_pictures(pictures), None)
            }
            Front::Hevc(d) => {
                let pictures = d.as_mut().ok_or_else(closed)?.flush().map_err(va_err)?;
                let time = self.current.take().unwrap_or(self.last);
                self.take(hevc_pictures(pictures), Some(time))
            }
            Front::Av1(_) | Front::Vp9(..) => Ok(()),
        }
    }

    /// The display, its context and its surfaces are kept: the picture in
    /// progress is finished and forgotten with the ones waiting, and the
    /// picture a seek lands on (an IDR, an IRAP after an end of sequence, a
    /// key frame) starts afresh as any does. Only a decoder that can't
    /// finish its picture is opened again. (A display per seek, and so per
    /// loop of a looping video, is a CUDA context made and destroyed each
    /// time on NVIDIA's driver: a quarter of a second on an idle GPU,
    /// seconds on a busy one, and a seek that fails whenever the driver
    /// won't start another.)
    fn reset(&mut self) -> Result<(), VideoError> {
        self.times.clear();
        self.current = None;
        self.out.clear();
        let finished = match &mut self.front {
            Front::H264(d) => d.as_mut().map(|d| d.flush().map(drop)),
            Front::Hevc(d) => d.as_mut().map(|d| {
                d.flush()?;
                d.decode([HEVC_EOS.as_slice()]).map(drop)
            }),
            Front::Av1(d) => d.as_ref().map(|_| Ok(())),
            Front::Vp9(d, ..) => d.as_ref().map(|_| Ok(())),
        };
        match finished {
            Some(Ok(())) => Ok(()),
            _ => self.reopen(),
        }
    }

    fn reorder_depth(&self) -> usize {
        match self.front {
            // Decoded in decode order: B-frames come before the reference
            // shown before them.
            Front::H264(_) | Front::Hevc(_) => 4,
            Front::Av1(_) | Front::Vp9(..) => 0,
        }
    }

    fn name(&self) -> &'static str {
        "VA-API"
    }
}
