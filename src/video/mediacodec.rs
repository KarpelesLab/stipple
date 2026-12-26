//! H.264, HEVC, AV1 and VP9 through `MediaCodec` (Android), the NDK's
//! `AMediaCodec` in `libmediandk.so` (loaded when the first video opens):
//! the device's decoder, in hardware where it has one, else the system's
//! software one (the emulator's).
//!
//! The demuxer's length-prefixed access units go in as Annex B (start
//! codes), the `avcC`/`hvcC` record's parameter sets as the format's
//! `csd-0`/`csd-1` (and in-band again after a seek); AV1's temporal units
//! as they are, its `av1C` record as `csd-0`; VP9's frames (superframes)
//! as they are. Each goes in with its presentation time; pictures come out
//! in presentation order.
//!
//! The decoder renders into an `AImageReader` of `YUV_420_888` images made
//! for the GPU to sample and the CPU to read (`AImageReader_newWithUsage`,
//! Android 8). While the renderer imports such buffers (GLES through an
//! external texture, Vulkan through a sampler YCbCr conversion, as the
//! camera's are), each picture's `AHardwareBuffer` is the frame, the
//! `AImage` kept out of the reader until the frame is dropped: nothing is
//! copied. A picture whose visible part is smaller than its buffer (a
//! decoder that aligns its rows and lines: 1088 for 1080) is the buffer
//! with that part as its crop (`AImage_getCropRect`,
//! [`ExternalImage::crop`]), which the renderers sample within.
//! Otherwise (and for an HDR picture, which the drivers' conversion would
//! take as SDR) its planes are copied once into a YUV picture in memory,
//! converted as it's drawn: I420 where they're planar, NV12 where Cb and Cr
//! are interleaved, P010 where its samples are 16 bits. Where the reader
//! can't be made or the decoder won't render into it, the decoder writes
//! into its own buffers (`ByteBuffer` mode: planar or semi-planar 4:2:0, as
//! its output format's keys or its `image-data` lay it out), copied the
//! same way.
//!
//! A stream of more than 8 bits (its pixel format or its configuration
//! record says so, [`records::bit_depth`]) is decoded at 10:
//! `COLOR_FormatYUVP010` is asked for, and its pictures copied into P010
//! pictures, from the decoder's own buffers. Where its pictures can go to
//! the renderer as they are (an SDR stream in BT.709's primaries, as the
//! container signals it, while the renderer imports P010
//! `AHardwareBuffer`s), it renders into a reader of `YCBCR_P010` images
//! (Android 12) instead, each picture's buffer handed over as an
//! [`ExternalFormat::P010`] image. Should that reader get no picture at
//! all (the decoder renders into it in a format it won't take), the decoder
//! is opened again into its own buffers and given the stream's packets
//! from its start (or the last seek) again. A decoder that won't give P010
//! decodes as an 8-bit stream's does.
//!
//! A native executable (the tests, run over `adb`) has no binder threads
//! for the decoder's service to call back on: they're started
//! (`ABinderProcess_startThreadPool`, a no-op in an app, whose runtime
//! started them).

use super::VideoError;
use super::nal::{annex_b, parse_avcc, parse_hvcc};
use super::nv12::{self, Chroma, Layout};
use super::player::{Coded, Decoded, FrameDecoder};
use super::records;
use crate::geometry::PhysicalSize;
use crate::platform::external::YuvColor;
use crate::render::external::CropRect;
use crate::render::{ExternalFormat, ExternalImage};
use oxideav_core::CodecParameters;
use std::collections::VecDeque;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

type P = *mut c_void;

/// `AMediaCodecBufferInfo`.
#[repr(C)]
#[derive(Default)]
struct BufferInfo {
    offset: i32,
    size: i32,
    pts_us: i64,
    flags: u32,
}

/// `AImageCropRect`.
#[repr(C)]
#[derive(Default, PartialEq, Eq, Debug)]
struct ImageCrop {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

const BUFFER_FLAG_CODEC_CONFIG: u32 = 2;
const BUFFER_FLAG_END_OF_STREAM: u32 = 4;
const INFO_TRY_AGAIN_LATER: isize = -1;
const INFO_OUTPUT_FORMAT_CHANGED: isize = -2;
const INFO_OUTPUT_BUFFERS_CHANGED: isize = -3;
const AIMAGE_FORMAT_YUV_420_888: i32 = 0x23;
/// `AIMAGE_FORMAT_YCBCR_P010` (Android 12).
const AIMAGE_FORMAT_YCBCR_P010: i32 = 0x36;
const USAGE_CPU_READ_OFTEN: u64 = 3;
const USAGE_GPU_SAMPLED_IMAGE: u64 = 1 << 8;
/// Images the reader lends: the few the player holds ahead, the one shown,
/// the renderer's last, and room for the decoder to render the next.
const MAX_IMAGES: i32 = 8;
/// Packets kept while a P010 reader hasn't given its first picture, to be
/// given again should it give none; past this many, no more are kept.
const TRIAL_PACKETS: usize = 120;

/// Where the decoder puts its pictures, tried in turn
/// ([`outputs`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Output {
    /// Into an image reader of `format` (an `AIMAGE_FORMAT_*`), the
    /// decoder asked for P010 (`p010`).
    Reader { format: i32, p010: bool },
    /// Into its own buffers, asked for P010 (`p010`).
    Buffers { p010: bool },
}

