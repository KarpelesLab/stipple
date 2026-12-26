//! H.264, HEVC, AV1 and VP9 through VideoToolbox (macOS, iOS), the media
//! engine's hardware decoder: a `VTDecompressionSession` asked for NV12
//! (`420v`) `CVPixelBuffer`s backed by an `IOSurface` and Metal-compatible,
//! or for a stream of more than 8 bits (HDR10, HLG, Main 10) their 10-bit
//! form (`x420`, or `xf20` for a full-range stream: P010's layout), each
//! decoded buffer handed over as an [`ExternalImage`] of its surface
//! (retained until the image goes, so the session's pool doesn't reuse it
//! while it's drawn). Metal binds the surface's planes as textures (16-bit
//! ones for `x420`) and converts them in its shader, an HDR picture tone
//! mapped from its 10-bit samples: no pixel is copied from the decoder to
//! the screen. The software renderer locks the surface and converts it, at
//! 10 bits too.
//!
//! H.264 and HEVC take their parameter sets from the `avcC`/`hvcC` record;
//! AV1 and VP9 their `av1C`/`vpcC` record, as the format description's
//! sample description atom (VP9's made from the track where Matroska has
//! none). AV1 is tried where the machine decodes it in hardware
//! (`VTIsHardwareDecodeSupported`: Apple's M3, A17 Pro and later), the
//! others' AV1 left to the software decoder; VP9 after asking for the
//! system's supplemental decoder
//! (`VTRegisterSupplementalVideoDecoderIfAvailable`: macOS 11, iOS 26.2).
//! Packets go in as the container has them (VP9's superframes whole).
//!
//! VideoToolbox, CoreMedia and CoreVideo are loaded when the first video
//! opens (`dlopen`), as the camera loads AVFoundation. (`oxideav-videotoolbox`
//! decodes through the same API but copies every frame into its own planes,
//! so it isn't used.)

use super::VideoError;
use super::handover::REFUSED_RUN;
use super::nal::{parse_avcc, parse_hvcc};
use super::player::{Coded, Decoded, FrameDecoder};
use super::records;
use crate::platform::external::apple::{CFRelease, CFRetain};
use crate::platform::native::objc::{load_framework, symbol};
use crate::render::ExternalImage;
use crate::render::external::YuvColorSpace;
use oxideav_core::CodecParameters;
use std::ffi::{CStr, c_char, c_void};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

type Ref = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct CmTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

const TIME_VALID: u32 = 1;
const INVALID_TIME: CmTime = CmTime {
    value: 0,
    timescale: 0,
    flags: 0,
    epoch: 0,
};

#[repr(C)]
struct SampleTiming {
    duration: CmTime,
    pts: CmTime,
    dts: CmTime,
}

type OutputFn = unsafe extern "C" fn(Ref, Ref, i32, u32, Ref, CmTime, CmTime);

#[repr(C)]
struct CallbackRecord {
    callback: OutputFn,
    refcon: Ref,
}

type CfRef = *const c_void;

/// Opaque stand-in for the `CFDictionary{Key,Value}CallBacks` structs:
/// only the real globals' addresses are taken.
#[repr(C)]
struct CFCallbacks {
    _opaque: [u8; 0],
}

// As the other backends declare them (one signature per symbol).
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDictionaryCreate(
        allocator: CfRef,
        keys: *const CfRef,
        values: *const CfRef,
        num_values: isize,
        key_callbacks: *const CFCallbacks,
        value_callbacks: *const CFCallbacks,
    ) -> CfRef;
    fn CFNumberCreate(allocator: CfRef, the_type: isize, value: *const c_void) -> CfRef;
    fn CFDataCreate(allocator: *const c_void, bytes: *const u8, length: isize) -> *mut c_void;
    fn CFStringCreateWithCString(
        alloc: *const c_void,
        s: *const c_char,
        encoding: u32,
    ) -> *const c_void;
    fn CFEqual(a: CfRef, b: CfRef) -> u8;
    static kCFTypeDictionaryKeyCallBacks: CFCallbacks;
    static kCFTypeDictionaryValueCallBacks: CFCallbacks;
    static kCFBooleanTrue: CfRef;
}

