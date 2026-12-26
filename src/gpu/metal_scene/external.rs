//! External images on Metal: an `IOSurface` bound as a texture per plane
//! (`newTextureWithDescriptor:iosurface:plane:`), no pixel copied. BGRA
//! and RGBA surfaces are one texture; NV12 (the camera's `420f` buffers,
//! VideoToolbox's `420v`) is a luma (`R8Unorm`) and a chroma (`RG8Unorm`)
//! texture, converted by `quad_yuv_fs` (tone mapped too where the image
//! says it's PQ or HLG).
//!
//! Imports are cached by the image's identity, like the image textures, and
//! the images of the last few frames are held, so a buffer isn't handed back
//! to its producer (the camera's pool) while a frame in flight reads it.

use super::*;
use crate::platform::external::YuvConvert;
use crate::render::{ExternalFormat, ExternalImage};
use std::collections::VecDeque;

pub(super) const PIXEL_RG8: u64 = 30;
/// `MTLPixelFormatR16Float` and `RG16Float`: a 10-bit YUV picture's planes,
/// each sample's code.
pub(super) const PIXEL_R16F: u64 = 25;
pub(super) const PIXEL_RG16F: u64 = 65;
/// Frames whose images are held (Metal keeps up to three in flight).
const HELD_FRAMES: usize = 3;

struct Import {
    image: Weak<ExternalImage>,
    textures: Vec<Id>,
    used: u64,
}

/// The executor's imports.
#[derive(Default)]
pub(super) struct Imports {
    map: HashMap<usize, Import>,
    held: VecDeque<Vec<Arc<ExternalImage>>>,
}

impl Imports {
    /// A frame begins: let go of the images of frames long done, and free
    /// the imports of images gone or not drawn lately.
    pub(super) fn begin(&mut self, count: u64, yuv: bool) {
        self.held.push_back(Vec::new());
        while self.held.len() > HELD_FRAMES {
            self.held.pop_front();
        }
        self.map.retain(|_, i| {
            let keep =
                i.image.strong_count() > 0 && count.saturating_sub(i.used) < TEXTURE_KEEP_FRAMES;
            if !keep {
                for &t in &i.textures {
                    unsafe { release(t) };
                }
            }
            keep
        });
        let all = [
            ExternalFormat::Bgra8,
            ExternalFormat::Rgba8,
            ExternalFormat::Nv12,
        ];
        crate::platform::external::note_native(if yuv { &all } else { &all[..2] });
    }

    /// The texture, and for NV12 the chroma texture and its conversion
    /// too, for `image`; `None` if it isn't an `IOSurface` or can't be
    /// bound.
    pub(super) unsafe fn get(
        &mut self,
        device: Id,
        image: &Arc<ExternalImage>,
        count: u64,
        yuv: bool,
    ) -> Option<(Id, Option<(Id, YuvConvert)>)> {
        if image.format() == ExternalFormat::Nv12 && !yuv {
            return None;
        }
        let key = Arc::as_ptr(image) as usize;
        if let Some(i) = self.map.get(&key)
            && !i.image.upgrade().is_some_and(|i| Arc::ptr_eq(&i, image))
        {
            for t in self.map.remove(&key).unwrap().textures {
                unsafe { release(t) };
            }
        }
        let i = self.map.entry(key).or_insert_with(|| Import {
            image: Arc::downgrade(image),
            textures: unsafe { import(device, image) },
            used: count,
        });
        i.used = count;
        if let Some(frame) = self.held.back_mut()
            && !frame.iter().any(|h| Arc::ptr_eq(h, image))
        {
            frame.push(image.clone());
        }
        match i.textures[..] {
            [t] => Some((t, None)),
            [y, uv] => Some((y, Some((uv, image.yuv_color().convert(1.0))))),
            _ => None,
        }
    }

    /// Release every texture (the executor is going away).
    pub(super) fn clear(&mut self) {
        for (_, i) in self.map.drain() {
            for t in i.textures {
                unsafe { release(t) };
            }
        }
        self.held.clear();
    }
}