/// The outputs to try, in order, for a stream of more than 8 bits (`deep`)
/// or not: where `zero_copy` (its pictures can be handed over as they are:
/// SDR in BT.709's primaries, while the renderer imports P010 hardware
/// buffers), a P010 reader; for a deep one, its own buffers at P010 (its
/// pictures copied); then, as for an 8-bit one, a `YUV_420_888` reader,
/// else its own buffers. No reader without `surface`.
fn outputs(deep: bool, zero_copy: bool, surface: bool) -> Vec<Output> {
    let mut list = Vec::with_capacity(4);
    if deep {
        if surface && zero_copy {
            list.push(Output::Reader {
                format: AIMAGE_FORMAT_YCBCR_P010,
                p010: true,
            });
        }
        list.push(Output::Buffers { p010: true });
    }
    if surface {
        list.push(Output::Reader {
            format: AIMAGE_FORMAT_YUV_420_888,
            p010: false,
        });
    }
    list.push(Output::Buffers { p010: false });
    list
}
dlsym::library! {
    /// The NDK's MediaCodec functions used.
    struct Lib {
        unsafe extern "C" {
            #[link_name = "AMediaCodec_createDecoderByType"]
            fn create_by_type(a: *const c_char) -> P;
            #[link_name = "AMediaCodec_configure"]
            fn configure(a: P, b: P, c: P, d: P, e: u32) -> i32;
            #[link_name = "AMediaCodec_start"]
            fn start(a: P) -> i32;
            #[link_name = "AMediaCodec_stop"]
            fn stop(a: P) -> i32;
            #[link_name = "AMediaCodec_delete"]
            fn delete(a: P) -> i32;
            #[link_name = "AMediaCodec_flush"]
            fn flush(a: P) -> i32;
            #[link_name = "AMediaCodec_dequeueInputBuffer"]
            fn dequeue_input(a: P, b: i64) -> isize;
            #[link_name = "AMediaCodec_getInputBuffer"]
            fn input_buffer(a: P, b: usize, c: *mut usize) -> *mut u8;
            #[link_name = "AMediaCodec_queueInputBuffer"]
            fn queue_input(a: P, b: usize, c: isize, d: usize, e: u64, f: u32) -> i32;
            #[link_name = "AMediaCodec_dequeueOutputBuffer"]
            fn dequeue_output(a: P, b: *mut BufferInfo, c: i64) -> isize;
            #[link_name = "AMediaCodec_getOutputBuffer"]
            fn output_buffer(a: P, b: usize, c: *mut usize) -> *mut u8;
            #[link_name = "AMediaCodec_getOutputFormat"]
            fn output_format(a: P) -> P;
            #[link_name = "AMediaCodec_releaseOutputBuffer"]
            fn release_output(a: P, b: usize, c: bool) -> i32;
            #[link_name = "AMediaFormat_new"]
            fn format_new() -> P;
            #[link_name = "AMediaFormat_delete"]
            fn format_delete(a: P) -> i32;
            #[link_name = "AMediaFormat_setString"]
            fn set_string(a: P, b: *const c_char, c: *const c_char);
            #[link_name = "AMediaFormat_setInt32"]
            fn set_i32(a: P, b: *const c_char, c: i32);
            #[link_name = "AMediaFormat_setBuffer"]
            fn set_buffer(a: P, b: *const c_char, c: *const c_void, d: usize);
            #[link_name = "AMediaFormat_getInt32"]
            fn get_i32(a: P, b: *const c_char, c: *mut i32) -> bool;
            #[link_name = "AMediaFormat_getBuffer"]
            fn get_buffer(a: P, b: *const c_char, c: *mut *mut c_void, d: *mut usize) -> bool;
        }
    }
}

