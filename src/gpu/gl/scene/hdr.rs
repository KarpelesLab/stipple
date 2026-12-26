//! Extended-range frames on OpenGL ES (Android): a window that asked for
//! HDR output, on a display that shows light past SDR white
//! ([`Output`](crate::gpu::ops::Output)), is drawn into half-float targets
//! (`RGBA16F`, the frame's and its layers') holding the colors as an SDR
//! frame's do, the sRGB encoding carried on past 1 for a PQ or HLG
//! picture's highlights, and presented to a window surface of a half-float
//! config (`EGL_EXT_pixel_format_float`) in extended sRGB: scRGB
//! (`EGL_EXT_gl_colorspace_scrgb`), whose values are those encoded ones as
//! they are, or failing that linear scRGB
//! (`EGL_EXT_gl_colorspace_scrgb_linear`), the last pass then decoding the
//! sRGB encoding (carried on past 1) as it copies the frame in. In both,
//! 1 is SDR white.
//!
//! The context draws into such a surface where it was made without a
//! config (`EGL_KHR_no_config_context`, as Android's own renderer does for
//! its wide-color windows): the first extended frame moves it to such a
//! context where it isn't one. Should any piece be missing (an extension,
//! a half-float config that makes a surface on the window, a context that
//! draws into it, half-float targets the context renders to), the window's
//! frames are drawn SDR, as they are without HDR output. A transparent
//! window's are always drawn SDR.

use super::*;

/// `EGL_GL_COLORSPACE_KHR` (`EGL_KHR_gl_colorspace`).
const EGL_GL_COLORSPACE_KHR: EGLint = 0x309D;
/// `EGL_GL_COLORSPACE_SCRGB_EXT`.
const EGL_GL_COLORSPACE_SCRGB_EXT: EGLint = 0x3351;
/// `EGL_GL_COLORSPACE_SCRGB_LINEAR_EXT`.
const EGL_GL_COLORSPACE_SCRGB_LINEAR_EXT: EGLint = 0x3350;
/// `EGL_COLOR_COMPONENT_TYPE_EXT` and its float value
/// (`EGL_EXT_pixel_format_float`).
const EGL_COLOR_COMPONENT_TYPE_EXT: EGLint = 0x3339;
const EGL_COLOR_COMPONENT_TYPE_FLOAT_EXT: EGLint = 0x333B;
/// `EGL_ALPHA_SIZE`.
const EGL_ALPHA_SIZE: EGLint = 0x3021;

/// Which extended sRGB an extended-range window surface is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Space {
    /// scRGB: the frame's encoded values as they are.
    Scrgb,
    /// Linear scRGB: the frame's values decoded as they are copied in.
    ScrgbLinear,
}

impl Space {
    fn attrib(self) -> EGLint {
        match self {
            Space::Scrgb => EGL_GL_COLORSPACE_SCRGB_EXT,
            Space::ScrgbLinear => EGL_GL_COLORSPACE_SCRGB_LINEAR_EXT,
        }
    }
}

/// The extended sRGB an EGL display of extensions `exts` makes window
/// surfaces in, if it makes half-float ones in either: scRGB first, which
/// takes the frame as it is.
pub(super) fn pick(exts: &str) -> Option<Space> {
    let has = |name: &str| exts.split(' ').any(|e| e == name);
    if !has("EGL_EXT_pixel_format_float") || !has("EGL_KHR_gl_colorspace") {
        return None;
    }
    if has("EGL_EXT_gl_colorspace_scrgb") {
        Some(Space::Scrgb)
    } else if has("EGL_EXT_gl_colorspace_scrgb_linear") {
        Some(Space::ScrgbLinear)
    } else {
        None
    }
}

