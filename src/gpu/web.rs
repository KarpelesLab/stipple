//! The web executor: the lowered frame crosses into the page as a compact
//! binary op buffer, which `web/gpu.js` draws with WGSL shaders on WebGPU or
//! GLSL ES 3.0 on WebGL2, straight into the app's canvas.
//!
//! Everything that is geometry is done here, once, in Rust: each draw comes
//! with its vertices, already in device pixels (path fills as fan
//! triangles; boxes and image quads batched, `super::batch`, each batch one
//! draw), so the page only uploads them and replays the draws. Images are
//! textures the page keeps by id: an image is uploaded the first time it is
//! drawn (keyed by its `Arc<Pixmap>`'s identity, as the other executors key
//! theirs) and freed once it is dropped or hasn't been drawn for a while.
//! Each glyph atlas page is a texture too, updated with only what changed
//! in it (`gpu_texture_sub`). A YUV picture ([`YuvImage`]) is a texture
//! per plane (`gpu_plane`: `r8unorm` / `R8`, `rg8unorm` / `RG8` for NV12's
//! chroma; `gpu_plane16`: `r16float` / `R16F`, `rg16float` / `RG16F`
//! holding a 10-bit picture's codes), each uploaded again in place when
//! its version moves.
//!
//! The buffer is a run of 32-bit words (`f32` bits where a value is a float):
//!
//! ```text
//! header   width height bg_r bg_g bg_b bg_a flags    (background premultiplied)
//! 2 path   even_odd color[4] bbox[4](i32) n verts[n*4]        (fan triangles)
//! 4 clip   rect[4](i32)                                       (a scissor)
//! 5 clip   n verts[n*4]                         (a convex polygon, as triangles)
//! 6 pop clip
//! 7 layer  opacity
//! 8 pop layer
//! 9 quads  id nearest n verts[n*20]     (a batch; id 0: boxes only, no texture)
//! 10 resampled layer  w h dst[4] nearest
//! 11 external quads   source nearest n verts[n*20]
//! 12 blend mode
//! 13 clip   set[16]                     (rounded clips in force, see below)
//! 14 yuv quads  y cb cr nearest m[12] hdr[3] n verts[n*20]
//! ```
//!
//! YUV quads (14) sample a picture's planes, the textures `y`, `cb` and
//! `cr` (NV12's `cr` is its `cb`, Cb and Cr in its two channels, and a
//! quad's mode says which: `batch::MODE_TEX_PLANAR` for three planes),
//! turned into RGB by the matrix `m`, three rows taking `[y, cb, cr, 1]`
//! as the textures hold them to r, g and b (`YuvColor::rows`); then a PQ
//! or HLG picture, or one in BT.2020's primaries, is tone mapped and
//! mapped to BT.709 by `hdr`, the transfer (0 SDR, 1 PQ, 2 HLG), the gamut
//! flag and the tone curve's source peak in PQ (`YuvColor::hdr`; all 0:
//! drawn as the matrix gives it).
//!
//! A resampled layer (`Scene::draw_offscreen`, a game's low-resolution
//! frame) draws what follows, up to its pop, in its own pixels (`w`×`h` at
//! the top-left of a layer, unclipped by what encloses it), then that part
//! of the layer goes into the device rect `dst`, nearest or bilinear: the
//! frame never leaves the GPU and nothing is uploaded for it.
//!
//! External quads sample a source the page holds (an
//! [`ExternalImage::web_source`](crate::render::ExternalImage::web_source)
//! or the camera's `<video>`: `source` is the page's id of it), taken
//! straight from it each frame: WebGPU imports a `<video>` or `VideoFrame`
//! as a `texture_external`, other sources are copied on the GPU
//! (`copyExternalImageToTexture`); WebGL2 hands it to `texImage2D`.
//!
//! A path or clip vertex is `x y aux_x aux_y`, a quad vertex the five
//! `vec4`s `super::batch` describes (see the shaders in `web/gpu.js`).
//!
//! A rounded clip (13) replaces the rounded clips in force in the target
//! with `set` (`ops::RoundSet`, four `vec4`s), until its pop (6) puts back
//! the set before; every draw into the frame or a layer hands the set to
//! its shader, which covers a pixel by the least of its own coverage and the
//! clips'. A layer starts with none.
//!
//! `flags` bit 0 says the frame is partial ([`Plan::limit`]): it redraws only
//! what changed (its ops are clipped to that) over the last frame, which the
//! page keeps (WebGL2: a drawing buffer that is preserved; WebGPU: a texture
//! of its own, copied into the canvas's each frame). A page that can't keep
//! it (it has no last frame of that size) answers 4, and the frame is drawn
//! whole next time.
//!
//! Bit 1 says the frame is extended-range (HDR output: the app asked, and
//! the page said the canvas shows light past SDR white, see [`headroom`]):
//! WebGPU draws it into `rgba16float` targets, the canvas configured
//! `rgba16float` with `toneMapping: { mode: "extended" }`, holding the
//! colors as an SDR frame's do, the sRGB encoding carried on past 1 for a
//! PQ or HLG picture's highlights, which its YUV quads (14) take to the
//! headroom they carry.

use super::atlas::{AtlasPage, Upload};
use super::batch::{Cmd, QUAD_FLOATS, TexRef};
use super::canvas::rekey;
use super::ops::{Clip, Op, Plan};
use super::renderer::{Api, Executor, GpuError, KeptFrame};
use crate::geometry::ScaleFactor;
use crate::platform::GpuLayer;
use crate::platform::external::HALF_CODE_SCALE;
use crate::render::{Pixmap, YuvImage};
use std::collections::HashMap;
use std::sync::{Arc, Weak};