dlsym::library! {
    /// The image reader the decoder renders into, where the system has
    /// `AImageReader_newWithUsage` (Android 8).
    struct ReaderLib {
        unsafe extern "C" {
            #[link_name = "AImageReader_newWithUsage"]
            fn new_with_usage(a: i32, b: i32, c: i32, d: u64, e: i32, f: *mut P) -> i32;
            #[link_name = "AImageReader_getWindow"]
            fn window(a: P, b: *mut P) -> i32;
            #[link_name = "AImageReader_acquireNextImage"]
            fn acquire_next(a: P, b: *mut P) -> i32;
            #[link_name = "AImageReader_delete"]
            fn delete(a: P);
            #[link_name = "AImage_delete"]
            fn image_delete(a: P);
            #[link_name = "AImage_getTimestamp"]
            fn timestamp(a: P, b: *mut i64) -> i32;
            #[link_name = "AImage_getWidth"]
            fn width(a: P, b: *mut i32) -> i32;
            #[link_name = "AImage_getHeight"]
            fn height(a: P, b: *mut i32) -> i32;
            #[link_name = "AImage_getCropRect"]
            fn crop(a: P, b: *mut ImageCrop) -> i32;
            #[link_name = "AImage_getPlaneData"]
            fn plane_data(a: P, b: c_int, c: *mut *mut u8, d: *mut c_int) -> i32;
            #[link_name = "AImage_getPlaneRowStride"]
            fn row_stride(a: P, b: c_int, c: *mut i32) -> i32;
            #[link_name = "AImage_getPlanePixelStride"]
            fn pixel_stride(a: P, b: c_int, c: *mut i32) -> i32;
            #[link_name = "AImage_getHardwareBuffer"]
            fn hardware_buffer(a: P, b: *mut P) -> i32;
        }
    }
}

fn lib() -> Option<&'static Lib> {
    static LIB: OnceLock<Option<Lib>> = OnceLock::new();
    LIB.get_or_init(|| {
        // SAFETY: a system library, trusted like the rest of the platform.
        unsafe { <Lib as dlsym::Bindings>::open("libmediandk.so") }.ok()
    })
    .as_ref()
}

fn reader_lib() -> Option<&'static ReaderLib> {
    static LIB: OnceLock<Option<ReaderLib>> = OnceLock::new();
    LIB.get_or_init(|| {
        // SAFETY: as for `lib`.
        unsafe { <ReaderLib as dlsym::Bindings>::open("libmediandk.so") }.ok()
    })
    .as_ref()
}

/// Start this process's binder threads, once (see the module's docs).
fn binder_threads() {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| {
        // SAFETY: a system library; the symbol takes and returns nothing.
        unsafe {
            if let Ok(lib) = dlsym::Library::open("libbinder_ndk.so")
                && let Ok(start) =
                    lib.get::<unsafe extern "C" fn()>(c"ABinderProcess_startThreadPool")
            {
                start.call(());
                // The pool's threads run the library's code from now on.
                lib.leak();
            }
        }
    });
}

/// The reader the decoder renders into; deleted when the decoder and every
/// frame still holding one of its images are gone.
struct Reader {
    lib: &'static ReaderLib,
    reader: P,
}

// An `AImageReader` may be used and its images deleted from any thread.
unsafe impl Send for Reader {}
unsafe impl Sync for Reader {}

impl Drop for Reader {
    fn drop(&mut self) {
        unsafe { self.lib.delete(self.reader) };
    }
}

pub(super) struct CodecDecoder {
    lib: &'static Lib,
    codec: P,
    /// What it decodes, and the track's size.
    mime: &'static CStr,
    size: (u32, u32),
    /// The stream has more than 8 bits: P010 is asked for.
    deep: bool,
    /// A reader may be rendered into (`STIPPLE_VIDEO_NO_SURFACE` unset).
    surface: bool,
    reader: Option<Arc<Reader>>,
    /// While a P010 reader hasn't given its first picture: the packets
    /// given since the start (or the last seek), given again should it
    /// give none.
    trial: Option<Vec<(Vec<u8>, Duration)>>,
    /// That reader gave nothing in all the while a picture takes: the
    /// decoder is opened again into its own buffers.
    reader_failed: bool,
    /// H.264 and HEVC: the parameter sets and the units' length size
    /// (none for AV1 and VP9, whose packets go in as they are).
    sets: Vec<Vec<u8>>,
    len_size: usize,
    /// The format's codec-specific data.
    csd: Vec<Vec<u8>>,
    /// The parameter sets go in-band before the next packet (a seek's).
    need_sets: bool,
    layout: Layout,
    /// The output's matrix and range, transfer and primaries.
    color: YuvColor,
    /// The times of pictures rendered into the reader, not acquired yet.
    rendered: VecDeque<Duration>,
    /// The decoder gave its last picture.
    ended: bool,
    out: Vec<Decoded>,
}

// The codec is used by one thread at a time (the player's).
unsafe impl Send for CodecDecoder {}

fn codec_err(what: &str, status: impl std::fmt::Display) -> VideoError {
    VideoError::Decode(format!("MediaCodec: {what} failed ({status})"))
}