/// The attributes choosing the half-float configs of window surfaces.
pub(super) fn config_attribs() -> [EGLint; 15] {
    [
        EGL_SURFACE_TYPE,
        EGL_WINDOW_BIT,
        EGL_RENDERABLE_TYPE,
        EGL_OPENGL_ES2_BIT,
        EGL_COLOR_COMPONENT_TYPE_EXT,
        EGL_COLOR_COMPONENT_TYPE_FLOAT_EXT,
        EGL_RED_SIZE,
        16,
        EGL_GREEN_SIZE,
        16,
        EGL_BLUE_SIZE,
        16,
        EGL_ALPHA_SIZE,
        16,
        EGL_NONE,
    ]
}

/// The attributes of a window surface in `space`.
pub(super) fn surface_attribs(space: Space) -> [EGLint; 3] {
    [EGL_GL_COLORSPACE_KHR, space.attrib(), EGL_NONE]
}

/// Whether `layer`'s frames may be drawn extended-range: an Android
/// window that isn't transparent.
pub(super) fn may_extend(layer: &GpuLayer) -> bool {
    matches!(layer, GpuLayer::Android { alpha: false, .. })
}

/// sRGB's transfer undone, carried on past 1 (and mirrored under 0) as
/// extended sRGB has it: what linear scRGB takes for an encoded value.
pub(super) fn decode(e: f32) -> f32 {
    let a = e.abs();
    let l = if a <= 0.040_45 {
        a / 12.92
    } else {
        ((a + 0.055) / 1.055).powf(2.4)
    };
    l.copysign(e)
}

/// The last pass's program into a linear scRGB surface: the frame (as
/// [`QUAD_MAIN`] samples it, its edges not antialiased) decoded from the
/// sRGB encoding, carried on past 1, on its straight colors.
pub(super) const DECODE_MAIN: &str = "varying vec2 v_p;\n\
varying vec4 v_a1;\n\
varying vec4 v_a2;\n\
varying vec4 v_a3;\n\
varying float v_mode;\n\
uniform sampler2D u_tex;\n\
vec3 decode(vec3 e) {\n\
  vec3 a = abs(e);\n\
  vec3 l = mix(pow((a + 0.055) / 1.055, vec3(2.4)), a / 12.92, step(a, vec3(0.04045)));\n\
  return sign(e) * l;\n\
}\n\
void main() {\n\
  vec4 t = texture2D(u_tex, clamp(v_p, v_a2.xy, v_a2.zw));\n\
  vec3 c = t.a > 0.0 ? decode(t.rgb / t.a) * t.a : vec3(0.0);\n\
  gl_FragColor = vec4(c, t.a);\n\
}\n";

/// What the context has for extended-range frames, once looked at.
#[derive(Clone, Copy, Debug)]
pub(super) struct Extended {
    /// The half-float config the window surfaces are made with.
    config: EGLConfig,
    space: Space,
}