/// `kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange`.
const FORMAT_420V: i32 = i32::from_be_bytes(*b"420v");
/// `kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange` and `FullRange`:
/// NV12's layout at 10 bits, each sample in a 16-bit word's high bits.
const FORMAT_X420: i32 = i32::from_be_bytes(*b"x420");
const FORMAT_XF20: i32 = i32::from_be_bytes(*b"xf20");
const CF_NUMBER_SINT32: isize = 3;
/// `kCFStringEncodingUTF8`.
const UTF8: u32 = 0x0800_0100;
/// `kCMVideoCodecType_AV1`, `kCMVideoCodecType_VP9`.
const CODEC_AV1: u32 = u32::from_be_bytes(*b"av01");
const CODEC_VP9: u32 = u32::from_be_bytes(*b"vp09");
/// `kVTDecodeFrame_EnableAsynchronousDecompression` is left off: each
/// frame is decoded before `VTDecompressionSessionDecodeFrame` returns.
const DECODE_FLAGS: u32 = 0;

/// The functions and constants used, resolved on first use.
struct Lib {
    create_h264:
        unsafe extern "C" fn(Ref, usize, *const *const u8, *const usize, i32, *mut Ref) -> i32,
    create_hevc:
        unsafe extern "C" fn(Ref, usize, *const *const u8, *const usize, i32, Ref, *mut Ref) -> i32,
    /// `CMVideoFormatDescriptionCreate`.
    create_video: unsafe extern "C" fn(Ref, u32, i32, i32, Ref, *mut Ref) -> i32,
    /// `VTIsHardwareDecodeSupported` (a `Boolean`), where the system has
    /// it.
    hardware_decodes: Option<unsafe extern "C" fn(u32) -> u8>,
    /// `VTRegisterSupplementalVideoDecoderIfAvailable`, where the system
    /// has it.
    register_supplemental: Option<unsafe extern "C" fn(u32)>,
    session_create:
        unsafe extern "C" fn(Ref, Ref, Ref, Ref, *const CallbackRecord, *mut Ref) -> i32,
    decode: unsafe extern "C" fn(Ref, Ref, u32, Ref, *mut u32) -> i32,
    wait: unsafe extern "C" fn(Ref) -> i32,
    finish_delayed: unsafe extern "C" fn(Ref) -> i32,
    invalidate: unsafe extern "C" fn(Ref),
    block_create:
        unsafe extern "C" fn(Ref, Ref, usize, Ref, Ref, usize, usize, u32, *mut Ref) -> i32,
    block_replace: unsafe extern "C" fn(*const c_void, Ref, usize, usize) -> i32,
    sample_create: unsafe extern "C" fn(
        Ref,
        Ref,
        Ref,
        isize,
        isize,
        *const SampleTiming,
        isize,
        *const usize,
        *mut Ref,
    ) -> i32,
    io_surface: unsafe extern "C" fn(Ref) -> Ref,
    attachment: unsafe extern "C" fn(Ref, Ref, *mut u32) -> Ref,
    format_key: usize,
    io_surface_key: usize,
    metal_key: usize,
    matrix_key: usize,
    matrix_709: usize,
    /// The attachments an HDR or wide-gamut picture says itself by: the
    /// BT.2020 matrix, PQ and HLG, BT.2020's primaries (0 where the
    /// system hasn't the symbol).
    matrix_2020: usize,
    transfer_key: usize,
    transfer_pq: usize,
    transfer_hlg: usize,
    primaries_key: usize,
    primaries_2020: usize,
    /// `kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms`.
    atoms_key: usize,
}