/// The part of a `w`×`h` image that shows: its crop rectangle (`crop`, its
/// right and bottom edges past its last column and row) inside the image,
/// or all of it where it has none or an empty one.
fn visible(crop: Option<ImageCrop>, w: u32, h: u32) -> CropRect {
    let whole = CropRect::xywh(0, 0, w, h);
    let Some(c) = crop else {
        return whole;
    };
    let clamp = |v: i32, n: u32| v.clamp(0, n as i32) as u32;
    let (l, t) = (clamp(c.left, w), clamp(c.top, h));
    let (r, b) = (clamp(c.right, w), clamp(c.bottom, h));
    if r <= l || b <= t {
        return whole;
    }
    CropRect::xywh(l, t, r - l, b - t)
}

impl CodecDecoder {
    pub(super) fn new(params: &CodecParameters) -> Result<Self, VideoError> {
        let lib =
            lib().ok_or_else(|| VideoError::Unsupported("no MediaCodec (libmediandk)".into()))?;
        let codec = params.codec_id.as_str();
        let (mime, sets, len_size, csd): (&'static CStr, _, _, _) = match codec {
            "h264" | "hevc" | "h265" => {
                let hevc = codec != "h264";
                let (sets, len_size) = if hevc {
                    parse_hvcc(&params.extradata)
                } else {
                    parse_avcc(&params.extradata)
                }
                .ok_or_else(|| {
                    VideoError::Unsupported(
                        "H.264/HEVC without its configuration record (an Annex B stream)".into(),
                    )
                })?;
                // H.264: the SPS, then the PPS; HEVC: all of them in one.
                let csd: Vec<Vec<u8>> = if hevc {
                    vec![annex_b(&[], 4, &sets)]
                } else {
                    sets.iter()
                        .map(|s| annex_b(&[], 4, std::slice::from_ref(s)))
                        .collect()
                };
                let mime = if hevc { c"video/hevc" } else { c"video/avc" };
                (mime, sets, len_size as usize, csd)
            }
            "av1" => {
                // The av1C record, where the container has one (optional:
                // the sequence header comes in-band too).
                let csd = records::av1c(&params.extradata)
                    .map(|r| vec![r.to_vec()])
                    .unwrap_or_default();
                (c"video/av01", Vec::new(), 0, csd)
            }
            "vp9" => (c"video/x-vnd.on2.vp9", Vec::new(), 0, Vec::new()),
            other => return Err(VideoError::Unsupported(format!("MediaCodec: {other}"))),
        };
        let (w, h) = (params.width.unwrap_or(0), params.height.unwrap_or(0));
        if w == 0 || h == 0 {
            return Err(VideoError::Decode("a video track without its size".into()));
        }
        binder_threads();
        let color = nv12::signaled_color(params.color_signal, h);
        let mut me = Self {
            lib,
            codec: std::ptr::null_mut(),
            mime,
            size: (w, h),
            deep: records::bit_depth(params) > 8,
            surface: std::env::var_os("STIPPLE_VIDEO_NO_SURFACE").is_none(),
            reader: None,
            trial: None,
            reader_failed: false,
            sets,
            len_size,
            csd,
            need_sets: false,
            layout: Layout::new(w as usize, h as usize),
            color,
            rendered: VecDeque::new(),
            ended: false,
            out: Vec::new(),
        };
        let zero_copy =
            color.plain() && crate::platform::external::imported_natively(ExternalFormat::P010);
        unsafe { me.open_first(&outputs(me.deep, zero_copy, me.surface))? };
        Ok(me)
    }

    /// Open the decoder on the first of `outputs` it takes; the last one's
    /// failure if it takes none.
    unsafe fn open_first(&mut self, outputs: &[Output]) -> Result<(), VideoError> {
        let mut failed = VideoError::Unsupported("MediaCodec: no output to decode into".into());
        for &output in outputs {
            let opened = match output {
                Output::Reader { format, p010 } => {
                    let Some(reader) = (unsafe { self.new_reader(format) }) else {
                        continue;
                    };
                    let opened = unsafe { self.open(Some(&reader), p010) };
                    if opened.is_ok() {
                        self.reader = Some(reader);
                        if format == AIMAGE_FORMAT_YCBCR_P010 {
                            self.trial = Some(Vec::new());
                        }
                    }
                    opened
                }
                Output::Buffers { p010 } => unsafe { self.open(None, p010) },
            };
            match opened {
                Ok(()) => return Ok(()),
                Err(e) => failed = e,
            }
        }
        Err(failed)
    }

    /// A reader of the track's size, of `format` images (an
    /// `AIMAGE_FORMAT_*`) the GPU can sample and the CPU read.
    unsafe fn new_reader(&self, format: i32) -> Option<Arc<Reader>> {
        let rl = reader_lib()?;
        let (w, h) = self.size;
        let mut reader: P = std::ptr::null_mut();
        let st = unsafe {
            rl.new_with_usage(
                w as i32,
                h as i32,
                format,
                USAGE_CPU_READ_OFTEN | USAGE_GPU_SAMPLED_IMAGE,
                MAX_IMAGES,
                &mut reader,
            )
        };
        (st == 0 && !reader.is_null()).then(|| Arc::new(Reader { lib: rl, reader }))
    }

