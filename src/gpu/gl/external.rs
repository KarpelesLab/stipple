//! External images on GLES: a `dma-buf` (Linux) through
//! `EGL_EXT_image_dma_buf_import`, an `AHardwareBuffer` (Android) through
//! `EGL_ANDROID_get_native_client_buffer`, each plane an `EGLImage` bound
//! to a texture with `glEGLImageTargetTexture2DOES`. No pixel is copied.
//! NV12 is two textures converted by the YUV program with the image's
//! color space; an Android camera's YUV buffer (`ExternalFormat::Yuv420`,
//! a layout only its driver knows) is one `GL_TEXTURE_EXTERNAL_OES`
//! texture, which converts as it samples (`samplerExternalOES`,
//! `GL_OES_EGL_image_external`), and so is a 10-bit decoder's P010 one
//! (`ExternalFormat::P010`, said to be imported where the system makes P010
//! buffers the GPU samples).
//!
//! A `dma-buf` whose layout the driver samples only as an external texture
//! (`eglQueryDmaBufModifiersEXT` says "external only": NVIDIA's for the
//! linear modifier, a `udmabuf`'s) is imported that way too, an NV12 one
//! as a single image the driver converts with the color space's matrix
//! and range given as hints. Bound to `GL_TEXTURE_2D`, such an image reads
//! as zeros on NVIDIA's driver, with no error.
//!
//! Imports are cached by the image's identity, like the image textures:
//! made the first frame an image is drawn, freed once it's dropped or
//! hasn't been drawn for a while. The images a frame drew are held until
//! the next frame begins, so a producer isn't handed its buffer back while
//! the frame may still be reading it. An image that can't be imported
//! (a format or modifier the driver refuses) is remembered as such and drawn
//! from its pixels read on the CPU.

use super::*;
use crate::platform::external::YuvConvert;
use crate::render::{ExternalFormat, ExternalImage};
use std::collections::HashMap;
use std::ffi::CStr;
use std::sync::{Arc, Weak};

#[link(name = "GLESv2")]
unsafe extern "C" {
    fn glDeleteTextures(n: GLsizei, textures: *const GLuint);
    fn glGetString(name: GLenum) -> *const u8;
}

type EglImage = *mut c_void;
type CreateImage =
    unsafe extern "C" fn(EGLDisplay, EGLContext, EGLenum, *mut c_void, *const EGLint) -> EglImage;
type DestroyImage = unsafe extern "C" fn(EGLDisplay, EglImage) -> EGLBoolean;
type TargetTexture = unsafe extern "C" fn(GLenum, EglImage);
/// `eglQueryDmaBufModifiersEXT`.
#[cfg(target_os = "linux")]
type QueryModifiers = unsafe extern "C" fn(
    EGLDisplay,
    EGLint,
    EGLint,
    *mut u64,
    *mut EGLBoolean,
    *mut EGLint,
) -> EGLBoolean;
#[cfg(target_os = "android")]
type NativeClientBuffer = unsafe extern "C" fn(*const c_void) -> *mut c_void;

#[cfg(target_os = "linux")]
const EGL_LINUX_DMA_BUF_EXT: EGLenum = 0x3270;
#[cfg(target_os = "android")]
const EGL_NATIVE_BUFFER_ANDROID: EGLenum = 0x3140;

/// Images of external images not drawn for this many frames are freed.
const KEEP_FRAMES: u64 = 120;

/// `GL_TEXTURE_EXTERNAL_OES`.
pub(super) const GL_TEXTURE_EXTERNAL_OES: GLenum = 0x8D65;
const GL_EXTENSIONS: GLenum = 0x1F03;
const GL_VENDOR: GLenum = 0x1F00;
/// The row alignment NVIDIA's driver samples a linear `dma-buf` with: it
/// imports any pitch, but samples rows a multiple of 32 bytes apart, so
/// other pitches are drawn from their pixels instead (as on Vulkan).
const NVIDIA_LINEAR_PITCH: u32 = 32;

/// One external image's import: a texture per plane (none if it failed).
struct Import {
    image: Weak<ExternalImage>,
    egl: Vec<EglImage>,
    textures: Vec<GLuint>,
    /// The texture is a `GL_TEXTURE_EXTERNAL_OES` one.
    external: bool,
    used: u64,
}