// Each symbol's type is its field's.
#[allow(clippy::missing_transmute_annotations)]
fn lib() -> Option<&'static Lib> {
    static LIB: OnceLock<Option<Lib>> = OnceLock::new();
    LIB.get_or_init(|| unsafe {
        let vt = load_framework("VideoToolbox");
        let cm = load_framework("CoreMedia");
        let cv = load_framework("CoreVideo");
        if vt.is_null() || cm.is_null() || cv.is_null() {
            return None;
        }
        macro_rules! f {
            ($h:expr, $name:literal) => {{
                let p = symbol($h, $name);
                if p.is_null() {
                    return None;
                }
                std::mem::transmute::<*mut c_void, _>(p)
            }};
        }
        macro_rules! optional {
            ($h:expr, $name:literal) => {{
                let p = symbol($h, $name);
                (!p.is_null()).then(|| std::mem::transmute::<*mut c_void, _>(p))
            }};
        }
        macro_rules! k {
            ($h:expr, $name:literal) => {{
                let p = symbol($h, $name) as *const Ref;
                if p.is_null() {
                    return None;
                }
                *p as usize
            }};
        }
        macro_rules! optional_k {
            ($h:expr, $name:literal) => {{
                let p = symbol($h, $name) as *const Ref;
                if p.is_null() { 0 } else { *p as usize }
            }};
        }
        Some(Lib {
            create_h264: f!(cm, c"CMVideoFormatDescriptionCreateFromH264ParameterSets"),
            create_hevc: f!(cm, c"CMVideoFormatDescriptionCreateFromHEVCParameterSets"),
            create_video: f!(cm, c"CMVideoFormatDescriptionCreate"),
            hardware_decodes: optional!(vt, c"VTIsHardwareDecodeSupported"),
            register_supplemental: optional!(vt, c"VTRegisterSupplementalVideoDecoderIfAvailable"),
            session_create: f!(vt, c"VTDecompressionSessionCreate"),
            decode: f!(vt, c"VTDecompressionSessionDecodeFrame"),
            wait: f!(vt, c"VTDecompressionSessionWaitForAsynchronousFrames"),
            finish_delayed: f!(vt, c"VTDecompressionSessionFinishDelayedFrames"),
            invalidate: f!(vt, c"VTDecompressionSessionInvalidate"),
            block_create: f!(cm, c"CMBlockBufferCreateWithMemoryBlock"),
            block_replace: f!(cm, c"CMBlockBufferReplaceDataBytes"),
            sample_create: f!(cm, c"CMSampleBufferCreateReady"),
            io_surface: f!(cv, c"CVPixelBufferGetIOSurface"),
            attachment: f!(cv, c"CVBufferGetAttachment"),
            format_key: k!(cv, c"kCVPixelBufferPixelFormatTypeKey"),
            io_surface_key: k!(cv, c"kCVPixelBufferIOSurfacePropertiesKey"),
            metal_key: k!(cv, c"kCVPixelBufferMetalCompatibilityKey"),
            matrix_key: k!(cv, c"kCVImageBufferYCbCrMatrixKey"),
            matrix_709: k!(cv, c"kCVImageBufferYCbCrMatrix_ITU_R_709_2"),
            matrix_2020: optional_k!(cv, c"kCVImageBufferYCbCrMatrix_ITU_R_2020"),
            transfer_key: optional_k!(cv, c"kCVImageBufferTransferFunctionKey"),
            transfer_pq: optional_k!(cv, c"kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ"),
            transfer_hlg: optional_k!(cv, c"kCVImageBufferTransferFunction_ITU_R_2100_HLG"),
            primaries_key: optional_k!(cv, c"kCVImageBufferColorPrimariesKey"),
            primaries_2020: optional_k!(cv, c"kCVImageBufferColorPrimaries_ITU_R_2020"),
            atoms_key: k!(
                cm,
                c"kCMFormatDescriptionExtension_SampleDescriptionExtensionAtoms"
            ),
        })
    })
    .as_ref()
}