#[cfg(target_arch = "wasm32")]
mod js {
    #[link(wasm_import_module = "stipple")]
    unsafe extern "C" {
        /// Set up the GPU (`want`: 0 WebGPU then WebGL2, 1 WebGPU, 2 WebGL2).
        /// 0: still setting up (the page asks for a redraw once it's done),
        /// 1: WebGPU, 2: WebGL2, 3: none to be had.
        pub fn gpu_init(want: u32) -> u32;
        /// Upload a `w`×`h` straight-alpha RGBA texture as `id`; 0 if the
        /// device can't take it (too big).
        pub fn gpu_texture(id: u32, ptr: *const u8, w: u32, h: u32) -> u32;
        /// Replace the `w`×`h` pixels at `(x, y)` of texture `id` with the
        /// straight-alpha RGBA at `ptr`; 0 if it can't.
        pub fn gpu_texture_sub(id: u32, ptr: *const u8, x: u32, y: u32, w: u32, h: u32) -> u32;
        /// Make texture `id` a `w`×`h` one of `channels` 8-bit channels
        /// (1: R8, 2: RG8) holding the packed rows at `ptr`, or put them in
        /// it if it is one of that size and kind already; 0 if it can't.
        pub fn gpu_plane(id: u32, ptr: *const u8, w: u32, h: u32, channels: u32) -> u32;
        /// [`gpu_plane`] with `channels` half floats a texel (1: R16F, 2:
        /// RG16F), two bytes each, little-endian: a 10-bit YUV picture's
        /// codes.
        pub fn gpu_plane16(id: u32, ptr: *const u8, w: u32, h: u32, channels: u32) -> u32;
        /// Free texture `id` (0: all of them).
        pub fn gpu_free(id: u32);
        /// Draw a frame: 0 shown, 1 the device was lost, 2 not now (the page
        /// asks for a redraw), 3 the GPU can't draw it, 4 it was partial and
        /// the page holds no last frame to draw it over.
        pub fn gpu_frame(ptr: *const u32, words: usize) -> u32;
        /// The app draws on the CPU again: the page gives the canvas back to
        /// the 2D context on the next CPU frame.
        pub fn gpu_release();
        /// How far past SDR white the canvas shows light (see
        /// [`headroom_of`](super::headroom_of)).
        pub fn gpu_headroom() -> f64;
    }
}

/// Stand-ins off the web, for the tests: every texture uploads, there's
/// no GPU to draw with.
#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::missing_safety_doc)]
mod js {
    pub unsafe fn gpu_texture(_: u32, _: *const u8, _: u32, _: u32) -> u32 {
        1
    }
    pub unsafe fn gpu_texture_sub(_: u32, _: *const u8, _: u32, _: u32, _: u32, _: u32) -> u32 {
        1
    }
    pub unsafe fn gpu_plane(_: u32, _: *const u8, _: u32, _: u32, _: u32) -> u32 {
        1
    }
    pub unsafe fn gpu_plane16(_: u32, _: *const u8, _: u32, _: u32, _: u32) -> u32 {
        1
    }
    pub unsafe fn gpu_free(_: u32) {}
    pub unsafe fn gpu_init(_: u32) -> u32 {
        3
    }
    pub unsafe fn gpu_frame(_: *const u32, _: usize) -> u32 {
        3
    }
    pub unsafe fn gpu_release() {}
    pub unsafe fn gpu_headroom() -> f64 {
        super::SDR_CANVAS
    }
}

/// Free a texture not drawn for this many frames.
const TEXTURE_KEEP_FRAMES: u64 = 120;

const OP_PATH: u32 = 2;
const OP_CLIP_RECT: u32 = 4;
const OP_CLIP_POLY: u32 = 5;
const OP_POP_CLIP: u32 = 6;
const OP_LAYER: u32 = 7;
const OP_POP_LAYER: u32 = 8;
const OP_QUADS: u32 = 9;
const OP_RESAMPLED: u32 = 10;
const OP_QUADS_EXTERNAL: u32 = 11;
/// Followed by the blend mode's number (`ops::blend_index`).
const OP_BLEND: u32 = 12;
/// Followed by the rounded clips in force (`ops::RoundSet`), 16 floats.
const OP_CLIP_ROUND: u32 = 13;
/// A batch of a YUV picture's quads: its planes' textures, nearest, its
/// matrix's rows (12 floats), its HDR parameters (3 floats) and the
/// target's headroom, then the vertices.
const OP_QUADS_YUV: u32 = 14;

/// Header flag: a partial frame, drawn over the last one.
const FLAG_PARTIAL: u32 = 1;
/// Header flag: an extended-range frame (HDR output).
const FLAG_EXTENDED: u32 = 2;

/// What the page says of a canvas that shows no more than SDR white (see
/// [`headroom_of`]).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
const SDR_CANVAS: f64 = -2.0;
/// What it says of one that shows more, by an amount it doesn't know.
const UNKNOWN_HEADROOM: f64 = -1.0;
/// The headroom taken for a canvas that shows light past SDR white by an
/// amount the page doesn't know: twice SDR white, which every display that
/// matches `(dynamic-range: high)` shows.
pub(crate) const ASSUMED_HEADROOM: f32 = 2.0;
/// The most headroom taken, whatever the page says.
const MAX_HEADROOM: f32 = 64.0;