impl State {
    /// What the context has for extended-range frames, looked at the first
    /// time it's asked: the display's extensions, a half-float window
    /// config, half-float targets the context renders to. `None` if any is
    /// missing, from then on.
    unsafe fn extended(&mut self) -> Option<Extended> {
        if let Some(e) = self.hdr {
            return e;
        }
        let found = unsafe { self.look_for_extended() };
        if found.is_none() {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| {
                eprintln!(
                    "stipple: OpenGL ES has no extended-range window surface here; \
                     HDR output is drawn SDR"
                )
            });
        }
        self.hdr = Some(found);
        found
    }

    unsafe fn look_for_extended(&mut self) -> Option<Extended> {
        unsafe {
            if !self.half_float {
                return None;
            }
            let exts = eglQueryString(self.dpy, EGL_EXTENSIONS);
            if exts.is_null() {
                return None;
            }
            let space = pick(&std::ffi::CStr::from_ptr(exts).to_string_lossy())?;
            let attribs = config_attribs();
            let mut config = core::ptr::null_mut();
            let mut n: EGLint = 0;
            if eglChooseConfig(self.dpy, attribs.as_ptr(), &mut config, 1, &mut n) == 0 || n < 1 {
                return None;
            }
            // Half-float targets the context renders into.
            if !self.make_current_offscreen() {
                return None;
            }
            let probe = Target::new(1, 1, true).ok()?;
            probe.delete();
            Some(Extended { config, space })
        }
    }

    /// The window surface `layer`'s next frame goes to, current, and the
    /// extended sRGB it is in (`None`: an SDR one): an extended-range one
    /// where `extended` asks for it and the context has one, else SDR. A
    /// surface of the other kind on the window is let go of first (an
    /// Android window takes one at a time).
    pub(super) unsafe fn surface_for(
        &mut self,
        layer: &GpuLayer,
        key: usize,
        extended: bool,
    ) -> Result<(EGLSurface, Option<Space>), GpuError> {
        unsafe {
            let want = if extended && may_extend(layer) {
                self.extended()
            } else {
                None
            };
            let have = self
                .windows
                .get(&key)
                .map(|&s| (s, self.spaces.get(&key).copied()));
            match have {
                Some((s, space)) if space == want.map(|e| e.space) => return Ok((s, space)),
                Some((s, _)) => self.drop_surface(key, s),
                None => {}
            }
            if let Some(e) = want {
                let attribs = surface_attribs(e.space);
                let s = create_window_surface_with(self.dpy, e.config, layer, attribs.as_ptr());
                if !s.is_null() && eglMakeCurrent(self.dpy, s, s, self.ctx) != 0 {
                    self.windows.insert(key, s);
                    self.spaces.insert(key, e.space);
                    self.swapped.remove(&key);
                    return Ok((s, Some(e.space)));
                }
                let error = eglGetError();
                if !s.is_null() {
                    self.make_current_offscreen();
                    eglDestroySurface(self.dpy, s);
                }
                // Not to be had: SDR from now on.
                self.hdr = Some(None);
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| {
                    eprintln!(
                        "stipple: OpenGL ES can't draw into an extended-range surface \
                         ({error:#x}); HDR output is drawn SDR"
                    )
                });
            }
            let s = self.window_surface(layer);
            if s.is_null() {
                return Err(if alpha::layer_alpha(layer) {
                    alpha::refuse(layer, "no EGL config with alpha")
                } else {
                    GpuError::Unavailable(format!(
                        "no EGL surface on the window: {:#x}",
                        eglGetError()
                    ))
                });
            }
            self.windows.insert(key, s);
            self.swapped.remove(&key);
            Ok((s, None))
        }
    }

    /// Let go of window `key`'s surface `s`.
    pub(super) unsafe fn drop_surface(&mut self, key: usize, s: EGLSurface) {
        unsafe {
            self.windows.remove(&key);
            self.spaces.remove(&key);
            self.swapped.remove(&key);
            self.make_current_offscreen();
            eglDestroySurface(self.dpy, s);
        }
    }

    /// The program of the last pass into a linear scRGB surface, made the
    /// first time one is presented to (`None` if it doesn't build).
    pub(super) unsafe fn decode_program(&mut self) -> Option<&Program> {
        if self.decode.is_none() {
            let built = unsafe { Program::with(QUAD_VS, QUAD_ATTRIBS, DECODE_MAIN, &["u_tex"]) };
            self.decode = Some(built.ok());
        }
        self.decode.as_ref().and_then(Option::as_ref)
    }
}

/// Whether `dpy` makes contexts without a config
/// (`EGL_KHR_no_config_context`) and extended-range window surfaces.
pub(super) unsafe fn display_takes_no_config(dpy: EGLDisplay) -> bool {
    unsafe {
        let exts = eglQueryString(dpy, EGL_EXTENSIONS);
        if exts.is_null() {
            return false;
        }
        let exts = std::ffi::CStr::from_ptr(exts).to_string_lossy();
        exts.split(' ').any(|e| e == "EGL_KHR_no_config_context") && pick(&exts).is_some()
    }
}