/// Which codec.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Codec {
    H264,
    Hevc,
    Av1,
    Vp9,
}

/// A format description for `codec` (`kCMVideoCodecType_*`) at `w`×`h`
/// whose sample description has the atom `atom` (`av1C`, `vpcC`) holding
/// `record`; the `OSStatus` where it couldn't be made.
unsafe fn atom_format(
    lib: &Lib,
    codec: u32,
    (w, h): (u32, u32),
    atom: &CStr,
    record: &[u8],
) -> Result<Ref, i32> {
    unsafe {
        let null = std::ptr::null();
        let key = CFStringCreateWithCString(null, atom.as_ptr(), UTF8);
        let data = CFDataCreate(null, record.as_ptr(), record.len() as isize) as CfRef;
        if key.is_null() || data.is_null() {
            for o in [key, data] {
                if !o.is_null() {
                    CFRelease(o);
                }
            }
            return Err(-1);
        }
        let atoms = CFDictionaryCreate(
            null,
            &key,
            &data,
            1,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        );
        CFRelease(key);
        CFRelease(data);
        let ext_key = lib.atoms_key as CfRef;
        let extensions = CFDictionaryCreate(
            null,
            &ext_key,
            &atoms,
            1,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        );
        CFRelease(atoms);
        let mut format: Ref = std::ptr::null_mut();
        let st = (lib.create_video)(
            std::ptr::null_mut(),
            codec,
            w.min(i32::MAX as u32) as i32,
            h.min(i32::MAX as u32) as i32,
            extensions as Ref,
            &mut format,
        );
        CFRelease(extensions);
        if st != 0 || format.is_null() {
            return Err(st);
        }
        Ok(format)
    }
}

/// What the output callback fills.
#[derive(Default)]
struct Output {
    frames: Vec<Decoded>,
    /// The status of a frame that didn't decode, since the last packet.
    failed: Option<i32>,
}

/// `kVTInvalidSessionErr`: the session is gone (the GPU reset).
const INVALID_SESSION: i32 = -12903;
/// `kVTVideoDecoderUnsupportedDataFormatErr`: the decoder doesn't do
/// what the stream has come to.
const UNSUPPORTED_DATA: i32 = -12910;
/// `kVTVideoDecoderMalfunctionErr`, `kVTVideoDecoderNotAvailableNowErr`
/// (an iOS app in the background): the decoder stopped.
const MALFUNCTION: i32 = -12911;
const NOT_AVAILABLE_NOW: i32 = -12913;

pub(super) struct VtDecoder {
    session: Ref,
    format: Ref,
    /// Boxed so the callback's pointer to it stays put.
    output: Box<Mutex<Output>>,
    /// A software decoder takes the stream over if this one refuses it:
    /// a stopped decoder, or a run of packets that don't decode, is an
    /// error rather than skipped.
    strict: bool,
    /// Packets in a row that didn't decode.
    refused: u32,
    codec: Codec,
}

// The session and format description are CF objects any thread may use;
// the decoder is used by one thread at a time.
unsafe impl Send for VtDecoder {}