    /// Make, configure and start the codec, rendering into `reader` if
    /// given, asking for P010 (`COLOR_FormatYUVP010`) where `p010`.
    unsafe fn open(&mut self, reader: Option<&Reader>, p010: bool) -> Result<(), VideoError> {
        let (lib, mime, (w, h)) = (self.lib, self.mime, self.size);
        unsafe {
            let codec = lib.create_by_type(mime.as_ptr());
            if codec.is_null() {
                return Err(VideoError::Unsupported(format!(
                    "no {} decoder on this device",
                    mime.to_string_lossy()
                )));
            }
            let format = lib.format_new();
            lib.set_string(format, c"mime".as_ptr(), mime.as_ptr());
            lib.set_i32(format, c"width".as_ptr(), w as i32);
            lib.set_i32(format, c"height".as_ptr(), h as i32);
            for (key, data) in [c"csd-0", c"csd-1"].iter().zip(&self.csd) {
                lib.set_buffer(format, key.as_ptr(), data.as_ptr().cast(), data.len());
            }
            if p010 {
                lib.set_i32(format, c"color-format".as_ptr(), nv12::COLOR_FORMAT_YUVP010);
            }
            let mut window: P = std::ptr::null_mut();
            if let Some(r) = reader
                && r.lib.window(r.reader, &mut window) != 0
            {
                window = std::ptr::null_mut();
            }
            if reader.is_some() && window.is_null() {
                lib.format_delete(format);
                lib.delete(codec);
                return Err(VideoError::Decode("the image reader has no window".into()));
            }
            let st = lib.configure(codec, format, window, std::ptr::null_mut(), 0);
            lib.format_delete(format);
            if st != 0 {
                lib.delete(codec);
                return Err(VideoError::Unsupported(format!(
                    "MediaCodec won't decode this stream (configure: {st})"
                )));
            }
            let st = lib.start(codec);
            if st != 0 {
                lib.delete(codec);
                return Err(codec_err("start", st));
            }
            self.codec = codec;
        }
        Ok(())
    }

    /// Take the pictures the decoder has ready (waiting up to `timeout_us`
    /// for the first).
    unsafe fn drain(&mut self, timeout_us: i64) -> Result<(), VideoError> {
        let lib = self.lib;
        let mut timeout = timeout_us;
        loop {
            let mut info = BufferInfo::default();
            let idx = unsafe { lib.dequeue_output(self.codec, &mut info, timeout) };
            timeout = 0;
            match idx {
                INFO_TRY_AGAIN_LATER => return Ok(()),
                INFO_OUTPUT_FORMAT_CHANGED => {
                    unsafe {
                        let format = lib.output_format(self.codec);
                        if !format.is_null() {
                            let get = |k: &CStr| {
                                let mut v = 0;
                                lib.get_i32(format, k.as_ptr(), &mut v).then_some(v)
                            };
                            // How a flexible buffer is laid out (a
                            // `MediaImage2`), the format's own bytes.
                            let (mut data, mut len) = (std::ptr::null_mut(), 0usize);
                            let image_data: &[u8] = if lib.get_buffer(
                                format,
                                c"image-data".as_ptr(),
                                &mut data,
                                &mut len,
                            ) && !data.is_null()
                            {
                                std::slice::from_raw_parts(data as *const u8, len)
                            } else {
                                &[]
                            };
                            self.layout.read(get, image_data);
                            self.color = nv12::media_format_color(get, self.color);
                            lib.format_delete(format);
                        }
                    }
                    continue;
                }
                INFO_OUTPUT_BUFFERS_CHANGED => continue,
                i if i < 0 => return Err(codec_err("dequeueOutputBuffer", i)),
                _ => {}
            }
            let idx = idx as usize;
            let time = Duration::from_micros(info.pts_us.max(0) as u64);
            let picture = info.flags & BUFFER_FLAG_CODEC_CONFIG == 0
                && !(info.flags & BUFFER_FLAG_END_OF_STREAM != 0 && info.size <= 0);
            unsafe {
                if picture && self.reader.is_some() {
                    lib.release_output(self.codec, idx, true);
                    self.rendered.push_back(time);
                    // Taken before the next is rendered: the decoder's
                    // surface drops a queued picture for a newer one.
                    if self.collect(Duration::from_millis(500), true) && self.trial.is_some() {
                        // A P010 reader that has given no picture yet
                        // gave none in all that while.
                        self.reader_failed = true;
                        return Ok(());
                    }
                } else {
                    if picture {
                        self.read_buffer(idx, &info, time);
                    }
                    lib.release_output(self.codec, idx, false);
                }
            }
            if info.flags & BUFFER_FLAG_END_OF_STREAM != 0 {
                self.ended = true;
                return Ok(());
            }
        }
    }