/// Whether `state` is to move to a context made without a config for
/// `layer`'s frame: the first extended-range one, where the context isn't
/// one and its display makes one and extended-range surfaces.
pub(super) unsafe fn wants_no_config(state: &State, layer: &GpuLayer, extended: bool) -> bool {
    extended
        && may_extend(layer)
        && !state.no_config
        && state.hdr.is_none()
        && unsafe { display_takes_no_config(state.dpy) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// scRGB is taken over linear scRGB; neither without half-float
    /// configs or the color space attribute.
    #[test]
    fn the_surface_is_scrgb_where_the_display_has_it() {
        let base = "EGL_KHR_gl_colorspace EGL_EXT_pixel_format_float";
        assert_eq!(
            pick(&format!(
                "{base} EGL_EXT_gl_colorspace_scrgb_linear EGL_EXT_gl_colorspace_scrgb"
            )),
            Some(Space::Scrgb)
        );
        assert_eq!(
            pick(&format!("{base} EGL_EXT_gl_colorspace_scrgb_linear")),
            Some(Space::ScrgbLinear)
        );
        assert_eq!(pick(base), None);
        assert_eq!(
            pick("EGL_KHR_gl_colorspace EGL_EXT_gl_colorspace_scrgb"),
            None,
            "no half-float configs"
        );
        assert_eq!(
            pick("EGL_EXT_pixel_format_float EGL_EXT_gl_colorspace_scrgb"),
            None,
            "no color space attribute"
        );
        // Whole names only.
        assert_eq!(
            pick(&format!("{base} EGL_EXT_gl_colorspace_scrgb_linearish")),
            None
        );
    }

    #[test]
    fn half_float_configs_and_surfaces_are_asked_for() {
        let a = config_attribs();
        assert_eq!(
            &a[4..6],
            &[
                EGL_COLOR_COMPONENT_TYPE_EXT,
                EGL_COLOR_COMPONENT_TYPE_FLOAT_EXT
            ]
        );
        assert_eq!(
            &a[6..],
            &[
                EGL_RED_SIZE,
                16,
                EGL_GREEN_SIZE,
                16,
                EGL_BLUE_SIZE,
                16,
                EGL_ALPHA_SIZE,
                16,
                EGL_NONE
            ]
        );
        assert_eq!(surface_attribs(Space::Scrgb), [0x309D, 0x3351, EGL_NONE]);
        assert_eq!(
            surface_attribs(Space::ScrgbLinear),
            [0x309D, 0x3350, EGL_NONE]
        );
    }

    /// Only opaque Android windows are drawn extended-range.
    #[test]
    fn only_opaque_android_windows_extend() {
        let android = |alpha| GpuLayer::Android {
            window: core::ptr::null_mut(),
            size: (10, 10),
            content: [0, 0, 10, 10],
            margin: [0; 4],
            alpha,
        };
        assert!(may_extend(&android(false)));
        assert!(!may_extend(&android(true)));
        assert!(!may_extend(&GpuLayer::X11 {
            window: 1,
            alpha: false
        }));
    }

    /// The decode is sRGB's EOTF, carried on past 1 and mirrored under 0.
    #[test]
    fn the_decode_is_extended_srgb() {
        assert_eq!(decode(0.0), 0.0);
        assert!((decode(1.0) - 1.0).abs() < 1e-6);
        assert!((decode(0.5) - 0.214_041).abs() < 1e-5);
        assert!((decode(0.04) - 0.04 / 12.92).abs() < 1e-9);
        // Past 1, the curve goes on: extended sRGB's 2.0 is about 4.95.
        assert!((decode(2.0) - ((2.055f32) / 1.055).powf(2.4)).abs() < 1e-5);
        assert!(decode(2.0) > 4.9);
        assert_eq!(decode(-0.5), -decode(0.5));
    }
}