impl VtDecoder {
    /// `strict`: a software decoder takes the stream over if this one
    /// refuses it.
    pub(super) fn new(params: &CodecParameters, strict: bool) -> Result<Self, VideoError> {
        let lib = lib().ok_or_else(|| VideoError::Unsupported("no VideoToolbox".into()))?;
        let codec = match params.codec_id.as_str() {
            "h264" => Codec::H264,
            "av1" => Codec::Av1,
            "vp9" => Codec::Vp9,
            _ => Codec::Hevc,
        };
        let format = match codec {
            Codec::H264 | Codec::Hevc => unsafe { parameter_set_format(lib, codec, params)? },
            Codec::Av1 => {
                // (No software AV1 decoder in VideoToolbox: where the
                // machine has no hardware one, there's none.)
                let hardware = lib
                    .hardware_decodes
                    .is_some_and(|f| unsafe { f(CODEC_AV1) } != 0);
                if !hardware {
                    return Err(VideoError::Unsupported(
                        "no AV1 decoder in this machine's media engine (Apple's M3, A17 Pro \
                         and later have one)"
                            .into(),
                    ));
                }
                let record = records::av1c(&params.extradata).ok_or_else(|| {
                    VideoError::Unsupported("AV1 without its configuration record (av1C)".into())
                })?;
                let size = sized(params)?;
                unsafe { atom_format(lib, CODEC_AV1, size, c"av1C", record) }
                    .map_err(|st| undescribed("AV1", st))?
            }
            Codec::Vp9 => {
                // The system's VP9 decoder isn't registered until asked
                // for, once a process.
                static ASKED: OnceLock<()> = OnceLock::new();
                if let Some(register) = lib.register_supplemental {
                    ASKED.get_or_init(|| unsafe { register(CODEC_VP9) });
                }
                let size = sized(params)?;
                let record = records::vpcc(params);
                unsafe { atom_format(lib, CODEC_VP9, size, c"vpcC", &record) }
                    .map_err(|st| undescribed("VP9", st))?
            }
        };
        let output: Box<Mutex<Output>> = Box::default();
        let null = std::ptr::null_mut();
        let session = unsafe {
            let record = CallbackRecord {
                callback: on_output,
                refcon: &*output as *const Mutex<Output> as Ref,
            };
            let create = |pixels: i32| {
                let attrs = destination_attributes(lib, pixels);
                let mut session: Ref = null;
                let st = (lib.session_create)(null, format, null, attrs, &record, &mut session);
                CFRelease(attrs);
                (st, session)
            };
            // A stream of more than 8 bits at 10; where the decoder won't
            // give that, at 8 as any other.
            let pixels = output_format(params);
            let (mut st, mut session) = create(pixels);
            if pixels != FORMAT_420V && (st != 0 || session.is_null()) {
                (st, session) = create(FORMAT_420V);
            }
            if st != 0 || session.is_null() {
                CFRelease(format);
                // -12906 kVTCouldNotFindVideoDecoderErr, -12911
                // kVTVideoDecoderMalfunctionErr, -12210 ...: no decoder
                // for this stream here.
                return Err(VideoError::Unsupported(format!(
                    "VideoToolbox can't decode this stream (OSStatus {st})"
                )));
            }
            session
        };
        Ok(Self {
            session,
            format,
            output,
            strict,
            refused: 0,
            codec,
        })
    }

    /// Wait for what VideoToolbox still holds.
    fn finish(&mut self) {
        if let Some(lib) = lib() {
            unsafe {
                (lib.finish_delayed)(self.session);
                (lib.wait)(self.session);
            }
        }
    }
}

/// A format description CoreMedia wouldn't make of a record: another
/// decoder may take the stream.
fn undescribed(codec: &str, st: i32) -> VideoError {
    VideoError::Unsupported(format!(
        "VideoToolbox won't describe this {codec} stream (CMVideoFormatDescriptionCreate: \
         OSStatus {st})"
    ))
}

/// The size a track says, which a format description of a record
/// (rather than parameter sets) needs.
fn sized(params: &CodecParameters) -> Result<(u32, u32), VideoError> {
    match (params.width, params.height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => Ok((w, h)),
        _ => Err(VideoError::Decode("a video track without its size".into())),
    }
}