    /// A picture in the decoder's own buffer, its planes copied once (I420
    /// from planar output, NV12 from semi-planar).
    unsafe fn read_buffer(&mut self, idx: usize, info: &BufferInfo, time: Duration) {
        let mut cap = 0usize;
        let base = unsafe { self.lib.output_buffer(self.codec, idx, &mut cap) };
        let (off, len) = (info.offset.max(0) as usize, info.size.max(0) as usize);
        if base.is_null() || off + len > cap {
            return;
        }
        let data = unsafe { std::slice::from_raw_parts(base.add(off), len) };
        if let Some(image) = self.layout.picture(data, self.color) {
            self.out.push(Decoded { time, image });
        }
    }

    /// Take the pictures that reached the reader, waiting up to `wait` for
    /// those still on their way; whether some were still on their way when
    /// it stopped waiting.
    unsafe fn collect(&mut self, wait: Duration, keep: bool) -> bool {
        let Some(reader) = self.reader.clone() else {
            return false;
        };
        let rl = reader.lib;
        let start = Instant::now();
        while !self.rendered.is_empty() {
            let mut image: P = std::ptr::null_mut();
            let st = unsafe { rl.acquire_next(reader.reader, &mut image) };
            if st != 0 || image.is_null() {
                if start.elapsed() >= wait {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(2));
                continue;
            }
            // The reader works: its packets needn't be kept.
            self.trial = None;
            // Its time: the one the decoder gave it (the buffer's
            // timestamp, in nanoseconds), else the next rendered.
            let mut ns = 0i64;
            unsafe { rl.timestamp(image, &mut ns) };
            let at = self
                .rendered
                .iter()
                .position(|t| t.as_micros() as i64 == ns / 1000)
                .unwrap_or(0);
            let time = self.rendered.drain(..=at).next_back().unwrap_or_default();
            if !keep {
                unsafe { rl.image_delete(image) };
                continue;
            }
            if let Some(frame) = unsafe { self.image_frame(&reader, image) } {
                self.out.push(Decoded { time, image: frame });
            }
        }
        false
    }

    /// A reader's image as a frame: its hardware buffer while the renderer
    /// imports its format (`Yuv420`, or a 10-bit stream's `P010`), with the
    /// part of it that shows as its crop, else its planes copied. The image
    /// is deleted, or kept with the frame.
    unsafe fn image_frame(&self, reader: &Arc<Reader>, image: P) -> Option<Arc<ExternalImage>> {
        let rl = reader.lib;
        unsafe {
            let (mut w, mut h) = (0, 0);
            rl.width(image, &mut w);
            rl.height(image, &mut h);
            let mut crop = ImageCrop::default();
            let crop = visible(
                (rl.crop(image, &mut crop) == 0).then_some(crop),
                w.max(0) as u32,
                h.max(0) as u32,
            );
            // An HDR or wide-gamut picture is copied into a YUV picture,
            // which is tone mapped as it's drawn (sampled as an external
            // texture, the driver converts it as SDR).
            if self.color.plain() {
                let mut buffer: P = std::ptr::null_mut();
                if rl.hardware_buffer(image, &mut buffer) == 0
                    && !buffer.is_null()
                    && let Ok(external) = ExternalImage::hardware_buffer(buffer)
                    && crate::platform::external::imported_natively(external.format())
                {
                    let (keep, held) = (reader.clone(), image as usize);
                    return Some(Arc::new(
                        external
                            .crop(crop)
                            .color_space(self.color.space)
                            .on_release(move || {
                                keep.lib.image_delete(held as P);
                                drop(keep);
                            }),
                    ));
                }
            }
            let frame = self.copy(rl, image, crop);
            rl.image_delete(image);
            frame
        }
    }