/// The headroom of the canvas from what the page says (`gpu_headroom`):
/// [`SDR_CANVAS`] (or any other negative number, or not a number) where the
/// renderer can't show an extended range (WebGL2, a browser without
/// WebGPU's extended tone mapping) or the display doesn't match
/// `(dynamic-range: high)`; [`UNKNOWN_HEADROOM`] where both can but the
/// page doesn't know by how much, taken as [`ASSUMED_HEADROOM`] now and at
/// most; else the screen's HDR headroom as `ScreenDetailed.headroom`
/// gives it (a base-2 logarithm of its peak over SDR white): that now, and
/// at most no less than the assumed one (it is 0 while nothing on the
/// screen asks for more, and the frame is to be extended-range to ask).
pub(crate) fn headroom_of(said: f64) -> crate::platform::Headroom {
    use crate::platform::Headroom;
    if said == UNKNOWN_HEADROOM {
        return Headroom {
            potential: ASSUMED_HEADROOM,
            current: ASSUMED_HEADROOM,
        };
    }
    if said.is_nan() || said < 0.0 {
        return Headroom::SDR;
    }
    let now = (2f64.powf(said) as f32).clamp(1.0, MAX_HEADROOM);
    Headroom {
        potential: now.max(ASSUMED_HEADROOM),
        current: now,
    }
}

/// The canvas's headroom, as the page says it now (see [`headroom_of`]).
pub(crate) fn headroom() -> crate::platform::Headroom {
    headroom_of(unsafe { js::gpu_headroom() })
}

struct Texture {
    image: Weak<Pixmap>,
    id: u32,
    used: u64,
    bytes: usize,
}

/// A YUV picture's textures in the page, one a plane, each holding the
/// plane as of `versions`.
struct YuvTex {
    image: Weak<YuvImage>,
    ids: Vec<u32>,
    versions: Vec<u64>,
    used: u64,
    bytes: usize,
}

/// An atlas page's texture in the page, holding `version` of it.
struct AtlasTex {
    id: u32,
    side: u32,
    version: u64,
}

/// The web executor: the page's GPU, the textures it holds, and the op
/// buffer, kept from frame to frame.
pub(crate) struct WebExecutor {
    api: Api,
    textures: HashMap<usize, Texture>,
    /// The atlas pages' textures, by page id.
    atlas: HashMap<u64, AtlasTex>,
    /// YUV pictures' planes, by the picture's identity.
    yuvs: HashMap<usize, YuvTex>,
    next_id: u32,
    count: u64,
    uploads: usize,
    buf: Vec<u32>,
    /// Whether the page holds the last frame (the canvas is the one window).
    kept: KeptFrame,
}

impl WebExecutor {
    /// The page's GPU: `api` for one in particular, `None` for WebGPU and
    /// failing that WebGL2. [`GpuError::Pending`] while the page is still
    /// setting it up.
    pub(crate) fn new(api: Option<Api>) -> Result<Self, GpuError> {
        let want = match api {
            None => 0,
            Some(Api::WebGpu) => 1,
            Some(Api::WebGl2) => 2,
            Some(other) => {
                return Err(GpuError::Unavailable(format!(
                    "{} isn't available in a browser",
                    other.name()
                )));
            }
        };
        let api = match unsafe { js::gpu_init(want) } {
            0 => return Err(GpuError::Pending),
            1 => Api::WebGpu,
            2 => Api::WebGl2,
            _ => {
                return Err(GpuError::Unavailable(
                    "the browser has neither WebGPU nor WebGL2 for this canvas".into(),
                ));
            }
        };
        Ok(WebExecutor {
            api,
            textures: HashMap::new(),
            atlas: HashMap::new(),
            yuvs: HashMap::new(),
            next_id: 1,
            count: 0,
            uploads: 0,
            buf: Vec::new(),
            kept: KeptFrame::default(),
        })
    }

    /// The page's id for `image`'s texture, uploading it unless it holds it.
    fn texture(&mut self, image: &Arc<Pixmap>) -> Option<u32> {
        let key = Arc::as_ptr(image) as usize;
        if let Some(t) = self.textures.get_mut(&key) {
            if t.image.upgrade().is_some_and(|i| Arc::ptr_eq(&i, image)) {
                t.used = self.count;
                return Some(t.id);
            }
            // The address was reused by another image.
            unsafe { js::gpu_free(t.id) };
            self.textures.remove(&key);
        }
        let size = image.size();
        if size.width == 0 || size.height == 0 {
            return None;
        }
        let id = self.new_id();
        let ok =
            unsafe { js::gpu_texture(id, image.as_bytes().as_ptr(), size.width, size.height) != 0 };
        if !ok {
            return None;
        }
        self.uploads += 1;
        self.textures.insert(
            key,
            Texture {
                image: Arc::downgrade(image),
                id,
                used: self.count,
                bytes: image.as_bytes().len(),
            },
        );
        Some(id)
    }