/// An H.264 or HEVC format description from the parameter sets of the
/// track's `avcC`/`hvcC` record.
unsafe fn parameter_set_format(
    lib: &Lib,
    codec: Codec,
    params: &CodecParameters,
) -> Result<Ref, VideoError> {
    let (sets, len_size) = match codec {
        Codec::H264 => parse_avcc(&params.extradata),
        _ => parse_hvcc(&params.extradata),
    }
    .ok_or_else(|| {
        VideoError::Unsupported(
            "H.264/HEVC without its configuration record (an Annex B stream)".into(),
        )
    })?;
    if sets.len() < 2 {
        return Err(VideoError::Decode("no parameter sets".into()));
    }
    let ptrs: Vec<*const u8> = sets.iter().map(|s| s.as_ptr()).collect();
    let sizes: Vec<usize> = sets.iter().map(|s| s.len()).collect();
    let null = std::ptr::null_mut();
    let mut format: Ref = null;
    let st = unsafe {
        match codec {
            Codec::H264 => (lib.create_h264)(
                null,
                ptrs.len(),
                ptrs.as_ptr(),
                sizes.as_ptr(),
                len_size,
                &mut format,
            ),
            _ => (lib.create_hevc)(
                null,
                ptrs.len(),
                ptrs.as_ptr(),
                sizes.as_ptr(),
                len_size,
                null,
                &mut format,
            ),
        }
    };
    if st != 0 || format.is_null() {
        return Err(VideoError::Decode(format!(
            "CMVideoFormatDescriptionCreate: OSStatus {st}"
        )));
    }
    Ok(format)
}

/// The pixel format the session is asked for: for a stream of more than 8
/// bits (what its pixel format or its configuration record says,
/// [`records::bit_depth`]) the 10-bit biplanar one, `x420` (`xf20` where
/// the stream says it's full range), so an HDR stream is drawn from its 10
/// bits; else NV12 in the video range (`420v`), as it always was.
fn output_format(params: &CodecParameters) -> i32 {
    if records::bit_depth(params) <= 8 {
        FORMAT_420V
    } else if params.color_signal.range == oxideav_core::ColorRange::Full {
        FORMAT_XF20
    } else {
        FORMAT_X420
    }
}

/// The session's output: `pixels` (a Core Video pixel format: NV12 or its
/// 10-bit form), in an `IOSurface` Metal can bind.
unsafe fn destination_attributes(lib: &Lib, pixels: i32) -> Ref {
    unsafe {
        let null = std::ptr::null();
        let format = CFNumberCreate(null, CF_NUMBER_SINT32, &pixels as *const i32 as _);
        let empty = CFDictionaryCreate(
            null,
            std::ptr::null(),
            std::ptr::null(),
            0,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        );
        let keys = [
            lib.format_key as CfRef,
            lib.io_surface_key as CfRef,
            lib.metal_key as CfRef,
        ];
        let values = [format, empty, kCFBooleanTrue];
        let dict = CFDictionaryCreate(
            null,
            keys.as_ptr(),
            values.as_ptr(),
            keys.len() as isize,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        );
        CFRelease(format);
        CFRelease(empty);
        dict as Ref
    }
}