    /// An image's planes, the `crop` of them, copied once (I420 where
    /// they're planar, NV12 where Cb and Cr are interleaved; P010 where its
    /// luma is two bytes a sample: a P010 reader's, or a flexible one's the
    /// decoder rendered P010 into).
    unsafe fn copy(&self, rl: &ReaderLib, image: P, crop: CropRect) -> Option<Arc<ExternalImage>> {
        unsafe {
            let plane = |i: c_int| -> Option<(&[u8], usize, usize)> {
                let (mut data, mut len, mut rs, mut ps) = (std::ptr::null_mut(), 0, 0, 0);
                if rl.plane_data(image, i, &mut data, &mut len) != 0
                    || data.is_null()
                    || rl.row_stride(image, i, &mut rs) != 0
                    || rl.pixel_stride(image, i, &mut ps) != 0
                {
                    return None;
                }
                Some((
                    std::slice::from_raw_parts(data, len.max(0) as usize),
                    rs.max(0) as usize,
                    ps.max(1) as usize,
                ))
            };
            let ((y, ys, yp), (u, us, up), (v, vs, vp)) = (plane(0)?, plane(1)?, plane(2)?);
            let deep = yp == 2;
            let (l, t) = (crop.x as usize, crop.y as usize);
            let u = Chroma {
                data: u.get((t / 2) * us + (l / 2) * up..)?,
                row_stride: us,
                pixel_stride: up,
            };
            let v = Chroma {
                data: v.get((t / 2) * vs + (l / 2) * vp..)?,
                row_stride: vs,
                pixel_stride: vp,
            };
            let size = PhysicalSize::new(crop.width & !1, crop.height & !1);
            let y = y.get(t * ys + l * yp..)?;
            nv12::from_420(deep, size, (y, ys), u, v, self.color)
        }
    }

    /// The error for a decoder that couldn't be opened again
    /// ([`recover`](Self::recover)), if it couldn't.
    fn closed(&self) -> Result<(), VideoError> {
        if self.codec.is_null() {
            return Err(VideoError::Decode(
                "MediaCodec: the decoder couldn't be opened again".into(),
            ));
        }
        Ok(())
    }

    /// Keep `data` (a packet's, at `pts`) while a P010 reader is on trial.
    fn keep(&mut self, data: &[u8], pts: Duration) {
        if let Some(kept) = &mut self.trial {
            if kept.len() < TRIAL_PACKETS {
                kept.push((data.to_vec(), pts));
            } else {
                self.trial = None;
            }
        }
    }

    /// If the P010 reader gave nothing: open the decoder again on the
    /// outputs after it (its own buffers), and give it the packets kept.
    unsafe fn recover(&mut self) -> Result<(), VideoError> {
        if !self.reader_failed {
            return Ok(());
        }
        self.reader_failed = false;
        let kept = self.trial.take().unwrap_or_default();
        eprintln!(
            "stipple: MediaCodec rendered no picture into its P010 image reader; \
             decoding into its own buffers"
        );
        unsafe {
            self.lib.stop(self.codec);
            self.lib.delete(self.codec);
            self.codec = std::ptr::null_mut();
            self.reader = None;
            self.rendered.clear();
            self.ended = false;
            self.open_first(&outputs(self.deep, false, self.surface))?;
            for (data, pts) in kept {
                self.queue(&data, pts, 0)?;
                self.drain(0)?;
                self.collect(Duration::ZERO, true);
            }
        }
        Ok(())
    }

    /// Queue `data` (or the end of the stream) into the decoder's next free
    /// input buffer, taking its pictures meanwhile.
    unsafe fn queue(&mut self, data: &[u8], pts: Duration, flags: u32) -> Result<(), VideoError> {
        let lib = self.lib;
        let start = Instant::now();
        loop {
            if self.reader_failed {
                // The decoder is opened again, and given this again.
                return Ok(());
            }
            let idx = unsafe { lib.dequeue_input(self.codec, 10_000) };
            if idx >= 0 {
                unsafe {
                    let mut cap = 0usize;
                    let buf = lib.input_buffer(self.codec, idx as usize, &mut cap);
                    let len = if buf.is_null() || cap < data.len() {
                        0 // too big for its buffers: skipped
                    } else {
                        std::ptr::copy_nonoverlapping(data.as_ptr(), buf, data.len());
                        data.len()
                    };
                    let us = pts.as_micros().min(i64::MAX as u128) as u64;
                    let st = lib.queue_input(self.codec, idx as usize, 0, len, us, flags);
                    if st != 0 {
                        return Err(codec_err("queueInputBuffer", st));
                    }
                }
                return Ok(());
            }
            if idx != INFO_TRY_AGAIN_LATER {
                return Err(codec_err("dequeueInputBuffer", idx));
            }
            // Full: its pictures make room.
            unsafe {
                self.drain(0)?;
                self.collect(Duration::ZERO, true);
            }
            if start.elapsed() > Duration::from_secs(5) {
                return Err(VideoError::Decode("MediaCodec stopped taking input".into()));
            }
        }
    }
}

impl FrameDecoder for CodecDecoder {
    fn send(&mut self, packet: Coded<'_>) -> Result<(), VideoError> {
        self.closed()?;
        let data = if self.len_size > 0 {
            let sets: &[Vec<u8>] = if self.need_sets { &self.sets } else { &[] };
            annex_b(packet.data, self.len_size, sets)
        } else {
            packet.data.to_vec()
        };
        if data.is_empty() {
            return Ok(());
        }
        self.need_sets = false;
        let pts = packet.pts.unwrap_or_default();
        self.keep(&data, pts);
        unsafe {
            self.queue(&data, pts, 0)?;
            self.drain(0)?;
            self.collect(Duration::ZERO, true);
            self.recover()
        }
    }