    /// The page's ids of `image`'s planes' textures, uploading each plane
    /// it doesn't hold as of the plane's version (in place, the texture
    /// kept); `None` if the page can't take them.
    fn yuv(&mut self, image: &Arc<YuvImage>) -> Option<Vec<u32>> {
        let key = Arc::as_ptr(image) as usize;
        if self
            .yuvs
            .get(&key)
            .is_some_and(|t| !t.image.upgrade().is_some_and(|i| Arc::ptr_eq(&i, image)))
        {
            // The address was reused by another picture.
            for id in self.yuvs.remove(&key).unwrap().ids {
                unsafe { js::gpu_free(id) };
            }
        }
        let planes = image.textures();
        if planes.iter().any(|&(w, h, _)| w == 0 || h == 0) {
            return None;
        }
        if !self.yuvs.contains_key(&key) {
            let ids = planes.iter().map(|_| self.new_id()).collect();
            let per = if image.deep() { 2 } else { 1 };
            let bytes = planes
                .iter()
                .map(|&(w, h, c)| (w * h * c) as usize * per)
                .sum();
            self.yuvs.insert(
                key,
                YuvTex {
                    image: Arc::downgrade(image),
                    ids,
                    versions: vec![u64::MAX; planes.len()],
                    used: self.count,
                    bytes,
                },
            );
        }
        let t = self.yuvs.get_mut(&key).unwrap();
        t.used = self.count;
        let read = image.read();
        // A 10-bit picture's samples go up as half floats of their codes
        // (`r16float` and `R16F` are filterable on WebGPU and WebGL2 alike).
        let half = image.deep();
        for (i, &(w, h, channels)) in planes.iter().enumerate() {
            let v = read.version(i);
            if t.versions[i] == v {
                continue;
            }
            let done = if half {
                let rows = read.packed_half(i);
                unsafe { js::gpu_plane16(t.ids[i], rows.as_ptr(), w, h, channels) }
            } else {
                let rows = read.packed8(i);
                unsafe { js::gpu_plane(t.ids[i], rows.as_ptr(), w, h, channels) }
            };
            if done == 0 {
                // Uploaded again whole the next time.
                t.versions[i] = u64::MAX;
                return None;
            }
            t.versions[i] = v;
            self.uploads += 1;
        }
        Some(t.ids.clone())
    }