/// The decompression output callback: keep the buffer as an image of its
/// surface.
unsafe extern "C" fn on_output(
    refcon: Ref,
    _frame: Ref,
    status: i32,
    _flags: u32,
    buffer: Ref,
    pts: CmTime,
    _duration: CmTime,
) {
    let output = unsafe { &*(refcon as *const Mutex<Output>) };
    let mut out = output.lock().unwrap_or_else(|e| e.into_inner());
    if status != 0 {
        // A frame that didn't decode (bad data): skipped, as players do
        // (unless they come in a run: see `send`).
        out.failed = Some(status);
        return;
    }
    let Some(lib) = lib() else {
        return;
    };
    if buffer.is_null() {
        // A frame dropped by the decoder.
        return;
    }
    let time = if pts.flags & TIME_VALID != 0 && pts.timescale > 0 && pts.value >= 0 {
        Duration::from_nanos(
            (i128::from(pts.value) * 1_000_000_000 / i128::from(pts.timescale)) as u64,
        )
    } else {
        Duration::ZERO
    };
    let image = unsafe {
        let surface = (lib.io_surface)(buffer);
        let Ok(image) = ExternalImage::io_surface(surface) else {
            return;
        };
        // Whether attachment `key` is `value`.
        let is = |key: usize, value: usize| {
            if key == 0 || value == 0 {
                return false;
            }
            let v = (lib.attachment)(buffer, key as Ref, std::ptr::null_mut());
            !v.is_null() && CFEqual(v, value as CfRef) != 0
        };
        // As H.273 code points: PQ 16, HLG 18, BT.2020's primaries 9.
        let transfer = if is(lib.transfer_key, lib.transfer_pq) {
            16
        } else if is(lib.transfer_key, lib.transfer_hlg) {
            18
        } else {
            2
        };
        let primaries = if is(lib.primaries_key, lib.primaries_2020) {
            9
        } else {
            2
        };
        let (transfer, primaries) = super::nv12::transfer_and_primaries(transfer, primaries);
        // The range is the pixel format's (`420v` and `x420` the video
        // range, `xf20` the full one).
        let full = image.yuv_color_space().full_range();
        let image = if is(lib.matrix_key, lib.matrix_709) {
            image.color_space(if full {
                YuvColorSpace::Bt709Full
            } else {
                YuvColorSpace::Bt709Limited
            })
        } else if is(lib.matrix_key, lib.matrix_2020) {
            image.color_space(if full {
                YuvColorSpace::Bt2020Full
            } else {
                YuvColorSpace::Bt2020Limited
            })
        } else {
            image
        };
        CFRetain(buffer);
        let held = buffer as usize;
        image
            .transfer(transfer)
            .primaries(primaries)
            .on_release(move || CFRelease(held as *const c_void))
    };
    out.frames.push(Decoded {
        time,
        image: Arc::new(image),
    });
}

impl FrameDecoder for VtDecoder {
    fn send(&mut self, packet: Coded<'_>) -> Result<(), VideoError> {
        let lib = lib().ok_or_else(|| VideoError::Unsupported("no VideoToolbox".into()))?;
        if packet.data.is_empty() {
            return Ok(());
        }
        let null = std::ptr::null_mut();
        unsafe {
            let mut block: Ref = null;
            let len = packet.data.len();
            // kCMBlockBufferAssureMemoryNowFlag: allocate it now, then copy
            // the packet in (the session may outlive the packet's bytes).
            let st = (lib.block_create)(null, null, len, null, null, 0, len, 1, &mut block);
            if st != 0 || block.is_null() {
                return Err(VideoError::Decode(format!("CMBlockBufferCreate: {st}")));
            }
            (lib.block_replace)(packet.data.as_ptr() as *const c_void, block, 0, len);
            let timing = SampleTiming {
                duration: INVALID_TIME,
                pts: match packet.pts {
                    Some(t) => CmTime {
                        value: t.as_micros().min(i64::MAX as u128) as i64,
                        timescale: 1_000_000,
                        flags: TIME_VALID,
                        epoch: 0,
                    },
                    None => INVALID_TIME,
                },
                dts: INVALID_TIME,
            };
            let mut sample: Ref = null;
            let st = (lib.sample_create)(
                null,
                block,
                self.format,
                1,
                1,
                &timing,
                1,
                &len,
                &mut sample,
            );
            CFRelease(block);
            if st != 0 || sample.is_null() {
                return Err(VideoError::Decode(format!("CMSampleBufferCreate: {st}")));
            }
            let mut info = 0u32;
            let st = (lib.decode)(self.session, sample, DECODE_FLAGS, null, &mut info);
            CFRelease(sample);
            // (Decoded before it returned: the callback has said.)
            let failed = self
                .output
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .failed
                .take();
            if st == INVALID_SESSION {
                return Err(VideoError::Decode("the VideoToolbox session ended".into()));
            }
            // A bad frame (-12909 kVTVideoDecoderBadDataErr) is skipped, as
            // players do; the session goes on. Where a software decoder
            // takes over, a stopped decoder or a run of frames that don't
            // decode is the decoder refusing the stream.
            let status = if st != 0 { Some(st) } else { failed };
            self.refused = if status.is_some() {
                self.refused + 1
            } else {
                0
            };
            if let Some(st) = status
                && self.strict
                && (matches!(st, UNSUPPORTED_DATA | MALFUNCTION | NOT_AVAILABLE_NOW)
                    || self.refused >= REFUSED_RUN)
            {
                let why = if self.refused >= REFUSED_RUN {
                    format!("decoded none of the last {} frames", self.refused)
                } else {
                    "stopped decoding".into()
                };
                return Err(VideoError::Decode(format!(
                    "VideoToolbox {why} (OSStatus {st})"
                )));
            }
        }
        Ok(())
    }