/// The textures an external image is drawn with.
#[derive(Clone, Copy, Debug)]
pub(super) enum Planes {
    /// One RGBA texture.
    One(GLuint),
    /// Luma and chroma, converted by the YUV program so.
    Yuv(GLuint, GLuint, YuvConvert),
    /// One `GL_TEXTURE_EXTERNAL_OES` texture (converted as it's sampled).
    External(GLuint),
}

/// Whether the current context samples external textures
/// (`GL_OES_EGL_image_external`).
pub(super) unsafe fn has_oes_external() -> bool {
    unsafe {
        let ext = glGetString(GL_EXTENSIONS);
        !ext.is_null()
            && CStr::from_ptr(ext as *const std::ffi::c_char)
                .to_string_lossy()
                .split_ascii_whitespace()
                .any(|e| e == "GL_OES_EGL_image_external")
    }
}

/// The context's imports, and the EGL entry points they need.
pub(super) struct Imports {
    create: Option<CreateImage>,
    destroy: Option<DestroyImage>,
    target: Option<TargetTexture>,
    #[cfg(target_os = "android")]
    client_buffer: Option<NativeClientBuffer>,
    dma_buf: bool,
    /// Which layouts are sampled only as external textures.
    #[cfg(target_os = "linux")]
    query_modifiers: Option<QueryModifiers>,
    /// The external-texture program is built (`has_oes_external`).
    oes: bool,
    /// What a linear plane's pitch must be a multiple of to be sampled as
    /// laid out (1: anything).
    linear_pitch: u32,
    map: HashMap<usize, Import>,
    /// The images the last frame drew, held until the next one.
    held: Vec<Arc<ExternalImage>>,
}

unsafe fn proc_addr<T: Copy>(name: &CStr) -> Option<T> {
    unsafe {
        let p = eglGetProcAddress(name.as_ptr());
        (!p.is_null()).then(|| std::mem::transmute_copy::<*const c_void, T>(&p))
    }
}

impl Imports {
    /// What `dpy` (current, with a context) can import; `oes` if YUV
    /// buffers can be sampled through an external texture.
    pub(super) unsafe fn new(dpy: EGLDisplay, oes: bool) -> Self {
        unsafe {
            let ext = eglQueryString(dpy, EGL_EXTENSIONS);
            let ext = if ext.is_null() {
                String::new()
            } else {
                CStr::from_ptr(ext).to_string_lossy().into_owned()
            };
            let has = |name: &str| ext.split_ascii_whitespace().any(|e| e == name);
            Imports {
                create: proc_addr(c"eglCreateImageKHR"),
                destroy: proc_addr(c"eglDestroyImageKHR"),
                target: proc_addr(c"glEGLImageTargetTexture2DOES"),
                #[cfg(target_os = "android")]
                client_buffer: has("EGL_ANDROID_get_native_client_buffer")
                    .then(|| proc_addr(c"eglGetNativeClientBufferANDROID"))
                    .flatten(),
                dma_buf: cfg!(target_os = "linux") && has("EGL_EXT_image_dma_buf_import"),
                #[cfg(target_os = "linux")]
                query_modifiers: has("EGL_EXT_image_dma_buf_import_modifiers")
                    .then(|| proc_addr(c"eglQueryDmaBufModifiersEXT"))
                    .flatten(),
                oes,
                linear_pitch: {
                    let v = glGetString(GL_VENDOR);
                    if !v.is_null()
                        && CStr::from_ptr(v as *const std::ffi::c_char)
                            .to_bytes()
                            .starts_with(b"NVIDIA")
                    {
                        NVIDIA_LINEAR_PITCH
                    } else {
                        1
                    }
                },
                map: HashMap::new(),
                held: Vec::new(),
            }
        }
    }