    fn receive(&mut self) -> Vec<Decoded> {
        unsafe { self.collect(Duration::ZERO, true) };
        std::mem::take(&mut self.out)
    }

    fn flush(&mut self) -> Result<(), VideoError> {
        self.closed()?;
        // Again, should a P010 reader have given nothing: into the
        // decoder opened again, which has the stream's packets.
        for _ in 0..2 {
            unsafe {
                self.queue(&[], Duration::ZERO, BUFFER_FLAG_END_OF_STREAM)?;
                let start = Instant::now();
                while !self.ended && !self.reader_failed && start.elapsed() < Duration::from_secs(5)
                {
                    self.drain(10_000)?;
                }
                // The last pictures, on their way to the reader.
                if !self.reader_failed
                    && self.collect(Duration::from_secs(1), true)
                    && self.trial.is_some()
                {
                    self.reader_failed = true;
                }
                if !self.reader_failed {
                    break;
                }
                self.recover()?;
            }
        }
        Ok(())
    }

    fn reset(&mut self) -> Result<(), VideoError> {
        self.closed()?;
        unsafe {
            let st = self.lib.flush(self.codec);
            if st != 0 {
                return Err(codec_err("flush", st));
            }
            // Pictures rendered before the flush that are still coming.
            self.collect(Duration::from_millis(50), false);
        }
        self.rendered.clear();
        self.out.clear();
        self.ended = false;
        self.need_sets = true;
        // A reader on trial is given the stream again from here.
        if let Some(kept) = &mut self.trial {
            kept.clear();
        }
        Ok(())
    }

    fn reorder_depth(&self) -> usize {
        // Its pictures come in presentation order already.
        1
    }

    fn name(&self) -> &'static str {
        "MediaCodec"
    }
}

impl Drop for CodecDecoder {
    fn drop(&mut self) {
        if !self.codec.is_null() {
            unsafe {
                self.lib.stop(self.codec);
                self.lib.delete(self.codec);
            }
        }
        // The reader goes with the last frame holding one of its images.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An image's crop rectangle, as `AImage_getCropRect` gives it (right
    /// and bottom past the last pixel), is the part of its buffer that
    /// shows: kept inside the buffer, and all of it where there's none.
    #[test]
    fn the_crop_rectangle_is_the_part_that_shows() {
        let crop = |left, top, right, bottom| {
            Some(ImageCrop {
                left,
                top,
                right,
                bottom,
            })
        };
        // A 1080-line picture in a buffer of 1088.
        assert_eq!(
            visible(crop(0, 0, 1920, 1080), 1920, 1088),
            CropRect::xywh(0, 0, 1920, 1080)
        );
        assert_eq!(
            visible(crop(2, 4, 162, 124), 176, 128),
            CropRect::xywh(2, 4, 160, 120)
        );
        assert_eq!(
            visible(crop(-3, 0, 400, 130), 176, 128),
            CropRect::xywh(0, 0, 176, 128)
        );
        assert_eq!(visible(None, 160, 120), CropRect::xywh(0, 0, 160, 120));
        assert_eq!(
            visible(crop(10, 10, 10, 20), 160, 120),
            CropRect::xywh(0, 0, 160, 120)
        );
    }

    /// Where the decoder puts a stream's pictures: an 8-bit one's into a
    /// `YUV_420_888` reader, else its own buffers, as before; a 10-bit
    /// one's into its own buffers at P010 first (copied at 10 bits), or,
    /// where they can be handed over as they are, into a P010 reader
    /// before that; without a surface, never a reader.
    #[test]
    fn a_ten_bit_streams_decoder_is_asked_for_p010() {
        use Output::*;
        let yuv = Reader {
            format: AIMAGE_FORMAT_YUV_420_888,
            p010: false,
        };
        let p010 = Reader {
            format: AIMAGE_FORMAT_YCBCR_P010,
            p010: true,
        };
        let (deep, flat) = (Buffers { p010: true }, Buffers { p010: false });
        for zero_copy in [false, true] {
            assert_eq!(outputs(false, zero_copy, true), [yuv, flat]);
            assert_eq!(outputs(false, zero_copy, false), [flat]);
        }
        assert_eq!(outputs(true, false, true), [deep, yuv, flat]);
        assert_eq!(outputs(true, true, true), [p010, deep, yuv, flat]);
        assert_eq!(outputs(true, true, false), [deep, flat]);
        // The NDK's and MediaCodecInfo's codes.
        assert_eq!(AIMAGE_FORMAT_YCBCR_P010, 0x36);
        assert_eq!(nv12::COLOR_FORMAT_YUVP010, 54);
    }
}