/// Bind each plane of `image`'s `IOSurface` as a texture (none if it isn't
/// one, or a plane fails).
unsafe fn import(device: Id, image: &ExternalImage) -> Vec<Id> {
    use crate::platform::external::Handle;
    let Handle::IoSurface(surface) = image.handle() else {
        return Vec::new();
    };
    let formats: &[u64] = match image.format() {
        ExternalFormat::Bgra8 | ExternalFormat::Bgrx8 => &[PIXEL_BGRA8],
        ExternalFormat::Rgba8 | ExternalFormat::Rgbx8 => &[PIXEL_RGBA8],
        ExternalFormat::Nv12 => &[PIXEL_R8, PIXEL_RG8],
        _ => return Vec::new(),
    };
    let size = image.buffer_size();
    let mut out = Vec::new();
    unsafe {
        for (plane, &format) in formats.iter().enumerate() {
            let (w, h, _) = image.format().plane_extent(plane, size);
            let desc = send!(Id; class(c"MTLTextureDescriptor"),
                c"texture2DDescriptorWithPixelFormat:width:height:mipmapped:",
                format; u64, w as u64; u64, h as u64; u64, false; bool);
            send!((); desc, c"setUsage:", USAGE_SHADER_READ; u64);
            let tex = send!(Id; device, c"newTextureWithDescriptor:iosurface:plane:",
                desc; Id, *surface; *mut c_void, plane; usize);
            if tex.is_null() {
                for t in out.drain(..) {
                    release(t);
                }
                return out;
            }
            out.push(tex);
        }
    }
    out
}

/// The YUV fragment shader's uniforms: `[nearest, transfer, gamut, 0]`
/// (`YuvColor::hdr`), then the matrix's rows (`YuvColor::rows`).
pub(super) fn yuv_uniforms(nearest: bool, convert: YuvConvert) -> [f32; 16] {
    let mut u = [0.0; 16];
    u[0] = if nearest { 1.0 } else { 0.0 };
    u[1..3].copy_from_slice(&convert.hdr);
    u[4..].copy_from_slice(&convert.rows);
    u
}