    /// The formats imported without a copy.
    pub(super) fn formats(&self) -> &'static [ExternalFormat] {
        if self.create.is_none() || self.target.is_none() {
            return &[];
        }
        #[cfg(target_os = "android")]
        if self.client_buffer.is_some() {
            if self.oes && crate::platform::external::ahb::p010_sampled() {
                return &[
                    ExternalFormat::Rgba8,
                    ExternalFormat::Rgbx8,
                    ExternalFormat::Yuv420,
                    ExternalFormat::P010,
                ];
            }
            if self.oes {
                return &[
                    ExternalFormat::Rgba8,
                    ExternalFormat::Rgbx8,
                    ExternalFormat::Yuv420,
                ];
            }
            return &[ExternalFormat::Rgba8, ExternalFormat::Rgbx8];
        }
        if self.dma_buf {
            &[
                ExternalFormat::Rgba8,
                ExternalFormat::Bgra8,
                ExternalFormat::Rgbx8,
                ExternalFormat::Bgrx8,
                ExternalFormat::Nv12,
            ]
        } else {
            &[]
        }
    }

    /// A frame begins: let go of the images the last one drew, and free the
    /// imports of images gone or not drawn lately.
    pub(super) unsafe fn begin(&mut self, dpy: EGLDisplay, frame: u64) {
        self.held.clear();
        let destroy = self.destroy;
        self.map.retain(|_, i| {
            let keep = i.image.strong_count() > 0 && frame.saturating_sub(i.used) < KEEP_FRAMES;
            if !keep {
                unsafe { free(dpy, destroy, i) };
            }
            keep
        });
        crate::platform::external::note_native(self.formats());
    }

    /// The textures for `image`, imported unless they're cached; `None` if
    /// it can't be imported (draw its pixels instead).
    pub(super) unsafe fn get(
        &mut self,
        dpy: EGLDisplay,
        image: &Arc<ExternalImage>,
        frame: u64,
    ) -> Option<Planes> {
        unsafe {
            let key = Arc::as_ptr(image) as usize;
            if let Some(i) = self.map.get_mut(&key)
                && !i.image.upgrade().is_some_and(|i| Arc::ptr_eq(&i, image))
            {
                // The address was reused by another image.
                let mut old = self.map.remove(&key).unwrap();
                free(dpy, self.destroy, &mut old);
            }
            if !self.map.contains_key(&key) {
                let import = self.import(dpy, image);
                self.map.insert(key, import);
            }
            let i = self.map.get_mut(&key)?;
            i.used = frame;
            if !self.held.iter().any(|h| Arc::ptr_eq(h, image)) {
                self.held.push(image.clone());
            }
            match i.textures[..] {
                [t] if i.external => Some(Planes::External(t)),
                [t] => Some(Planes::One(t)),
                [y, uv] => Some(Planes::Yuv(y, uv, image.yuv_color().convert(1.0))),
                _ => None,
            }
        }
    }

    /// Import `image`: an `EGLImage` and a texture per plane, or nothing.
    unsafe fn import(&self, dpy: EGLDisplay, image: &Arc<ExternalImage>) -> Import {
        let mut import = Import {
            image: Arc::downgrade(image),
            egl: Vec::new(),
            textures: Vec::new(),
            external: false,
            used: 0,
        };
        let (Some(create), Some(target)) = (self.create, self.target) else {
            return import;
        };
        #[cfg(target_os = "linux")]
        if crate::platform::external::modifier_is_linear(image.modifier())
            && image
                .dma_buf_planes()
                .is_some_and(|p| p.iter().any(|&(_, _, s)| s % self.linear_pitch != 0))
        {
            return import;
        }
        // A driver-converted YUV buffer (a camera's, a 10-bit decoder's
        // P010) is sampled as an external texture, as is a dma-buf the
        // driver samples no other way.
        let whole = unsafe { self.external_only(dpy, image) };
        // The driver converts a whole NV12 image with the color space it's
        // told but, on NVIDIA's, always as limited range: a full-range frame
        // is converted on the CPU instead.
        if whole && image.yuv_color_space().full_range() && image.format() == ExternalFormat::Nv12 {
            return import;
        }
        let kind = if image.driver_converted() || whole {
            if !self.oes {
                return import;
            }
            import.external = true;
            GL_TEXTURE_EXTERNAL_OES
        } else {
            GL_TEXTURE_2D
        };
        image.wait_acquire();
        let planes = if import.external {
            1
        } else {
            image.format().planes()
        };
        unsafe {
            for (buffer, target_kind, attribs) in self.sources(image, whole) {
                let egl = create(
                    dpy,
                    std::ptr::null_mut(),
                    target_kind,
                    buffer,
                    attribs.as_ptr(),
                );
                if egl.is_null() {
                    break;
                }
                import.egl.push(egl);
                let mut tex = 0;
                glGenTextures(1, &mut tex);
                glBindTexture(kind, tex);
                glTexParameteri(kind, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
                glTexParameteri(kind, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
                glTexParameteri(kind, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
                glTexParameteri(kind, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
                while glGetError() != 0 {}
                target(kind, egl);
                import.textures.push(tex);
                let failed = glGetError() != 0;
                if kind != GL_TEXTURE_2D {
                    glBindTexture(kind, 0);
                }
                if failed {
                    break;
                }
            }
            if import.textures.len() != planes || import.egl.len() != import.textures.len() {
                free(dpy, self.destroy, &mut import);
            }
        }
        import
    }

    /// Whether `image` is a `dma-buf` the driver samples only as an external
    /// texture: any of its planes' layouts (NV12's as `R8` and `GR88`) said
    /// to be "external only" (`eglQueryDmaBufModifiersEXT`).
    #[allow(unused_variables)]
    unsafe fn external_only(&self, dpy: EGLDisplay, image: &ExternalImage) -> bool {
        #[cfg(target_os = "linux")]
        if let (crate::platform::external::Handle::DmaBuf(_), true, Some(query)) =
            (image.handle(), self.dma_buf, self.query_modifiers)
        {
            let modifier = image.modifier();
            if modifier == crate::platform::external::DRM_FORMAT_MOD_INVALID {
                return false;
            }
            let only = |fourcc: u32| unsafe {
                let mut n = 0;
                if query(
                    dpy,
                    fourcc as EGLint,
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &mut n,
                ) == 0
                    || n <= 0
                {
                    return false;
                }
                let mut mods = vec![0u64; n as usize];
                let mut external = vec![0 as EGLBoolean; n as usize];
                if query(
                    dpy,
                    fourcc as EGLint,
                    n,
                    mods.as_mut_ptr(),
                    external.as_mut_ptr(),
                    &mut n,
                ) == 0
                {
                    return false;
                }
                mods.iter()
                    .zip(&external)
                    .take(n.max(0) as usize)
                    .any(|(&m, &e)| m == modifier && e != 0)
            };
            return image.format().plane_fourccs().iter().any(|&f| only(f));
        }
        false
    }

    /// Each plane's `eglCreateImageKHR` arguments: the client buffer, the
    /// target and the attributes; or, `whole`, one image of all the planes
    /// (sampled as an external texture, converting YUV).
    #[allow(unused_variables)]
    fn sources(
        &self,
        image: &ExternalImage,
        whole: bool,
    ) -> Vec<(*mut c_void, EGLenum, Vec<EGLint>)> {
        use crate::platform::external::Handle;
        match image.handle() {
            #[cfg(target_os = "linux")]
            Handle::DmaBuf(_) if self.dma_buf && whole => {
                let planes = image.dma_buf_planes().unwrap_or_default();
                crate::platform::external::egl_dma_buf_image_attribs(image, &planes)
                    .map(|a| vec![(std::ptr::null_mut(), EGL_LINUX_DMA_BUF_EXT, a)])
                    .unwrap_or_default()
            }
            #[cfg(target_os = "linux")]
            Handle::DmaBuf(_) if self.dma_buf => {
                let fds = image.dma_buf_planes().unwrap_or_default();
                crate::platform::external::plane_imports(image)
                    .into_iter()
                    .zip(fds)
                    .map(|((w, h, code, offset, stride), (fd, _, _))| {
                        let a = crate::platform::external::egl_dma_buf_attribs(
                            w,
                            h,
                            code,
                            fd,
                            offset,
                            stride,
                            image.modifier(),
                        );
                        (std::ptr::null_mut(), EGL_LINUX_DMA_BUF_EXT, a)
                    })
                    .collect()
            }
            #[cfg(target_os = "android")]
            Handle::HardwareBuffer(b) => match self.client_buffer {
                Some(get) => {
                    let buffer = unsafe { get(*b) };
                    if buffer.is_null() {
                        return Vec::new();
                    }
                    const EGL_IMAGE_PRESERVED_KHR: EGLint = 0x30D2;
                    vec![(
                        buffer,
                        EGL_NATIVE_BUFFER_ANDROID,
                        vec![EGL_IMAGE_PRESERVED_KHR, 1, EGL_NONE],
                    )]
                }
                None => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// The context is going away and will free its textures. Only the
    /// display's images need explicit release. A different context may
    /// already be current, so don't issue GL calls here.
    pub(super) unsafe fn clear(&mut self, dpy: EGLDisplay) {
        self.held.clear();
        for (_, mut i) in self.map.drain() {
            i.textures.clear();
            unsafe { free(dpy, self.destroy, &mut i) };
        }
    }
}

unsafe fn free(dpy: EGLDisplay, destroy: Option<DestroyImage>, i: &mut Import) {
    unsafe {
        for t in i.textures.drain(..) {
            glDeleteTextures(1, &t);
        }
        for e in i.egl.drain(..) {
            if let Some(d) = destroy {
                d(dpy, e);
            }
        }
    }
}

/// The YUV program's body: NV12 from a luma (`.r`) and a chroma (`.rg`:
/// Cb, Cr) texture, turned into RGB by the image's matrix (`u_m0`..`u_m2`:
/// rows taking `[y, cb, cr, 1]` to r, g and b), as the CPU converts it. A
/// YUV picture uploaded from memory is in `LUMINANCE` and
/// `LUMINANCE_ALPHA` textures (GLES2 has no red or red-green ones), its
/// chroma in `.ra` (`u_la`), or a 10-bit one's in `R16F` and `RG16F` ones
/// (GLES 3), in `.rg`; a quad of mode 3 (`MODE_TEX_PLANAR`: Cb and Cr in
/// planes of their own) takes its Cr from `u_tex3`. A PQ or HLG picture,
/// or one in BT.2020's primaries (`u_hdr.xyz`: `YuvColor::hdr`, the
/// transfer, the gamut flag and the tone curve's source peak; `u_hdr.w`
/// the target's headroom, `YuvConvert::headroom`; a `vec4` set with
/// `glUniform4f`, which the GL loader has), then goes through `toSdr`: the
/// steps and constants of `src/platform/external/yuv/hdr.rs`.
pub(super) const QUAD_YUV_MAIN: &str = "uniform sampler2D u_tex;\n\
uniform sampler2D u_tex2;\n\
uniform sampler2D u_tex3;\n\
uniform float u_la;\n\
uniform vec4 u_m0;\n\
uniform vec4 u_m1;\n\
uniform vec4 u_m2;\n\
uniform vec4 u_hdr;\n\
// PQ's EOTF, to light in units of SDR white (203 cd/m2), and its inverse.\n\
float pqEotf(float e) {\n\
  float p = pow(max(e, 0.0), 0.012683314);\n\
  return pow(max(p - 0.8359375, 0.0) / (18.8515625 - 18.6875 * p), 6.2773946) * 49.261084;\n\
}\n\
float pqInverse(float l) {\n\
  float y = pow(max(l / 49.261084, 0.0), 0.15930176);\n\
  return pow((0.8359375 + 18.8515625 * y) / (1.0 + 18.6875 * y), 78.84375);\n\
}\n\
float hlgInverse(float e) {\n\
  e = clamp(e, 0.0, 1.0);\n\
  return e <= 0.5 ? e * e / 3.0 : (exp((e - 0.55991073) / 0.17883277) + 0.28466892) / 12.0;\n\
}\n\
float srgbDecode(float c) {\n\
  return c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4);\n\
}\n\
float srgbEncode(float c) {\n\
  return c <= 0.0031308 ? c * 12.92 : 1.055 * pow(c, 0.41666667) - 0.055;\n\
}\n\
vec3 toSdr(vec3 e, vec4 hdr) {\n\
  bool wide = hdr.y > 0.5;\n\
  vec3 l;\n\
  if (hdr.x > 1.5) {\n\
    vec3 s = vec3(hlgInverse(e.r), hlgInverse(e.g), hlgInverse(e.b));\n\
    float ys = dot(s, wide ? vec3(0.2627, 0.678, 0.0593) : vec3(0.2126, 0.7152, 0.0722));\n\
    l = s * (4.9261084 * pow(max(ys, 0.0), 0.2));\n\
  } else if (hdr.x > 0.5) {\n\
    l = vec3(pqEotf(e.r), pqEotf(e.g), pqEotf(e.b));\n\
  } else {\n\
    l = vec3(srgbDecode(e.r), srgbDecode(e.g), srgbDecode(e.b));\n\
  }\n\
  float m = max(l.r, max(l.g, l.b));\n\
  float top = hdr.x > 0.5 ? max(hdr.w, 1.0) : 1.0;\n\
  if (hdr.x > 0.5) {\n\
    float maxLum = (top > 1.0 ? pqInverse(top) : 0.5806889) / hdr.z;\n\
    float ks = 1.5 * maxLum - 0.5;\n\
    float e1 = min(pqInverse(m) / hdr.z, 1.0);\n\
    if (e1 > ks) {\n\
      float t = (e1 - ks) / (1.0 - ks);\n\
      float t2 = t * t;\n\
      float t3 = t2 * t;\n\
      float e2 = (2.0 * t3 - 3.0 * t2 + 1.0) * ks + (t3 - 2.0 * t2 + t) * (1.0 - ks)\n\
               + (3.0 * t2 - 2.0 * t3) * maxLum;\n\
      l *= pqEotf(e2 * hdr.z) / m;\n\
    }\n\
  }\n\
  if (wide) {\n\
    l = vec3(dot(l, vec3(1.660491, -0.5876411, -0.0728499)),\n\
             dot(l, vec3(-0.1245505, 1.1328999, -0.0083494)),\n\
             dot(l, vec3(-0.0181508, -0.1005789, 1.1187297)));\n\
  }\n\
  l = clamp(l, 0.0, top);\n\
  return vec3(srgbEncode(l.r), srgbEncode(l.g), srgbEncode(l.b));\n\
}\n\
void main() {\n\
  float clipped = clipcov();\n\
  if (v_mode < 0.5) {\n\
    gl_FragColor = quadBox(clipped);\n\
  } else {\n\
    vec2 uv = clamp(v_p, v_a2.xy, v_a2.zw);\n\
    vec4 t2 = texture2D(u_tex2, uv);\n\
    vec2 c = u_la > 0.5 ? t2.ra : t2.rg;\n\
    float c3 = texture2D(u_tex3, uv).r;\n\
    vec4 yuv = vec4(texture2D(u_tex, uv).r, c.x, v_mode > 2.5 ? c3 : c.y, 1.0);\n\
    vec3 rgb = clamp(vec3(dot(u_m0, yuv), dot(u_m1, yuv), dot(u_m2, yuv)), 0.0, 1.0);\n\
    if (u_hdr.x > 0.5 || u_hdr.y > 0.5) {\n\
      rgb = toSdr(rgb, u_hdr);\n\
    }\n\
    vec4 t = vec4(rgb, 1.0) * v_a3;\n\
    float cov = clamp(min(v_a1.x, v_a1.z) + 0.5, 0.0, 1.0)\n\
              * clamp(min(v_a1.y, v_a1.w) + 0.5, 0.0, 1.0);\n\
    gl_FragColor = t * min(cov, clipped);\n\
  }\n\
}\n";

/// What the external-texture program needs first.
pub(super) const OES_EXTENSION: &str = "#extension GL_OES_EGL_image_external : require\n";

/// The external-texture program's body: the quad program sampling a
/// `samplerExternalOES` (YUV converted by the driver, opaque; RGBA as it
/// is, straight).
pub(super) const QUAD_EXT_MAIN: &str = "uniform samplerExternalOES u_tex;\n\
void main() {\n\
  float clipped = clipcov();\n\
  if (v_mode < 0.5) {\n\
    gl_FragColor = quadBox(clipped);\n\
  } else {\n\
    vec4 t = texture2D(u_tex, clamp(v_p, v_a2.xy, v_a2.zw));\n\
    if (v_mode < 1.5) { t.rgb *= t.a; }\n\
    t *= v_a3;\n\
    float cov = clamp(min(v_a1.x, v_a1.z) + 0.5, 0.0, 1.0)\n\
              * clamp(min(v_a1.y, v_a1.w) + 0.5, 0.0, 1.0);\n\
    gl_FragColor = t * min(cov, clipped);\n\
  }\n\
}\n";