    fn new_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.checked_add(1).unwrap_or(1);
        id
    }

    /// Bring the page's atlas textures up to date with `pages`, and free
    /// those of pages gone.
    fn sync_atlas(&mut self, pages: &[AtlasPage]) {
        self.atlas.retain(|id, t| {
            let keep = pages.iter().any(|p| p.id == *id);
            if !keep {
                unsafe { js::gpu_free(t.id) };
            }
            keep
        });
        for p in pages {
            let have = self.atlas.get(&p.id).map(|t| (t.side, t.version));
            match p.upload(have) {
                Upload::Nothing => {}
                Upload::Whole => {
                    if let Some(old) = self.atlas.remove(&p.id) {
                        unsafe { js::gpu_free(old.id) };
                    }
                    let id = self.new_id();
                    let ok = unsafe { js::gpu_texture(id, p.pixels.as_ptr(), p.side, p.side) != 0 };
                    if ok {
                        self.uploads += 1;
                        let (side, version) = (p.side, p.version);
                        self.atlas.insert(p.id, AtlasTex { id, side, version });
                    }
                }
                Upload::Region(r) => {
                    let t = self.atlas.get_mut(&p.id).unwrap();
                    let bytes = p.region(r);
                    let (w, h) = (r[2] - r[0], r[3] - r[1]);
                    let ok =
                        unsafe { js::gpu_texture_sub(t.id, bytes.as_ptr(), r[0], r[1], w, h) != 0 };
                    if ok {
                        t.version = p.version;
                        self.uploads += 1;
                    }
                }
            }
        }
    }

    /// Update the textures `plan` changed in places (canvases kept as
    /// textures), a rectangle at a time.
    fn update_textures(&mut self, plan: &Plan) {
        for u in &plan.updates {
            let Some(t) = rekey(&mut self.textures, u, |t| &mut t.image) else {
                continue;
            };
            let id = t.id;
            for &r in &u.rects {
                let rows = u.rows(r);
                unsafe { js::gpu_texture_sub(id, rows.as_ptr(), r[0], r[1], r[2], r[3]) };
            }
        }
    }

    /// Free the textures whose image is gone or wasn't drawn lately.
    fn sweep(&mut self) {
        let count = self.count;
        self.textures.retain(|_, t| {
            let keep =
                t.image.strong_count() > 0 && count.saturating_sub(t.used) < TEXTURE_KEEP_FRAMES;
            if !keep {
                unsafe { js::gpu_free(t.id) };
            }
            keep
        });
        self.yuvs.retain(|_, t| {
            let keep =
                t.image.strong_count() > 0 && count.saturating_sub(t.used) < TEXTURE_KEEP_FRAMES;
            if !keep {
                for &id in &t.ids {
                    unsafe { js::gpu_free(id) };
                }
            }
            keep
        });
        self.count += 1;
    }

    /// Encode `plan` into the op buffer, uploading what it draws.
    fn encode(&mut self, plan: &Plan) {
        let mut buf = std::mem::take(&mut self.buf);
        buf.clear();
        let bg = plan.background;
        let a = bg.a as f32 / 255.0;
        buf.extend([plan.size.width, plan.size.height]);
        push_f(
            &mut buf,
            &[
                bg.r as f32 / 255.0 * a,
                bg.g as f32 / 255.0 * a,
                bg.b as f32 / 255.0 * a,
                a,
            ],
        );
        let partial = if plan.partial.is_some() {
            FLAG_PARTIAL
        } else {
            0
        };
        let extended = if plan.output.extended {
            FLAG_EXTENDED
        } else {
            0
        };
        buf.push(partial | extended);
        self.uploads = 0;
        // The page draws a source it holds straight from it.
        crate::platform::external::note_native(&[crate::render::ExternalFormat::Rgbx8]);
        self.sync_atlas(&plan.atlas);
        for cmd in &plan.cmds {
            let op = match cmd {
                Cmd::Quads(q) => {
                    let n = QUAD_FLOATS;
                    let verts = &plan.quads[q.first as usize * n..(q.first + q.count) as usize * n];
                    if let Some(TexRef::External(e)) = &q.texture
                        && let Some(source) = web_source(e)
                    {
                        buf.push(OP_QUADS_EXTERNAL);
                        buf.push(source);
                        buf.push(u32::from(q.nearest));
                        buf.push(q.count);
                        push_f(&mut buf, verts);
                        continue;
                    }
                    if let Some(TexRef::Yuv(y)) = &q.texture
                        && let Some(ids) = self.yuv(y)
                    {
                        buf.push(OP_QUADS_YUV);
                        buf.extend([ids[0], ids[1], *ids.get(2).unwrap_or(&ids[1])]);
                        buf.push(u32::from(q.nearest));
                        let scale = if y.deep() { HALF_CODE_SCALE } else { 1.0 };
                        // A PQ or HLG picture's highlights at the frame's
                        // headroom (1 on an SDR one).
                        let convert = y.yuv_color().convert(scale).at(plan.output.headroom);
                        push_f(&mut buf, &convert.rows);
                        push_f(&mut buf, &convert.hdr);
                        push_f(&mut buf, &[convert.headroom]);
                        buf.push(q.count);
                        push_f(&mut buf, verts);
                        continue;
                    }
                    let id = match &q.texture {
                        None => 0,
                        Some(TexRef::Image(image)) => self.texture(image).unwrap_or(0),
                        Some(TexRef::Atlas(i)) => plan
                            .atlas
                            .get(*i)
                            .and_then(|p| self.atlas.get(&p.id))
                            .map_or(0, |t| t.id),
                        // No platform buffer to import in a browser: what
                        // pixels it was given (the whole buffer's, as the
                        // quads sample).
                        Some(TexRef::External(e)) => e
                            .buffer_pixmap()
                            .and_then(|p| self.texture(&p))
                            .unwrap_or(0),
                        // Planes the page couldn't take: the picture
                        // converted on the CPU.
                        Some(TexRef::Yuv(y)) => self.texture(&y.to_pixmap()).unwrap_or(0),
                    };
                    buf.push(OP_QUADS);
                    buf.push(id);
                    buf.push(u32::from(q.nearest));
                    buf.push(q.count);
                    push_f(&mut buf, verts);
                    continue;
                }
                Cmd::Op(i) => &plan.ops[*i],
            };
            match op {
                // Batched into `Cmd::Quads`.
                Op::Box { .. } | Op::Image { .. } => {}
                Op::Path {
                    contours,
                    even_odd,
                    color,
                    bbox,
                } => {
                    buf.push(OP_PATH);
                    buf.push(u32::from(*even_odd));
                    push_f(&mut buf, color);
                    buf.extend(bbox.iter().map(|&v| v as u32));
                    push_fans(&mut buf, contours.iter().map(|c| c.as_slice()));
                }
                Op::PushClip(Clip::Rect(r)) => {
                    buf.push(OP_CLIP_RECT);
                    buf.extend(r.iter().map(|&v| v as u32));
                }
                Op::PushClip(Clip::Polygon(pts)) => {
                    buf.push(OP_CLIP_POLY);
                    push_fans(&mut buf, std::iter::once(pts.as_slice()));
                }
                Op::PushClip(Clip::Round(set)) => {
                    buf.push(OP_CLIP_ROUND);
                    push_f(&mut buf, set.as_flattened());
                }
                Op::PopClip => buf.push(OP_POP_CLIP),
                Op::PushLayer { opacity } => {
                    buf.push(OP_LAYER);
                    push_f(&mut buf, &[*opacity]);
                }
                Op::PushResampled(r) => {
                    buf.push(OP_RESAMPLED);
                    buf.extend(r.size);
                    push_f(&mut buf, &r.dst);
                    buf.push(u32::from(r.nearest));
                }
                Op::PopLayer => buf.push(OP_POP_LAYER),
                Op::Blend(mode) => {
                    buf.push(OP_BLEND);
                    buf.push(crate::gpu::ops::blend_index(*mode) as u32);
                }
            }
        }
        self.buf = buf;
    }
}

/// The page's id of the source an external image is, if it's one.
#[cfg(target_arch = "wasm32")]
fn web_source(e: &crate::render::ExternalImage) -> Option<u32> {
    e.web_id()
}

#[cfg(not(target_arch = "wasm32"))]
fn web_source(_: &crate::render::ExternalImage) -> Option<u32> {
    None
}

impl Drop for WebExecutor {
    fn drop(&mut self) {
        unsafe { js::gpu_free(0) };
    }
}

fn push_f(buf: &mut Vec<u32>, values: &[f32]) {
    buf.extend(values.iter().map(|v| v.to_bits()));
}

/// Each polygon as a fan of triangles from its first point, with the vertex
/// count first.
fn push_fans<'a>(buf: &mut Vec<u32>, polys: impl Iterator<Item = &'a [[f32; 2]]> + Clone) {
    let n: usize = polys.clone().map(|p| p.len().saturating_sub(2) * 3).sum();
    buf.push(n as u32);
    for p in polys {
        for i in 1..p.len().saturating_sub(1) {
            for q in [p[0], p[i], p[i + 1]] {
                push_f(buf, &[q[0], q[1], 0.0, 0.0]);
            }
        }
    }
}