    fn receive(&mut self) -> Vec<Decoded> {
        let mut out = self.output.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut out.frames)
    }

    fn flush(&mut self) -> Result<(), VideoError> {
        self.finish();
        Ok(())
    }

    fn reset(&mut self) -> Result<(), VideoError> {
        self.finish();
        let mut out = self.output.lock().unwrap_or_else(|e| e.into_inner());
        out.frames.clear();
        out.failed = None;
        self.refused = 0;
        Ok(())
    }

    fn reorder_depth(&self) -> usize {
        match self.codec {
            // Decoded in decode order: B-frames come before the reference
            // shown before them.
            Codec::H264 | Codec::Hevc => 4,
            // A temporal unit (a superframe) shows its frame.
            Codec::Av1 | Codec::Vp9 => 0,
        }
    }

    fn name(&self) -> &'static str {
        "VideoToolbox"
    }
}

impl Drop for VtDecoder {
    fn drop(&mut self) {
        if let Some(lib) = lib() {
            unsafe {
                (lib.wait)(self.session);
                (lib.invalidate)(self.session);
                CFRelease(self.session);
                CFRelease(self.format);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxideav_core::{CodecId, ColorRange, PixelFormat};

    /// A stream of more than 8 bits is asked for at 10 (`x420`, or `xf20`
    /// where it says it's full range); an 8-bit one, or one that says
    /// nothing, as NV12 in the video range.
    #[test]
    fn a_ten_bit_stream_is_asked_for_at_ten_bits() {
        let params = |codec: &str, extradata: Vec<u8>, format, range| {
            let mut p = CodecParameters::video(CodecId::new(codec));
            p.extradata = extradata;
            p.pixel_format = format;
            p.color_signal.range = range;
            p
        };
        let code = |c: i32| String::from_utf8_lossy(&c.to_be_bytes()).into_owned();
        let mut hvcc = vec![0u8; 23];
        hvcc[0] = 1;
        hvcc[17] = 0xF8 | 2;
        let limited = ColorRange::Limited;
        for (p, want) in [
            (params("hevc", hvcc.clone(), None, limited), "x420"),
            (params("hevc", hvcc, None, ColorRange::Full), "xf20"),
            (params("av1", vec![0x81, 0, 0x40, 0], None, limited), "x420"),
            (
                params("vp9", vec![], Some(PixelFormat::Yuv420P10Le), limited),
                "x420",
            ),
            (
                params("hevc", vec![], Some(PixelFormat::Yuv420P12Le), limited),
                "x420",
            ),
            (
                params("h264", vec![], Some(PixelFormat::Yuv420P), limited),
                "420v",
            ),
            (
                params("av1", vec![0x81, 0, 0x0c, 0], None, ColorRange::Full),
                "420v",
            ),
            (params("hevc", vec![], None, limited), "420v"),
        ] {
            assert_eq!(
                code(output_format(&p)),
                want,
                "{} {:?}",
                p.codec_id.as_str(),
                p.pixel_format
            );
        }
    }
}