/// NV12 from a luma (`.r`) and a chroma (`.rg`: Cb, Cr) texture, turned
/// into RGB by the image's matrix as the CPU converts it
/// (`gl::external::QUAD_YUV_MAIN` in MSL); for a quad of mode 3
/// (`MODE_TEX_PLANAR`: I420, Cb and Cr in planes of their own) Cb from the
/// chroma texture and Cr from the third. A PQ or HLG picture, or one in
/// BT.2020's primaries (`flags.y`, `flags.z`), then goes through `to_sdr`:
/// the steps and constants of `src/platform/external/yuv/hdr.rs`.
pub(super) const MSL_YUV: &str = r#"
struct YuvU { float4 flags; float4 m0; float4 m1; float4 m2; };
// PQ's EOTF, to light in units of SDR white (203 cd/m2), and its inverse.
static float pq_eotf(float e) {
    float p = pow(max(e, 0.0), 0.012683314);
    return pow(max(p - 0.8359375, 0.0) / (18.8515625 - 18.6875 * p), 6.2773946) * 49.261084;
}
static float pq_inverse(float l) {
    float y = pow(max(l / 49.261084, 0.0), 0.15930176);
    return pow((0.8359375 + 18.8515625 * y) / (1.0 + 18.6875 * y), 78.84375);
}
// HLG's inverse OETF, to scene light.
static float hlg_inverse(float e) {
    e = clamp(e, 0.0, 1.0);
    return e <= 0.5 ? e * e / 3.0 : (exp((e - 0.55991073) / 0.17883277) + 0.28466892) / 12.0;
}
static float srgb_decode(float c) {
    return c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4);
}
static float srgb_encode(float c) {
    return c <= 0.0031308 ? c * 12.92 : 1.055 * pow(c, 0.41666667) - 0.055;
}
// R'G'B' (0..1) of a picture in transfer hdr.x (0 SDR, 1 PQ, 2 HLG) and
// primaries hdr.y (1 BT.2020) as sRGB: linear light (HLG through its OOTF
// at 1000 cd/m2), BT.2390's EETF on the brightest channel down to SDR
// white, BT.2020 to BT.709, clipped, encoded.
static float3 to_sdr(float3 e, float2 hdr) {
    bool wide = hdr.y > 0.5;
    float3 l;
    if (hdr.x > 1.5) {
        float3 s = float3(hlg_inverse(e.r), hlg_inverse(e.g), hlg_inverse(e.b));
        float ys = dot(s, wide ? float3(0.2627, 0.678, 0.0593) : float3(0.2126, 0.7152, 0.0722));
        l = s * (4.9261084 * pow(max(ys, 0.0), 0.2));
    } else if (hdr.x > 0.5) {
        l = float3(pq_eotf(e.r), pq_eotf(e.g), pq_eotf(e.b));
    } else {
        l = float3(srgb_decode(e.r), srgb_decode(e.g), srgb_decode(e.b));
    }
    float m = max(l.r, max(l.g, l.b));
    if (hdr.x > 0.5 && m > 0.43269097) {
        float e1 = min(pq_inverse(m) / 0.7518271, 1.0);
        float t = (e1 - 0.65855537) / 0.34144463;
        float t2 = t * t;
        float t3 = t2 * t;
        float e2 = (2.0 * t3 - 3.0 * t2 + 1.0) * 0.65855537 + (t3 - 2.0 * t2 + t) * 0.34144463
                 + (3.0 * t2 - 2.0 * t3) * 0.77237025;
        l *= pq_eotf(e2 * 0.7518271) / m;
    }
    if (wide) {
        l = float3(dot(l, float3(1.660491, -0.5876411, -0.0728499)),
                   dot(l, float3(-0.1245505, 1.1328999, -0.0083494)),
                   dot(l, float3(-0.0181508, -0.1005789, 1.1187297)));
    }
    l = clamp(l, 0.0, 1.0);
    return float3(srgb_encode(l.r), srgb_encode(l.g), srgb_encode(l.b));
}
fragment float4 quad_yuv_fs(QOut in [[stage_in]], texture2d<float> ty [[texture(0)]],
                            texture2d<float> tc [[texture(1)]],
                            texture2d<float> tv [[texture(2)]],
                            constant YuvU& u [[buffer(0)]],
                            constant Clips& k [[buffer(1)]]) {
    float clipped = clipcov(k, in.pos.xy);
    if (in.mode < 0.5) { return quad_box(in, clipped); }
    constexpr sampler lin(filter::linear, address::clamp_to_edge);
    constexpr sampler near(filter::nearest, address::clamp_to_edge);
    float2 uv = clamp(in.p, in.a2.xy, in.a2.zw);
    bool n = u.flags.x > 0.5;
    float y = n ? ty.sample(near, uv).r : ty.sample(lin, uv).r;
    float2 c = n ? tc.sample(near, uv).rg : tc.sample(lin, uv).rg;
    float v = n ? tv.sample(near, uv).r : tv.sample(lin, uv).r;
    float4 yuv = float4(y, c.x, in.mode > 2.5 ? v : c.y, 1.0);
    float3 rgb = clamp(float3(dot(u.m0, yuv), dot(u.m1, yuv), dot(u.m2, yuv)), 0.0, 1.0);
    if (u.flags.y > 0.5 || u.flags.z > 0.5) {
        rgb = to_sdr(rgb, u.flags.yz);
    }
    float4 col = float4(rgb, 1.0) * in.a3;
    float cov = clamp(min(in.a1.x, in.a1.z) + 0.5, 0.0, 1.0)
              * clamp(min(in.a1.y, in.a1.w) + 0.5, 0.0, 1.0);
    return col * min(cov, clipped);
}
"#;