impl Executor for WebExecutor {
    fn api(&self) -> Api {
        self.api
    }

    fn read_back(&mut self, _plan: &Plan) -> Result<Pixmap, GpuError> {
        Err(GpuError::Unavailable(
            "in a browser the GPU draws into the canvas only".into(),
        ))
    }

    fn can_present(&self, layer: &GpuLayer) -> bool {
        matches!(layer, GpuLayer::Web)
    }

    fn present(
        &mut self,
        plan: &mut Plan,
        _layer: &GpuLayer,
        _scale: ScaleFactor,
        dirty: Option<[i32; 4]>,
    ) -> Result<(), GpuError> {
        self.update_textures(plan);
        // Only what changed, over the last frame the page keeps.
        self.kept.limit(0, plan, dirty);
        self.encode(plan);
        let status = unsafe { js::gpu_frame(self.buf.as_ptr(), self.buf.len()) };
        self.sweep();
        if status == 0 {
            self.kept
                .presented(0, (plan.size.width, plan.size.height), dirty);
        } else {
            self.kept.forget();
        }
        match status {
            0 => Ok(()),
            1 => Err(GpuError::Lost(format!("the {} device", self.api.name()))),
            2 => Err(GpuError::Pending),
            4 => Err(GpuError::Skipped),
            _ => Err(GpuError::Unavailable(format!(
                "{} couldn't draw the frame",
                self.api.name()
            ))),
        }
    }

    fn uploads(&self) -> usize {
        self.uploads
    }

    fn texture_bytes(&self) -> usize {
        self.textures.values().map(|t| t.bytes).sum::<usize>()
            + self.yuvs.values().map(|t| t.bytes).sum::<usize>()
            + self
                .atlas
                .values()
                .map(|a| a.side as usize * a.side as usize * 4)
                .sum::<usize>()
    }
}

/// The app draws on the CPU again (see [`js::gpu_release`]).
pub(crate) fn release() {
    unsafe { js::gpu_release() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fans_cover_each_polygon() {
        let mut buf = Vec::new();
        let square = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        let line = [[0.0, 0.0], [1.0, 1.0]];
        push_fans(&mut buf, [&square[..], &line[..]].into_iter());
        assert_eq!(buf[0], 6, "two triangles, the line adds none");
        assert_eq!(buf.len(), 1 + 6 * 4);
        let f = |i: usize| f32::from_bits(buf[1 + i]);
        assert_eq!(
            (f(4), f(5)),
            (4.0, 0.0),
            "the first triangle's second point"
        );
    }

    fn executor() -> WebExecutor {
        WebExecutor {
            api: Api::WebGpu,
            textures: HashMap::new(),
            atlas: HashMap::new(),
            yuvs: HashMap::new(),
            next_id: 1,
            count: 0,
            uploads: 0,
            buf: Vec::new(),
            kept: KeptFrame::default(),
        }
    }

    /// Walk an op buffer as `web/gpu.js` does, returning the ops in it.
    fn walk(buf: &[u32]) -> Vec<u32> {
        let mut ops = Vec::new();
        let mut p = 7;
        while p < buf.len() {
            let op = buf[p];
            ops.push(op);
            p += 1;
            // Fixed words, then (for some) a vertex count and its vertices
            // of so many words.
            let (fixed, verts) = match op {
                OP_PATH => (9, 4),
                OP_CLIP_RECT => (4, 0),
                OP_CLIP_POLY => (0, 4),
                OP_POP_CLIP | OP_POP_LAYER => (0, 0),
                OP_LAYER | OP_BLEND => (1, 0),
                OP_RESAMPLED => (7, 0),
                OP_CLIP_ROUND => (16, 0),
                OP_QUADS | OP_QUADS_EXTERNAL => (2, QUAD_FLOATS),
                OP_QUADS_YUV => (20, QUAD_FLOATS),
                _ => panic!("unknown op {op} at {}", p - 1),
            };
            p += fixed;
            if verts > 0 {
                p += 1 + buf[p] as usize * verts;
            }
        }
        assert_eq!(p, buf.len(), "the last op ends the buffer");
        ops
    }

    #[test]
    fn the_op_buffer_walks_as_the_page_reads_it() {
        let mut ex = executor();
        let mut rasters = super::super::ops::RasterCache::default();
        let bg = crate::render::Color::rgb(1, 2, 3);
        for scene in [
            super::super::corpus::boxes(),
            super::super::corpus::paths(),
            super::super::corpus::layers(),
            super::super::corpus::clipped(),
            super::super::corpus::regions(),
            super::super::corpus::pixel_viewport(),
            super::super::corpus::round_clip(),
            super::super::corpus::nested_round_clips(),
        ] {
            let size = crate::geometry::PhysicalSize::new(320, 240);
            let plan = super::super::ops::plan(&scene, bg, size, &mut rasters);
            ex.encode(&plan);
            assert_eq!(&ex.buf[..2], &[320, 240]);
            let ops = walk(&ex.buf);
            assert_eq!(ops.len(), plan.cmds.len(), "one op per command");
            let count = |op: u32| ops.iter().filter(|&&o| o == op).count();
            assert_eq!(count(OP_LAYER) + count(OP_RESAMPLED), count(OP_POP_LAYER));
            assert_eq!(
                count(OP_CLIP_RECT) + count(OP_CLIP_POLY) + count(OP_CLIP_ROUND),
                count(OP_POP_CLIP)
            );
        }
        // A partial frame says so in its header, and is clipped to its region.
        let mut plan = super::super::ops::plan(
            &super::super::corpus::boxes(),
            bg,
            crate::geometry::PhysicalSize::new(320, 240),
            &mut rasters,
        );
        ex.encode(&plan);
        assert_eq!(ex.buf[6], 0, "a whole frame");
        plan.limit([10, 10, 50, 40]);
        ex.encode(&plan);
        assert_eq!(ex.buf[6], FLAG_PARTIAL);
        let ops = walk(&ex.buf);
        assert_eq!(ops[0], OP_CLIP_RECT);
        assert_eq!(&ex.buf[8..12], &[10, 10, 50, 40]);
        assert_eq!(*ops.last().unwrap(), OP_POP_CLIP);
        // An image is uploaded once while it lives, and freed after.
        let scene = super::super::corpus::images();
        let plan = super::super::ops::plan(
            &scene,
            bg,
            crate::geometry::PhysicalSize::new(160, 120),
            &mut rasters,
        );
        ex.encode(&plan);
        assert_eq!(ex.uploads(), 1);
        ex.sweep();
        ex.encode(&plan);
        assert_eq!(ex.uploads(), 0, "the same image, the same texture");
        // A batch of quads: its texture's id, then its vertices.
        let at = 7;
        assert_eq!(ex.buf[at], OP_QUADS, "{:?}", &ex.buf[..12]);
        assert!(ex.buf[at + 1] > 0);
        drop(plan);
        drop(scene);
        ex.sweep();
        assert!(
            ex.textures.is_empty(),
            "the image is gone: so is its texture"
        );
    }

    /// A YUV picture is a texture per plane, its planes' ids and its
    /// matrix in the op; a plane is uploaded again (in place) only when its
    /// version moved, and the textures go with the picture.
    #[test]
    fn a_yuv_picture_uploads_only_the_planes_that_changed() {
        use crate::render::external::YuvColorSpace;
        use crate::render::{YuvFormat, YuvImage};
        let mut ex = executor();
        let mut rasters = super::super::ops::RasterCache::default();
        let bg = crate::render::Color::rgb(1, 2, 3);
        let size = crate::geometry::PhysicalSize::new(64, 48);
        for (format, planes) in [(YuvFormat::I420, 3), (YuvFormat::Nv12, 2)] {
            let image = Arc::new(
                YuvImage::new(format, crate::geometry::PhysicalSize::new(9, 7))
                    .color_space(YuvColorSpace::Bt709Limited),
            );
            let mut scene = crate::render::Scene::new(crate::geometry::Size::new(64.0, 48.0));
            let dst = crate::geometry::Rect::from_xywh(4.0, 4.0, 36.0, 28.0);
            scene.draw_yuv_image(dst, &image);
            let plan = super::super::ops::plan(&scene, bg, size, &mut rasters);
            ex.encode(&plan);
            assert_eq!(walk(&ex.buf), [OP_QUADS_YUV]);
            assert_eq!(ex.uploads(), planes, "{format:?}: every plane at first");
            let ids = ex.buf[8..11].to_vec();
            assert!(ids.iter().all(|&id| id > 0));
            assert_eq!(ids[1] == ids[2], planes == 2, "NV12's Cr is in its chroma");
            let m: Vec<f32> = ex.buf[12..24].iter().map(|&w| f32::from_bits(w)).collect();
            assert_eq!(m, YuvColorSpace::Bt709Limited.rows());
            let hdr: Vec<f32> = ex.buf[24..27].iter().map(|&w| f32::from_bits(w)).collect();
            assert_eq!(hdr, [0.0; 3], "SDR, BT.709: drawn as the matrix gives it");
            ex.sweep();
            ex.encode(&plan);
            assert_eq!(ex.uploads(), 0, "unchanged: nothing uploaded");
            image.write_plane(0, &[200; 9 * 7], 9).unwrap();
            ex.encode(&plan);
            assert_eq!(ex.uploads(), 1, "the luma alone");
            assert_eq!(ex.buf[8..11], ids, "the same textures, updated");
            ex.sweep();
            drop(plan);
            drop(scene);
            drop(image);
            ex.sweep();
            assert!(
                ex.yuvs.is_empty(),
                "the picture is gone: so are its textures"
            );
        }
    }

    /// A 10-bit HDR picture's planes go up as half floats, its matrix in
    /// the op at their scale (a code over 1020), then its transfer, gamut
    /// flag and source peak: PQ, BT.2020, its 600 cd/m² in PQ.
    #[test]
    fn a_ten_bit_hdr_picture_carries_its_scale_and_tone_mapping() {
        use crate::platform::external::YuvColor;
        use crate::render::external::{YuvColorSpace, YuvPrimaries, YuvTransfer};
        use crate::render::{YuvFormat, YuvImage};
        let mut ex = executor();
        let mut rasters = super::super::ops::RasterCache::default();
        let bg = crate::render::Color::rgb(1, 2, 3);
        let image = Arc::new(
            YuvImage::new(YuvFormat::P010, crate::geometry::PhysicalSize::new(9, 7))
                .color_space(YuvColorSpace::Bt2020Limited)
                .transfer(YuvTransfer::Pq)
                .primaries(YuvPrimaries::Bt2020)
                .peak_luminance(600),
        );
        let mut scene = crate::render::Scene::new(crate::geometry::Size::new(64.0, 48.0));
        scene.draw_yuv_image(
            crate::geometry::Rect::from_xywh(4.0, 4.0, 36.0, 28.0),
            &image,
        );
        let size = crate::geometry::PhysicalSize::new(64, 48);
        let plan = super::super::ops::plan(&scene, bg, size, &mut rasters);
        ex.encode(&plan);
        assert_eq!(walk(&ex.buf), [OP_QUADS_YUV]);
        assert_eq!(ex.uploads(), 2);
        assert_eq!(
            ex.yuvs.values().next().unwrap().bytes,
            (9 * 7 + 5 * 4 * 2) * 2
        );
        let f = |r: std::ops::Range<usize>| -> Vec<f32> {
            ex.buf[r].iter().map(|&w| f32::from_bits(w)).collect()
        };
        let want = YuvColor::from(YuvColorSpace::Bt2020Limited).rows(HALF_CODE_SCALE);
        assert_eq!(f(12..24), want);
        let peak = crate::platform::external::hdr::source_peak(YuvTransfer::Pq, 600);
        assert_eq!(f(24..27), [1.0, 1.0, peak], "PQ, BT.2020, 600 cd/m²");
        assert_eq!(f(27..28), [1.0], "an SDR canvas's headroom");
        assert!((0.69..0.70).contains(&peak), "{peak}");
    }

    /// An extended-range frame says so in its header, and its YUV quads
    /// carry its headroom.
    #[test]
    fn an_extended_frame_is_flagged_and_its_pictures_carry_the_headroom() {
        use crate::render::external::{YuvColorSpace, YuvTransfer};
        use crate::render::{YuvFormat, YuvImage};
        let mut ex = executor();
        let mut rasters = super::super::ops::RasterCache::default();
        let bg = crate::render::Color::rgb(1, 2, 3);
        let image = Arc::new(
            YuvImage::new(YuvFormat::P010, crate::geometry::PhysicalSize::new(9, 7))
                .color_space(YuvColorSpace::Bt2020Limited)
                .transfer(YuvTransfer::Pq),
        );
        let mut scene = crate::render::Scene::new(crate::geometry::Size::new(64.0, 48.0));
        scene.draw_yuv_image(
            crate::geometry::Rect::from_xywh(4.0, 4.0, 36.0, 28.0),
            &image,
        );
        let size = crate::geometry::PhysicalSize::new(64, 48);
        let mut plan = super::super::ops::plan(&scene, bg, size, &mut rasters);
        ex.encode(&plan);
        assert_eq!(ex.buf[6], 0, "an SDR frame");
        let headroom = crate::platform::Headroom {
            potential: 4.0,
            current: 3.0,
        };
        plan.output = super::super::ops::Output::of(true, headroom);
        ex.encode(&plan);
        assert_eq!(ex.buf[6], FLAG_EXTENDED);
        assert_eq!(walk(&ex.buf), [OP_QUADS_YUV]);
        assert_eq!(f32::from_bits(ex.buf[27]), 3.0, "the headroom now");
    }

    /// What the page says of the canvas, as a headroom: SDR where it can't
    /// show more, the assumed one where it can by an amount it doesn't
    /// know, else the screen's (a base-2 logarithm) now, and at most no
    /// less than the assumed one.
    #[test]
    fn the_page_says_the_headroom() {
        use crate::platform::Headroom;
        assert_eq!(headroom_of(SDR_CANVAS), Headroom::SDR);
        assert_eq!(headroom_of(-0.5), Headroom::SDR);
        assert_eq!(headroom_of(f64::NAN), Headroom::SDR);
        assert_eq!(
            headroom_of(UNKNOWN_HEADROOM),
            Headroom {
                potential: ASSUMED_HEADROOM,
                current: ASSUMED_HEADROOM
            }
        );
        assert_eq!(
            headroom_of(2.0),
            Headroom {
                potential: 4.0,
                current: 4.0
            }
        );
        assert_eq!(
            headroom_of(0.0),
            Headroom {
                potential: ASSUMED_HEADROOM,
                current: 1.0
            },
            "nothing past SDR white yet: extended, at 1"
        );
        assert_eq!(headroom_of(40.0).current, MAX_HEADROOM);
        // Off the web the stand-in says SDR.
        assert_eq!(headroom(), Headroom::SDR);
        assert!(super::super::ops::Output::of(true, headroom_of(0.0)).extended);
    }

    /// A frame drawn at a resolution of its own (a game's) is a resampled
    /// layer: its size, where it goes and how it's sampled, then what it
    /// draws; after the first frame nothing is uploaded for it.
    #[test]
    fn an_offscreen_scene_is_a_resampled_layer_not_a_bitmap() {
        let mut ex = executor();
        let mut rasters = super::super::ops::RasterCache::default();
        let bg = crate::render::Color::rgb(1, 2, 3);
        let scene = super::super::corpus::pixel_viewport();
        let size = crate::geometry::PhysicalSize::new(160, 120);
        let plan = super::super::ops::plan(&scene, bg, size, &mut rasters);
        ex.encode(&plan);
        let ops = walk(&ex.buf);
        assert!(ops.contains(&OP_RESAMPLED), "{ops:?}");
        let at = ex.buf.iter().position(|&w| w == OP_RESAMPLED).unwrap();
        assert_eq!(&ex.buf[at + 1..at + 3], &[40, 30], "its own pixels");
        assert_eq!(ex.buf[at + 7], 1, "nearest");
        ex.sweep();
        // The next frame: the sprite sheet's texture is kept, the frame
        // isn't uploaded as a bitmap.
        let plan = super::super::ops::plan(&scene, bg, size, &mut rasters);
        ex.encode(&plan);
        assert_eq!(ex.uploads(), 0);
    }
}
