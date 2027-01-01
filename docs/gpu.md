# Rendering on the GPU

Stipple renders on the CPU (`SoftwareRenderer`, through `oxideav-raster`)
unless it's built with a GPU backend and the platform's GPU path has met
Phase 6's exit criteria: then `Renderer::Auto` draws on a hardware GPU (see
[The default](#the-default): macOS on Metal, Linux (X11 and Wayland) on Vulkan, and the web).
`stipple::gpu` is that GPU path, behind Cargo features, each linking the
OS's own driver through hand-written FFI:

| Feature | Backend | What it does today |
|---|---|---|
| `mtl` | Metal (macOS, iOS) | Renders whole scenes and presents them straight to the window through a `CAMetalLayer`; `IOSurface` export and import |
| `vk` | Vulkan (Linux, Android) | Renders whole scenes and presents them straight to the window through a swapchain (X11, Android) or as `dma-buf`s (Wayland); `dma-buf` import (Linux) |
| `gl` | OpenGL ES 2 over EGL (Linux, Android) | Renders whole scenes and presents them straight to an EGL window surface (X11, Android) or as `dma-buf`s (Wayland) where there's no Vulkan; `dma-buf` export and import (Linux) |
| `d3d` | Direct3D 11 (Windows) | Renders whole scenes and presents them straight to the window through a flip-model DXGI swap chain (a transparent window's through DirectComposition); shared-handle export and import |
| `gpu` on the web | WebGPU, else WebGL2, through `web/gpu.js` | Renders whole scenes straight into the page's canvas |

## Choosing the renderer

```rust
use stipple::render::Renderer;

let app = app.renderer(Renderer::Gpu);
```

- `Renderer::Software` draws on the CPU.
- `Renderer::Gpu` draws with the platform's GPU API: Metal on macOS and iOS
  (build with `--features stipple/mtl`); on Linux and Android Vulkan
  (`--features stipple/vk`), or OpenGL ES 2 where Vulkan can't be set up
  (`--features stipple/gl`; build with both for the fallback); Direct3D 11 on
  Windows (`--features stipple/d3d`); WebGPU or WebGL2 in a browser
  (`--features stipple/gpu`; see [the web](#the-web)). The frame goes
  straight to the window: into a `CAMetalLayer` over the view on macOS and
  iOS, a Vulkan swapchain or an EGL window surface on X11 and Android,
  `dma-buf`s handed to the compositor through `zwp_linux_dmabuf_v1` on
  Wayland (see [Wayland](#wayland)), a DXGI swap chain on Windows, the canvas
  on the web.
- `Renderer::Auto`, the default, draws on the GPU where its path has met
  Phase 6's exit criteria, in a build with that platform's feature, when the
  device is a hardware GPU and the window takes GPU frames straight: Metal
  on macOS, Vulkan on X11 (not OpenGL ES, nor Wayland, yet), WebGPU or
  WebGL2 in a browser. Everywhere else, on a software GPU (llvmpipe,
  lavapipe, WARP, SwiftShader, a virtual machine's paravirtual device, all
  slower than the CPU renderer), and for headless rendering (`render_once`,
  tests, a window whose frames would be read back) it's the CPU. See
  [The default](#the-default) for what was checked where.

The environment variable `STIPPLE_RENDERER` overrides the app's choice, for
trying an app either way without rebuilding it: `software` (or `cpu`), `gpu`,
`metal`, `vulkan` (or `vk`), `gl`, `d3d11` (or `d3d`), `webgpu`, `webgl2`, or
`auto`. On the web the page's `renderer` option (or `?renderer=` in its URL)
does the same. Stipple says on stderr what it draws with (`stipple: drawing
with Vulkan`), and once a frame has gone straight to a window, that it does
(`stipple: presenting with Vulkan straight to the window`).

```sh
STIPPLE_RENDERER=metal cargo run --release --features mtl --example widgetsdemo
STIPPLE_RENDERER=vulkan cargo run --release --features vk,gl --example widgetsdemo
STIPPLE_RENDERER=gl cargo run --release --features vk,gl --example widgetsdemo
STIPPLE_RENDERER=d3d11 cargo run --release --features d3d --example widgetsdemo
```

Frames fall back to the CPU whenever there's no GPU to draw with:

- the app was built without a GPU backend for this platform, or asks for one
  the platform doesn't have (`STIPPLE_RENDERER=gl` on a Mac);
- there's no device, or setting it up fails (the shaders don't compile, a
  pipeline can't be made);
- the device is lost while the app runs (a command buffer fails, a target
  can't be allocated). That frame is drawn on the CPU and the renderer is set
  up again on the next one; if the device is lost a second time, the app
  stays on the CPU from then on.

A window the GPU can't present to (X11 without libxcb; an EGL without its
XCB platform; a Wayland compositor without `zwp_linux_dmabuf_v1`, or a driver
that can't export a buffer it takes) is still drawn on the GPU: the frame is read back and presented as a
bitmap. With `Renderer::Gpu` on Linux and Android, Vulkan
is tried first and OpenGL ES next, when both are built in.

Each of these is said once on stderr, as is `Renderer::Auto` staying on the
CPU over a software GPU (`stipple: Vulkan draws on llvmpipe (…), a software
GPU slower than the CPU; drawing on the CPU`). When a window falls back, its GPU layer
is taken away and the next frame is presented whole through the window's
ordinary bitmap path. One renderer (device, pipelines, texture and glyph
caches) is shared by every window on the thread.

A renderer set with `App::render_with` (below) takes precedence over both
`App::renderer` and `STIPPLE_RENDERER`.

A transparent window (`App::transparent`) is presented straight too, with
its frame's premultiplied alpha, the target cleared to the theme's
(translucent) background: through a `CAMetalLayer` that isn't opaque, a
Direct3D 11 swap chain made for composition (`DXGI_ALPHA_MODE_PREMULTIPLIED`)
that DirectComposition shows over the window, a Vulkan swapchain with a
premultiplied `compositeAlpha` (or `INHERIT`), an EGL window surface whose
config has alpha, or Wayland `dma-buf`s of a format with alpha. Where the
window's surface can't keep the alpha, that window alone goes through its
bitmap (read back), which does. A window that is opaque after all (asked
to be transparent on X11 with no compositing manager) has its frame drawn
over the background's color at full alpha, as the CPU's frame shows there.
CI compares the frames of OpenGL ES and Vulkan on X11 (under `xcompmgr`
and with no compositing manager) and under sway, and of Direct3D 11 on
WARP, with the CPU's, and requires them; under KWin and mutter it checks
the frames go as `dma-buf`s with alpha; on Android's emulator it compares
both renderers' frames with the CPU's (required too). See
[windows-and-cursors.md](windows-and-cursors.md#translucent-windows) and
[what was checked](windows-and-cursors.md#what-ci-checks).

What the GPU path doesn't do yet: the theme cross-fade (a theme switch is
instant on the GPU), and embedded viewport content given as a `Pixmap` is
drawn as an image uploaded every frame (content given as an external image
is imported without a copy: see [External images](#external-images-without-a-copy)).

## Rendering through `render_with`

`App::render_with` swaps the rasterizer for any `Scene → Pixmap` function.
`stipple::gpu::render_scene_scaled` (the platform's GPU API, read back) is one:

```rust
use stipple::render::{Scene, SoftwareRenderer};

let app = app.render_with(|scene: &Scene, background, scale| {
    stipple::gpu::render_scene_scaled(scene, background, scale).unwrap_or_else(|_| {
        // No GL device: fall back to the CPU.
        SoftwareRenderer::new().background(background).render(scene.clone(), scale)
    })
});
```

The frame is read back into a `Pixmap` and presented through the platform
surface. The `gpuwindow` example does this in a real window on Linux.

(`render_scene(scene, background, font)` is the same at scale 1; its `font` is
no longer used.)

## What is drawn how

The renderer walks the scene's node tree in paint order, as the software
renderer does, and turns it into device-space draw operations:

- **Boxes.** Upright rects and rounded rects, filled or stroked (what
  `fill_rect`, `fill_round_rect` and their strokes draw, so most of a widget
  tree), are shaded analytically: the exact pixel coverage of a sharp box or
  ring, a signed distance for rounded corners.
- **Paths.** Every other solid fill or stroke (curves, `fill_path`,
  `stroke_path` with joins, caps and dashes, rotated boxes) is flattened and
  stroked on the CPU exactly as `oxideav-raster` does it, then filled on the
  GPU by stencil-and-cover: the winding (non-zero or even-odd) is counted in a
  stencil buffer at 4×4 supersampling, and the 16 samples per pixel are
  averaged into the frame.
- **Images.** Bitmaps (`Scene::draw_image`: the controls the OS draws under
  `Theme::native()`, decoded images, SVG rasters) are textured quads with
  bilinear filtering and antialiased edges. Each texture is cached by the
  image's identity, its `Arc<Pixmap>`: an image that stays the same is
  uploaded once and reused every frame, a new `Arc` is uploaded anew, and a
  texture is freed once its image is dropped or hasn't been drawn for 120
  frames. The images stay plain `Pixmap`s, so `Pixmap::from_oxideav_image`,
  `from_video_frame` and `to_video_frame` work as before.
- **Native controls.** Under `Theme::native()` the OS draws each control
  (uxtheme on Windows, AppKit on macOS, UIKit on iOS) into a bitmap, cached
  by control, value, state, light or dark, physical size and scale
  (`platform::native`), and the scene holds that bitmap as an image. The
  same `Arc` comes back every frame the control looks the same, so its
  texture is uploaded once and the GPU frame shows exactly the pixels the
  software path copies. When the system's look or a window's scale
  changes, the bitmaps are dropped and their textures freed on the next
  frame (see [the native theme](native-theme.md#on-the-gpu)).
- **Image regions** (`Scene::draw_image_region`: sprites, tiles) are textured
  quads from the whole bitmap's texture: the region's texture coordinates
  (swapped ends for a flip), kept half a texel inside the region, `GL_NEAREST`
  when sampled nearest, the tint and opacity applied in the shader.
- **Text** is drawn from the scene's own glyph outlines, whatever font set
  them: each glyph is rasterized once on the CPU per size, color, transform and
  sixteenth of a pixel of position, kept across frames (and dropped after 120
  frames unused), packed into the glyph atlas, and drawn as a region of it
  (see [Batching and the glyph atlas](#batching-and-the-glyph-atlas)).
- **Layers.** Transforms are applied to the geometry. A layer with an opacity
  below 1 is drawn into an offscreen target and composited once at that
  opacity, so overlapping content inside it doesn't show through itself.
- **Clips** are scissor rectangles when upright, stencil polygons when rotated.
  A rounded clip (`Scene::push_round_clip`: an element with a radius that
  clips, a picture with rounded corners) is a scissor around it plus an
  analytic clip that every shader drawing into the frame or a layer applies:
  the clip's center, axis, half size and radius go to the shader (a
  uniform, push constants, a constant buffer), and a draw covers a pixel by
  the least of its own coverage and `clamp(0.5 - d, 0, 1)` of the pixel's
  signed distance `d` to the clip (as a rounded box is shaded, and as the
  software renderer intersects a clip's mask with a shape's), so the edge is
  antialiased as the software renderer's is. It turns and scales with a layer (evenly; stretched one way
  it is a stencil polygon). Two are in force at once (the coverage is the
  least of theirs, as the software renderer intersects clips); one that
  clips nothing the others don't is left out, and a third that does is
  drawn on the CPU with what it holds. A layer starts with none, and is
  clipped by those around it when it is composited.
- **Canvases** (`Element::canvas`) in a window's frames are kept as
  textures: rasterized on the CPU once, into exactly the pixels the canvas
  covers, then on each later frame only the frame's damage over it (the
  areas `invalidate_canvas_rect` named, whatever moved over it) is
  rasterized again and uploaded into the texture it already has
  (`replaceRegion`-style sub-uploads: a blit from a buffer on Metal,
  `UpdateSubresource` with a box on Direct3D 11, buffer-to-image copy
  regions on Vulkan, `glTexSubImage2D` on GLES2 and WebGL2, `writeTexture`
  with an origin on WebGPU). A terminal that changes a row a tick uploads a
  row. A canvas that changes over half its area three frames in a row (a
  game drawn into it, one that moves), one drawn rotated or skewed, partly
  off the window, or sharing its id with another canvas is instead drawn
  straight on the GPU: its paint callback runs for the part on screen and
  what it paints is drawn like the rest (a canvas back to changing little
  for ten frames becomes a texture again). A canvas scrolled with
  `scroll_canvas_rect` moves the pixels of its texture and rasterizes only
  what they uncover; a canvas drawn straight draws its glyph runs from the
  glyph atlas. `src/gpu/canvas.rs`.
- **Offscreen scenes** (`Scene::draw_offscreen`: a game's `PixelViewport`
  frame at 320×180, say, scaled up nearest-neighbor) are *resampled
  layers* (`Op::PushResampled`): the scene is lowered in the layer's own
  pixels, drawn into the top-left of a layer target (its scissor starts at
  those pixels, not the enclosing clip, and a partial frame keeps all of
  it), and that part of the target is composited into the destination
  rectangle with the scene's filter, nearest or bilinear. So a pixel-art
  game's frame never leaves the GPU and its sprite sheets stay textures,
  where the software renderer's bitmap of it would be uploaded anew every
  frame. Metal, Vulkan, GLES2, Direct3D 11, WebGPU and WebGL2 execute them
  (the web's op buffer has a resampled-layer op); drawn rotated or flipped,
  or bigger than the frame, the scene is drawn as the software renderer's
  bitmap instead. See [games.md](games.md#on-the-gpu).
- **Blend modes** (`Scene::push_blend`: add, multiply, screen; see
  [canvas.md](canvas.md#blend-modes)) are a state of the plan
  (`Op::Blend`): what follows in the current target is drawn with the mode's
  fixed-function blend state, on premultiplied colors `(source factor,
  destination factor)`: add `(ONE, ONE)`, multiply `(DST_COLOR,
  ONE_MINUS_SRC_ALPHA)` (which leaves the destination's alpha as it is),
  screen `(ONE, ONE_MINUS_SRC_COLOR)`; where an API takes the alpha
  channel's factors apart they are the same ones named for alpha
  (`DST_ALPHA`, `ONE_MINUS_SRC_ALPHA`). No shader changes: GLES2 and WebGL2
  set `glBlendFunc`; Vulkan, Metal and WebGPU have a pipeline per mode for
  the pipelines that draw colors (quads, textured quads, the path resolve,
  external images), source-over's made at start and the others the first
  time a frame draws with the mode; Direct3D 11 has a blend state per mode.
  The frame and every layer start at source-over, and a layer is composited
  with the mode of the target it is drawn into. A change of mode ends a
  batch, so the lowering leaves out a change nothing is drawn after: a
  scope nothing shows of is no op, and scopes of one mode that follow each
  other (two additive particle systems) are one change and back, their
  quads batched together; in a nest, an inner scope's end and the outer
  one's are one change. A layer's changes are its own (it starts at
  source-over and is an op itself), so nothing is merged across one. The
  web's op buffer is encoded from the same commands. A window canvas holding a blend scope is drawn straight into the
  frame instead of through its cached texture (its content has to blend
  with what is under the canvas). An Android hardware buffer that Vulkan
  converts with the driver's own conversion is drawn source-over even in a
  scope.
- Gradients, soft masks, raw `oxideav` image nodes and concave clips (none of
  which Stipple's own widgets make) are rasterized on the CPU for just their
  bounds and drawn as an image.

Everything is blended in premultiplied alpha, source-over outside a blend
scope. The context, shaders, render targets and both caches are kept from
frame to frame.

The lowering (`src/gpu/ops.rs`), the glyph atlas (`src/gpu/atlas.rs`) and
batching (`src/gpu/batch.rs`) are shared; each GPU API is an executor of the
batched operation list (`src/gpu/renderer.rs`): GLES2 in `src/gpu/gl/scene.rs`, Metal
in `src/gpu/metal_scene.rs`, Vulkan in `src/gpu/vk/`, Direct3D 11 in
`src/gpu/d3d/scene.rs`, WebGPU and WebGL2 in `web/gpu.js` (fed by
`src/gpu/web.rs`).

## Redrawing only what changed

A window's frame on the GPU is redrawn only where it changed, the way the
software renderer repaints only the damage. The app's damage for the frame
(the tree diff, the hover and focus overlays, invalidated canvases, all in
logical pixels) becomes one rectangle of physical pixels around all of it, a
pixel wider all round. When the GPU still holds the frame before, the frame
is *limited* to that rectangle (`Plan::limit` in `src/gpu/ops.rs`): every
draw is clipped to it (a scissor, intersected with the frame's own clips),
the background is filled in it in place of the clear, the draws wholly
outside it are dropped before the executor sees them, and the target keeps
the rest of the previous frame (its colors are loaded, only its stencil is
cleared). A hover over one button then costs a few draws of a few thousand
pixels instead of the whole window.

What the GPU still holds is per backend:

| Backend | The previous frame is in | Presented |
|---|---|---|
| Metal | the executor's frame target, copied whole into each drawable (a `CAMetalLayer`'s drawables don't keep their contents, and it has no partial present) | whole |
| Vulkan | the executor's frame target, copied whole into the acquired image | with `VK_KHR_incremental_present` where the driver has it: the changed rectangle |
| GLES on EGL | the executor's frame target, drawn whole into the window surface | with `eglSwapBuffersWithDamageKHR`/`EXT` where EGL has it: the changed rectangle |
| Direct3D 11 | the swap chain's own buffers (flip-sequential keeps them): buffer 0 holds the frame before last, so the change of the last two frames is redrawn; in [scRGB](#hdr-output-in-scrgb), a half-float target the swap chain keeps holds the last frame, redrawn where it changed, and the buffer is decoded again where the last two frames changed | `IDXGISwapChain1::Present1` with the redrawn (or decoded) rectangle as the dirty rectangle |
| WebGPU | a texture of the renderer's own (the canvas's is new each frame), copied into the canvas's | whole |
| WebGL2 | the canvas's drawing buffer, `preserveDrawingBuffer: true` | whole |

The executors that keep a frame target share it between their windows and
their read-backs, so it remembers whose frame it holds (`KeptFrame` in
`src/gpu/renderer.rs`); a swap chain's back buffers are tracked by their
age, with the change of each presented frame logged (`DamageLog`). The
frame is drawn whole whenever that's unknown or not worth it: the first
frame, a resize (a new target or new buffers), an expose or any forced
frame, a frame that failed or was skipped, another window's frame in the
shared target, a back buffer older than the log, damage the app can't
localize (`Damage::Full`), damage over more than 60% of the window, or a
background that isn't opaque (filling the rectangle with it wouldn't
replace what was there). Flip-discard swap chains (the fallback when
flip-sequential can't be made) and drivers without the partial-present
extensions still redraw only the change; they just present whole.

`a_partial_redraw_matches_the_software_renderer` (in `src/gpu/compare.rs`,
on every backend the comparison runs on) draws one frame whole and a second,
different everywhere, only in a rectangle over it, and checks the result
against the software renderer's two frames put together the same way;
`gpucompare.html` does the same on WebGPU and WebGL2 through the canvas, and
`a_window_frame_redraws_only_what_changed` presents to a `CAMetalLayer`.
On an Apple M5 Max the widget window of [How fast](#how-fast) took 1.27 ms
on Metal drawn whole and 0.45 ms with a button's worth (120×40 logical) of
change; with batching and the glyph atlas (below), 0.55 and 0.37 ms. In Chrome on the same machine the work of a hover in the benchmark
app (`tools/bench/run_web.py`, `web_hover`'s `work_ms`) went from about
3.8–4.8 ms to 3.0–4.2 ms on WebGL2 and from 4.8–5.4 ms to 3.1–4.8 ms on
WebGPU; what's left is building the frame on the CPU.

## Batching and the glyph atlas

Boxes and textured quads (images, image regions and sprites, nine-slice
pieces, glyphs, layers composited) are all drawn by one *quad* shader whose
every input is a vertex attribute: a box's rectangle, color, radius and
stroke, or a textured quad's texture coordinates, clamp rectangle, tint and
distances to its antialiased edges, five `vec4`s a vertex (the format is at
the top of `src/gpu/batch.rs`). So the lowered operations, still in paint
order, are batched: a run of boxes and textured quads that samples one
texture (boxes sample none) and isn't interrupted by a path, a clip or a
layer is a single draw call, the quads' vertices one range of the frame's
vertex buffer. Nothing is reordered, so the frame is the same, just drawn
with fewer calls. A batch of boxes alone is drawn by a variant of the shader
without a texture.

A quad is six vertices, 480 bytes, so a few thousand of them are megabytes a
frame. A renderer keeps the vectors of the frame it just drew (operations,
commands, quad vertices) and fills them again for the next, so a steady
frame allocates none of that (a vector over a megabyte of which a frame used
less than a quarter is let go); the Vulkan executor copies the quads'
vertices to its vertex buffer once, straight from the plan. Allocating and
growing them each frame cost more than lowering and batching did: glibc
gives memory of that size back to the system, to be faulted in again the
next frame (`spritedemo --bench`'s 6000 particles took 2.1–2.7 ms a frame so,
1.2–1.3 ms now, [games.md](games.md#particles)).

Glyph rasters go into the **glyph atlas**: square pages of straight-alpha
RGBA, 512 pixels on a side at first, packed on shelves (rows of one height,
filled left to right, freed spans and emptied shelves reused). A full page is
doubled, up to 2048 pixels (every raster stays where it is); then a second
page opens; once both are full, the least recently used rasters (never one
the frame being drawn uses) are evicted to make room. Rasters keep the
transparent pixel their bounds were padded with and are sampled no closer
than half a texel to their edges, so bilinear filtering never reaches a
neighbor. A glyph too big for the atlas (over 256 pixels) is an image of
its own, as before. The pages live on the CPU in the lowering's glyph
cache; each frame carries a snapshot of them, and an executor keeps one
texture per page, uploading a page whole when it first sees it or it has
grown, and otherwise only the area written since the version it has (Metal
blits it in the frame's command buffer, Vulkan copies it from its staging
buffer, GLES uses `glTexSubImage2D`, Direct3D 11 `UpdateSubresource`, the web
`writeTexture` and `texSubImage2D`).

All of a frame's text is then one texture, so text batches with the boxes
around it: the busy widget window (865 boxes and glyphs) is one draw call
where it was 865, the 2000-sprite scene one where it was 2001, and an app's
widget gallery a handful. `stipple::gpu::last_frame_draw_calls()` says how
many the thread's last GPU frame took; the benchmarks report it
(`draw_calls`).

## External images, without a copy

A buffer that lives in another API's memory is drawn as an
`ExternalImage` (`stipple::render::external`): a `dma-buf` (Linux, Android), an `IOSurface`
(macOS, iOS), a DXGI shared handle (Windows), an `AHardwareBuffer`
(Android) or, in a browser, a source the page holds (a `<video>`, a
`VideoFrame`, an `ImageBitmap`, a canvas: `ExternalImage::web_source`), with
its size, format (`Rgba8`, `Bgra8`, their `X` forms; `Nv12`, two-plane YUV
4:2:0; `P010`, NV12 at 10 bits in 16-bit samples' high bits, an
`IOSurface`'s, a DXGI shared texture's (`DXGI_FORMAT_P010`) or an
`AHardwareBuffer`'s (`YCbCr_P010`), not a `dma-buf`'s; and `Yuv420`, the YUV of an Android camera's
`AHardwareBuffer`, laid out as only its driver knows), each plane's offset
and stride and, for a
`dma-buf`, the DRM format modifier. YUV is full range BT.601 (as cameras
deliver) unless the image says otherwise: `ExternalImage::color_space`
takes `YuvColorSpace::{Bt601Full, Bt601Limited, Bt709Full, Bt709Limited,
Bt2020Full, Bt2020Limited}` (video decoders' limited range BT.709; an
`IOSurface` of `420v` or `x420` is `Bt601Limited` by itself), and every converter,
the shaders and the CPU, uses the same 3×4 matrix for it. `Scene::draw_external(rect, &image)` and
`draw_external_region(src, dst, &image, &options)` draw it where a
`Pixmap` would go (rotated, mirrored, faded, as `draw_image_region`); an
embedded viewport shows one with `App::set_viewport_external` /
`AppHandle::set_viewport_external`, and the camera's preview hands its
frames over this way (below), as a video does
([video.md](video.md): VideoToolbox's NV12 `IOSurface`s, P010 ones for a
stream of more than 8 bits; Media Foundation's NV12 and P010 shared
textures; `MediaCodec`'s `AHardwareBuffer`s, P010 ones for an SDR 10-bit
stream; the page's `<video>`).

**A crop.** A buffer may hold more than its picture: a video decoder
aligns its rows and lines (a 1920×1088 buffer for a 1080-line frame) and
says which part shows. `ExternalImage::crop(CropRect::new(x, y,
PhysicalSize::new(w, h)))` gives that part (clipped to the buffer;
`crop_rect()` reads it back); the
image's `size()` is then the crop's (`buffer_size()` is the buffer's), a
region drawn is of the crop, and `pixmap()` is the crop of the buffer's
pixels (`cpu_pixels` still takes the whole buffer's). Every executor still
imports the whole buffer: the walker moves and scales the quads' texture
coordinates into the crop (`gpu/ops.rs`, the same for every executor and
the web), and the sample clamp each quad carries (`gpu/batch.rs`, which
keeps a region's samples half a texel inside it) keeps them inside the
crop too. Half a texel in for RGBA; for YUV, at an edge inside the buffer,
a texel in, so the chroma (a sample for each 2×2 pixels, read between its
samples) is the crop's as well: NV12's planes, which the shaders sample at
one point with the chroma sited between its pixels, and a texel and a half
at the right and bottom edges for an Android `Yuv420` buffer (and a `P010`
`AHardwareBuffer`), which the driver converts (GLES's external texture, Vulkan's sampler YCbCr
conversion at its suggested siting) and may site with the even pixels. It
is what Android's own `GLConsumer` does to a YUV buffer's crop (a texel
in). No shader changed: the clamp was there. The software renderer draws
the crop of the pixels it reads, its filter's taps never leaving the
region. `MediaCodec`'s padded pictures use it ([video.md](video.md)).

Each GPU executor imports the buffer as a texture, cached by the image's
identity as a `Pixmap`'s texture is:

| Handle | Executor | How | Formats |
|---|---|---|---|
| `dma-buf` | GLES (Linux) | `EGL_EXT_image_dma_buf_import`, an `EGLImage` per plane (the modifier echoed), `glEGLImageTargetTexture2DOES`; a layout the driver says it samples only as an external texture (`eglQueryDmaBufModifiersEXT`, NVIDIA's linear one) as a `GL_TEXTURE_EXTERNAL_OES` texture | all; NV12 as an `R8` and a `GR88` plane, converted in the shader, or (external only) as one image the driver converts, its color space and range given as hints (limited range only: NVIDIA's takes full range as limited) |
| `dma-buf` | Vulkan (Linux) | `VK_EXT_external_memory_dma_buf` and `VK_KHR_external_memory_fd`, laid out with `VK_EXT_image_drm_format_modifier` (modifier, offset, pitch), the whole buffer imported into a dedicated allocation per plane; a plane whose rows the driver lays out otherwise (`vkGetImageSubresourceLayout`) is refused | all; NV12 as an `R8` and an `R8G8` image (each at its own offset and pitch), converted by `quad_yuv.frag` |
| `IOSurface` | Metal | `newTextureWithDescriptor:iosurface:plane:`, a texture per plane | BGRA, RGBA, NV12 (`R8Unorm` + `RG8Unorm`, converted in the shader), P010 (`x420`, `xf20`: `R16Unorm` + `RG16Unorm`, the formats Core Video's Metal texture cache makes of those planes, converted in the shader at 10 bits, the matrix scaled for a code times 64 over 65535) |
| DXGI shared handle | Direct3D 11 | `ID3D11Device1::OpenSharedResource1` (NT handle) or `OpenSharedResource`, a view in the texture's format | all; a `DXGI_FORMAT_NV12` texture through an `R8_UNORM` and an `R8G8_UNORM` view, a `DXGI_FORMAT_P010` one through an `R16_UNORM` and an `R16G16_UNORM` view (at 10 bits, the matrix scaled for a code times 64 over 65535; said to be imported only where the device samples P010, `CheckFormatSupport`), converted by `quad_yuv_ps` |
| `AHardwareBuffer` | GLES (Android) | `eglGetNativeClientBufferANDROID`, `EGL_NATIVE_BUFFER_ANDROID` | `R8G8B8A8`, `R8G8B8X8`; `Y8Cb8Cr8_420` (`Yuv420`, the camera's) and `YCbCr_P010` (`P010`, a 10-bit decoder's; said to be imported where the system makes P010 buffers the GPU samples, `AHardwareBuffer_isSupported`) as a `GL_TEXTURE_EXTERNAL_OES` texture, which the driver converts as it samples (`samplerExternalOES`) |
| `AHardwareBuffer` | Vulkan (Android) | `VK_ANDROID_external_memory_android_hardware_buffer`: the buffer's properties (`vkGetAndroidHardwareBufferPropertiesANDROID`), an image of its format (an external format through `VkExternalFormatANDROID` where it has no Vulkan one), its memory imported into a dedicated allocation, cached by buffer | `R8G8B8A8`, `R8G8B8X8` as they are; `Y8Cb8Cr8_420` (`Yuv420`) and `YCbCr_P010` (`P010`; said to be imported where the system makes such buffers and the device converts `VK_FORMAT_G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16`) through a sampler YCbCr conversion with the model, range and chroma siting the driver suggests, its sampler immutable in a set layout (and pipeline) of its own |
| web source | WebGPU | a `<video>` or `VideoFrame` imported each frame (`importExternalTexture`, a `texture_external` sampled by `quad_ext_fs`); an `ImageBitmap` or canvas copied on the GPU (`copyExternalImageToTexture`) | what the browser decodes |
| web source | WebGL2 | `texImage2D` from the source each frame (the browser copies a video on the GPU) | what the browser decodes |

The shaders that convert NV12 (GLES, Vulkan, Direct3D 11, Metal's
`quad_yuv_fs`, and the web's) sample the luma's `.r` and the chroma's `.rg`
(Cb, Cr) and take the image's color space as three rows of a matrix
(uniforms, push constants, the constant buffer), so BT.709 and limited
range cost nothing more. They take a third texture too, for a YUV picture
in memory whose Cb and Cr are planes of their own (below).

On Vulkan a hardware buffer's import (image, memory, view, and its
descriptor set through the conversion) is kept by the buffer, not the
image: the import holds a reference to the buffer, and a camera's reader
cycles through a few buffers, so each is imported once (ten imports for
four hundred frames on the emulator). Each frame that draws one takes it
over from its producer (an image barrier from `VK_QUEUE_FAMILY_FOREIGN_EXT`,
from an undefined layout, as Skia and ANGLE do), and its quads are drawn by
`quad.frag` through the conversion's pipeline, which reads RGB. The device
is created with the extension and what it builds on and the
`samplerYcbcrConversion` feature only where it has them all; on the Android
emulator it isn't (below), unless `debug.stipple.vk_ahb` is set to `1`.

Where an executor has no import for the handle or the format, or the
driver refuses it, the
image is read on the CPU instead, once, and drawn as its pixels (as is a
linear one whose rows aren't a multiple of 32 bytes apart on NVIDIA's
drivers, GLES and Vulkan, which import such a pitch but sample it as
another): a linear
`dma-buf` is mapped (`mmap`, inside `DMA_BUF_IOCTL_SYNC`), an `IOSurface`
locked, an `AHardwareBuffer` locked (a YUV one's planes through
`AHardwareBuffer_lockPlanes`, Android 10), a web source drawn into a 2D
canvas and read back, NV12 converted as the camera converts it. The
software renderer draws external images the same way. A tiled `dma-buf` or a DXGI texture can't be read there: a producer
that may meet the software renderer gives pixels with
`ExternalImage::cpu_pixels`.

**Lifetime and fences.** The image owns its handle (the descriptors are
closed, the surface and hardware buffer released, an NT handle closed when
the last `Arc` goes, after the `on_release` callback that hands the buffer
back to its producer). Executors hold the images a frame drew until the GPU
is done with it (the next frame on GLES, Vulkan and Direct3D 11; three
frames on Metal), so dropping an image right after handing a scene over is
safe. A producer still writing on its GPU attaches a `sync_file`
(`acquire_fence`, Linux and Android), waited on (up to 32 ms) before the
import or the read; past that, `dma-buf`'s implicit synchronization and
`IOSurface`'s order the writes. An image is one frame: a renderer keeps what
it imported for an image as long as the image lives, so a new frame is a
new `ExternalImage`, even of the same buffer.

**What tells the camera.** Each executor reports, every frame, the formats
it imports natively (`stipple::render::external::imported_natively`).
While the window's renderer imports the camera's format, the preview gets
the camera's own buffer instead of a frame converted on the capture
thread: on macOS and iOS (NV12, Metal) the frame's `CVPixelBuffer`
(retained, so the capture pool doesn't reuse it while drawn); on Android
(`Yuv420`, GLES and Vulkan) the `AImage`'s `AHardwareBuffer`, the reader made with
`AImageReader_newWithUsage` for the GPU to sample its images too and the
`AImage` kept out of the reader until the preview lets go of it; on the
web (WebGPU or WebGL2) the camera's `<video>` itself, and when the app has
no frame callback the page doesn't read its pixels back at all. On the CPU
renderer, or before the first GPU frame, it converts as before. A
canvas that draws an external image is always walked on the GPU rather than
kept as a CPU-rasterized texture (`gpu::canvas`), so the buffer is
imported, not read back.

`stipple::render::external::udmabuf(bytes)` makes a `dma-buf` from bytes
(the kernel's `udmabuf`, from a sealed `memfd`): for a CPU producer (a
content process drawing in software) and for the tests.

### Checking it

`src/gpu/external_tests.rs` draws real `dma-buf`s (from `udmabuf`: a BGRA
image with translucent pixels and padded rows, and an NV12 frame with its
chroma plane at an offset, drawn rotated and mirrored as the camera's
preview draws a phone's frames) on the GPU and on the CPU, which maps them,
and compares; on GLES it also checks nothing was uploaded. A third test
renders a buffer on the GPU itself, exports it through GBM (tiled, with a
vendor modifier) and imports it back. The buffers' rows are padded (to 96
bytes, 32 for NV12, which also changes down its rows, so a wrong pitch
shows), and one more has an 80-byte pitch, drawn right whether imported
or not. Two more are cropped (16×12 of 24×16, the bytes around it
magenta, or white and green for NV12), drawn at their size, scaled up
smoothly and in part, against the CPU drawing the crop of what it maps.
`STIPPLE_REQUIRE_UDMABUF` makes them fail instead of skipping without
`/dev/udmabuf`.

A crop is checked on each backend too: the `external-crop` case of the
GPU corpus (`gpu/corpus.rs`: pixels in memory, so every executor and the
web draw the buffer's pixels through the crop's texture coordinates and
clamp, scaled, mirrored, turned), a cropped NV12 `IOSurface` (made through
a `CVPixelBuffer`) on Metal and a cropped shared NV12 texture on Direct3D
11 (`gpu::compare`, `gpu::d3d::scene::external::tests`), a crop of the
page's source in `gpucompare`'s external cases, and the texture
coordinates and clamps themselves, per format, in `gpu::batch`'s and
`platform::external`'s unit tests. Written and compile-checked; CI runs
them.

```sh
cargo test --features gl --lib external   # GLES
cargo test --features vk --lib external   # Vulkan
```

Run so far:

- GLES on Mesa's llvmpipe (locally with Mesa 26.1, and on CI's Ubuntu
  runner): the `udmabuf` BGRA and NV12 buffers are imported (no upload) and
  match the software renderer (BGRA exactly, its 80-byte pitch too; NV12
  within a mean of 0.33 of 255, 0.26 since the test's luma also changes
  down the rows, where the GPU samples the half-size chroma plane
  bilinearly and the CPU per pixel).
- Vulkan on Mesa's lavapipe (locally with Mesa 25.0, and CI's Ubuntu
  runner): the BGRA buffer is imported (no upload, through
  `VK_EXT_image_drm_format_modifier` with the linear modifier) and matches
  exactly; the NV12 one is imported as two plane images (no upload) and
  matches as GLES does (a mean of 0.33), and in BT.709 limited range
  exactly.
- GLES on llvmpipe, the same NV12 buffer in BT.709 limited range: imported,
  within a mean of 0.03 of the CPU's conversion.
- Direct3D 11 on WARP (a scratch run of CI's Windows runner): an NV12
  texture made shared on another device (legacy shared handle, initial
  data) is opened, sampled through its two plane views and converted in
  the shader, within a mean of 0.2 of the CPU's conversion of the same
  bytes, with no upload (`gpu::d3d::scene::external::tests`, run by the
  Windows job's `gpu::` tests). The same tests draw a shared P010 texture
  (10-bit codes a step apart) through its 16-bit plane views, and a
  cropped HDR10 one (PQ, BT.2020, its peak said) tone mapped in the
  shader, against the CPU's conversion; written and compile-checked, not
  run yet (a WARP device without P010 shared textures skips them, and
  they say whether `CheckFormatSupport` has it sample P010).
- GLES and Vulkan on an NVIDIA GPU (RTX 5080, driver 595): a buffer the
  GPU rendered and exported (modifier `0x0300000000606011`, block-linear)
  is imported and drawn, as are the `udmabuf` (system memory) BGRA, BGRX
  and NV12 buffers (BGRA exactly; NV12 on Vulkan within a mean of 0.26,
  and in BT.709 limited range of 0.01; on GLES the BT.709 one, through the
  driver's conversion, within 0.01, and the full-range one converted on
  the CPU). What it took (each found on that GPU):
  - The exporter, not Vulkan: `eglCreateImageKHR` on a texture makes
    NVIDIA's driver move it into shareable, block-linear memory with a
    copy it queues but doesn't submit, and nothing on the `dma-buf` (its
    exported `sync_file` is already signaled) makes another API wait for
    it: Vulkan read zeros from it (a `glFlush` is enough to see it; GLES,
    through the same driver, read it whole). `export_dmabuf_on_device`
    finishes (`glFinish`) before exporting now, so the buffer it hands an
    X server through DRI3 is whole too.
  - A plane at an offset (NV12's chroma) hung the GPU (Xid 109, a context
    switch timeout) on Vulkan: its allocation was the image's size, so the
    plane lay past it. The whole buffer is imported now.
  - NVIDIA's Vulkan driver takes any explicit pitch for a linear image,
    reports it back (`vkGetImageSubresourceLayout`) and copies with it,
    but samples rows 64 bytes apart where they're 80 (96, 128, 160 and
    192 sample right; 112 doesn't), and turns a 16-byte pitch into 32
    (that it reports). NVIDIA's GLES samples 80 wrong too. Both now draw a
    pitch that isn't a multiple of 32 from its pixels
    (`a_bgra_dma_buf_with_an_odd_pitch_...`), and the tests' buffers have
    32-byte rows.
  - NVIDIA's EGL lists the linear modifier as "external only" for every
    format (`eglQueryDmaBufModifiersEXT`); bound to `GL_TEXTURE_2D` such
    an image reads as zeros, without an error. That was the `udmabuf`
    zeros: GLES imports it as an external texture now.
  - Vulkan's "alpha forced to one" for BGRX and RGBX used
    `VK_COMPONENT_SWIZZLE_A` (6) for `_ONE` (2): the alpha byte was drawn
    (`a_bgrx_dma_buf_is_drawn_opaque`); the same on Android's
    `R8G8B8X8` hardware buffers.

  Validation layers (`VK_LAYER_KHRONOS_validation`) reported nothing in
  any of these.
- CI's `visual-gpu` job runs these on llvmpipe and lavapipe with
  `/dev/udmabuf` opened up (the runner's kernel has it built in), and
  requires them.
- Metal on an Apple M5 Max (macOS): VideoToolbox's decoded H.264 frames,
  NV12 `IOSurface`s in the video range, bound as an `R8Unorm` and an
  `RG8Unorm` texture and converted by `quad_yuv_fs`, with no texture
  uploaded, within a mean of 3 of 255 of the software renderer, which locks
  the surface (`video::tests`, `cargo test --features video,mtl video::`).
  The camera's zero-copy preview hasn't run on a Mac, an iPhone or an
  Android device yet (the emulator, below).
- The web's external sources on WebGPU and WebGL2 (SwiftShader, headless
  Chrome): a canvas and a `VideoFrame` drawn by `gpucompare` match the CPU
  exactly, with no upload. The camera's `<video>` preview hasn't run with a
  camera (headless Chrome has none).
- Android, on the emulator (API 34, `-gpu swiftshader_indirect`): GLES's
  preview samples the camera's buffers as external textures, the picture
  as the CPU converts it. Vulkan (gfxstream over SwiftShader, which has the
  extension and the conversion) imports them, caches them by buffer, and
  draws them through the conversion's pipeline, the picture where it
  should be and its luma right, but its chroma scrambled: the emulator's
  gralloc lays a `Y8Cb8Cr8_420` buffer out as three planes (I420, a chroma
  pixel stride of 1, as `AImage` reports it) and its Vulkan samples the
  external format as two-plane NV12. So on the emulator Vulkan leaves the
  camera to the CPU conversion unless `debug.stipple.vk_ahb` is `1` (CI
  sets it, to run the path); on a device's driver, which knows its own
  gralloc's layout, it imports. Not yet run on a device.

## YUV pictures in memory

A `YuvImage` (`stipple::render`, [images.md](images.md#frames-an-app-decodes-itself))
is a 4:2:0 picture an app decodes itself, in memory: I420 (three planes),
NV12 (two: the luma, then Cb and Cr interleaved), or their 10-bit forms
I010 and P010, each plane with its stride, in a `YuvColorSpace`, with a
`YuvTransfer` (SDR, PQ or HLG) and `YuvPrimaries` (BT.709 or BT.2020). The app
writes each frame into it in place; each write moves its version on, and
each plane keeps the version it last changed at. `Scene::draw_yuv_image`
and `draw_yuv_image_region` draw it, lowered to an `Op::Image` of
`Source::Yuv` and batched as a texture of its own (`TexRef::Yuv`).

Each executor keeps a texture per plane, by the picture's identity, and
uploads a plane only when its version moved, into the texture it has
(with the picture locked, so the planes it reads are of one write):

| Executor | Textures (8-bit; 10-bit) | Upload |
|---|---|---|
| GLES | `LUMINANCE`, and `LUMINANCE_ALPHA` for NV12's chroma (GLES2 has neither red nor red-green textures; the shader reads that chroma's `.ra`, `u_la`); `R16F`, `RG16F` where the context is GLES 3 (else narrowed to 8 bits) | `glTexSubImage2D`, rows packed |
| Vulkan | `R8_UNORM`, `R8G8_UNORM`; `R16_SFLOAT`, `R16G16_SFLOAT` | copied from a staging buffer of its own in the frame's command buffer |
| Metal | `R8Unorm`, `RG8Unorm`; `R16Float`, `RG16Float`; private | a blit from a shared buffer at the start of the frame's command buffer, after the frames in flight that read it |
| Direct3D 11 | `R8_UNORM`, `R8G8_UNORM`; `R16_FLOAT`, `R16G16_FLOAT` | `UpdateSubresource` |
| WebGPU | `r8unorm`, `rg8unorm`; `r16float`, `rg16float` | `writeTexture` (`gpu_plane`, `gpu_plane16`) |
| WebGL2 | `R8`, `RG8`; `R16F`, `RG16F` | `texSubImage2D` (`gpu_plane`, `gpu_plane16`) |

They are converted by the YUV shaders above. NV12's quads read Cb and Cr
from the chroma texture's two channels, as an external image's are; I420's
quads are of mode 3 (`MODE_TEX_PLANAR`, a vertex attribute: Vulkan's push
constants have no room left) and read Cb from the chroma texture and Cr
from a third. The external NV12 images bind their chroma as the third
texture too, unread. The web's op buffer carries them as op 14 (the
planes' textures, the matrix, the HDR parameters, the quads).

10-bit samples go into half-float textures as their codes (0 to 1023,
which a half float holds exactly: a pass over the samples, I010's low bits
and P010's high bits alike), and the matrix the shader gets has its
weights over 1020 (a 10-bit code is four times the 8-bit value the matrix
takes, BT.2100's levels being BT.709's times four), so the picture is
converted at full precision. Half floats rather than 16-bit normalized
textures because every API samples and filters them (Vulkan, Metal,
Direct3D 11 from feature level 10, GLES 3, WebGPU and WebGL2 without an
extension); only a GLES 2 context has none, and narrows 10-bit samples to 8
bits as they go up, as every executor did before.

A PQ or HLG picture, or one in BT.2020's primaries, then goes through the
shader's `to_sdr` (`toSdr` in GLSL): linear light, BT.2390's EETF on the
brightest channel from the picture's peak down to SDR white (203 cd/m²),
or on an extended-range target to the display's headroom (see
[HDR output](#hdr-output)), BT.2020's primaries to BT.709's, clipped,
sRGB-encoded; the steps and
their constants are `src/platform/external/yuv/hdr.rs`'s, which the
software renderer follows through tables, and a test checks every shader
source carries the same constants ([video.md](video.md#hdr) has the steps).
The peak is a PQ picture's `peak_luminance` (its stream's MaxCLL, else its
mastering display's peak; 1000 cd/m² where it says none) and an HLG
picture's nominal 1000 cd/m². Three floats say what: the transfer (0 SDR,
1 PQ, 2 HLG), whether the primaries are BT.2020's, and the peak in PQ
(`PQ⁻¹(peak)`, from which the shader works the EETF's knee out as the CPU
does); beside `nearest` in Metal's and Direct3D 11's uniforms, a
`u_hdr` uniform's `xyz` on GLES, `p1.xyz` of the web's slot, and on Vulkan, whose
push constants are full, in the places the matrix needs no float of its
own: the two that always hold a zero (red's weight of Cb, blue's of Cr)
and blue's weight of Y, which is always red's (the three rows weigh Y
alike; the shader takes red's for both). A fourth float is the target's
headroom (`YuvConvert::headroom`): 1, SDR white, on every target but an
extended-range one, where the EETF's target peak is `PQ⁻¹(headroom)`
instead of SDR white's constant and PQ and HLG light is clipped at the
headroom instead of 1. It rides beside the others on Metal and Direct3D
11 (a `float4` of its own), in `u_hdr.w` on GLES, and in green's weight
of Y (red's too) on Vulkan and the web. All 0 but the headroom, an SDR
BT.709 picture, skips it: drawn exactly as before. The software renderer keeps the EETF
sampled for each of the last few peaks it drew. External NV12 and P010
images (an `IOSurface`, a `dma-buf`, a DXGI texture) carry a transfer,
primaries and peak too (`ExternalImage::transfer`, `primaries`,
`peak_luminance`) and go through the same shader; an `AHardwareBuffer`
sampled through the driver's conversion (`Yuv420`, `P010`) doesn't: a
video decoder hands one over only for an SDR picture in BT.709's
primaries.

A picture past the texture size limit is left out, as a bitmap that size
would be; one whose textures couldn't be made (Direct3D 11) or that has no
YUV shader to go through (Metal, should it fail to compile) is drawn
converted on the CPU, as the software renderer draws it.

The software renderer converts the picture to RGBA on the CPU once per
version (`YuvImage::to_pixmap`, in 16.16 fixed point at the samples'
depth, each 2×2 block's chroma; an HDR or wide-gamut one's matrix in
floating point, then the steps through tables of each curve, within a step
of 255 of them computed), and a GPU canvas that draws one is walked on the
GPU instead of kept as a CPU-rasterized texture. The GPU samples chroma bilinearly between
its texels (and, for an odd width or height, over the luma's extent), so
the two differ by a little where chroma changes.

### Checking YUV pictures

The GPU corpus has a case per layout (`yuv-i420`, `yuv-nv12`, `yuv-i010`,
`yuv-p010`): pictures of odd sizes (37×23, 30×19) whose planes' rows are
padded with bytes that would show if a stride were taken wrong (a 10-bit
one's samples using their low two bits), in BT.709 limited and BT.601 full
range, drawn at their size, scaled up, a part mirrored, and one turned,
tinted and faded, at scales 1 and 2, within a mean of 1.5 of 255 of the
software renderer; and a case per HDR kind (`yuv-p010-pq`, `yuv-i010-hlg`,
`yuv-nv12-pq`, `yuv-i010-wide`: the same pictures in BT.2020, their luma
running from near black past white, so PQ's light spans the tone curve's
knee and its peak; `yuv-p010-pq-400` and `yuv-i010-pq-4000` saying a peak
of their own). `compare` draws them on Metal, Vulkan, GLES and
Direct3D 11, the web's comparison page on WebGPU and WebGL2;
`a_yuv_picture_uploads_only_the_planes_written` checks that a picture's
planes (P010's half floats too) go up once, then only the plane written,
and that the frame shows it. `render::yuv`'s tests convert known colors in
each matrix and range, at 8 and 10 bits (10-bit codes at full precision),
planar and interleaved, with padded strides, and PQ and HLG grays to the
sRGB the steps give, from the nominal peak and from 400 and 4000 cd/m²;
`platform::external::yuv::hdr`'s check PQ's and HLG's known values, the
EETF and how the peak moves it, the tables against the steps computed, and
that every shader carries the same constants; the Vulkan recorder's that
the push constants carry the whole matrix and the peak; the Metal
executor's that a P010 surface's planes bind as `R16Unorm` and
`RG16Unorm` and read at the matrix's scale. CI checks the SPIR-V against
`quad_yuv.frag`; the MSL, the HLSL (compiled by `D3DCompile` at run time),
the WGSL and the GLSL ES are checked by hand when they change
(`MTLDevice.makeLibrary(source:)`, glslang's HLSL front end, naga,
glslang). Not run yet on a GPU when this was written: CI's GPU jobs run
them.

## Metal

The Metal executor is the GLES2 one translated: the same shaders in MSL
(batched boxes and textured quads, flat stencil fills, the path resolve), compiled from
source when the renderer is created (`newLibraryWithSource:`; no offline
toolchain and no precompiled `.metallib`), the same premultiplied blending,
paths by stencil-and-cover at 4×4 into a scratch target, layers in pooled
offscreen targets, scissor rectangles, stencil polygons and analytic rounded
rectangles for clips, and images and glyphs as textures cached by identity. Every target is
`BGRA8Unorm` with a `Stencil8` texture beside it.

A frame is one command buffer; a change of target (a layer pushed or popped,
a path's scratch pass) starts a new render pass. Colors are blended on the
encoded sRGB values, as the software renderer blends them, and the window's
`CAMetalLayer` is tagged sRGB, so the window server matches the colors to the
display exactly as it does for the CPU frames. The layer's drawable is sized
to the window's physical pixels (its `contentsScale` is the display's scale).

A window's frames are drawn into a target the executor keeps, then copied
whole into the drawable (so the layer isn't `framebufferOnly`): drawables
don't keep the previous frame, and the kept one lets a frame redraw only what
changed (see [Redrawing only what changed](#redrawing-only-what-changed)).
An idle window still draws nothing: a frame with no damage isn't drawn at
all. Frames are paced by the display link as before, and the layer is
display-synced (`displaySyncEnabled`, macOS); `nextDrawable` blocks when
three frames are in flight. See [Frame pacing](#frame-pacing).

### HDR output

A window that asked for HDR output (`App::hdr`, `WindowAttributes::hdr`),
on a display whose EDR headroom is over 1, has its frames drawn
extended-range: the layer becomes `RGBA16Float` in extended sRGB
(`kCGColorSpaceExtendedSRGB`) with `wantsExtendedDynamicRangeContent`,
and the kept frame and the layers pooled for it are `RGBA16Float` too,
drawn by a second set of pipelines made for that format the first time a
window wants it (source-over's; the other blend modes' when first drawn
with, as for `BGRA8Unorm`). Those targets hold the same encoded sRGB
values the `BGRA8Unorm` ones do and blend them the same way, so
everything but HDR video is drawn as in an SDR frame (to half floats'
precision, finer than 8 bits); the YUV shader, given the display's
headroom with the frame (`Plan::output`), tone maps a PQ or HLG picture
to it and writes its highlights past 1, the sRGB transfer carried on as
extended sRGB has it. The frame is then copied into the drawable by the
same blit, both sides `RGBA16Float`. An SDR frame to the layer (the
window went to an SDR display) puts it back to `BGRA8Unorm` and sRGB; a
layer that never wanted EDR is left as it was made. Should the
extended-range pipelines fail to be made, such windows are drawn SDR.
The headroom comes from the window's screen through the backend
(`Window::headroom`); [video.md](video.md#hdr-output) has the rest.
Direct3D 11, Vulkan and OpenGL ES on Android, and WebGPU in a browser
draw such frames the same way, into half-float targets holding the
encoded values, each presenting them its own way: see
[HDR output in scRGB](#hdr-output-in-scrgb), [Presenting](#presenting),
[OpenGL ES on a window](#opengl-es-on-a-window) and [The web](#the-web).

### How fast

On an Apple M5 Max (`cargo test --release --features mtl --lib --
--ignored bench_cpu_against_gpu --nocapture`), per frame:

| Scene | CPU | Metal | Metal, read back |
|---|---|---|---|
| A widget window at 2560×1600 (text, checkboxes, buttons) | 38.4 ms | 0.56 ms | 3.3 ms |
| 2000 sprites over a background at 1920×1080 | 33.3 ms | 0.7 ms | 2.2 ms |

(Before batching and the atlas, the same frames took 1.16 and 1.51 ms on
Metal, in 865 and 2001 draw calls; they now take one each.)

The Metal times include lowering the scene on the CPU and waiting for the
GPU to finish. In a window, `spritedemo` (2560×1504 pixels, redrawn every
frame) runs at the display's 120 fps either way, but takes 84% of a CPU core
on the software renderer and 4% on Metal.

Canvases kept as textures: the benchmark's `canvas_row` (one row of a
120×40 grid of characters in a canvas filling a 1024×768 window changed and
invalidated, to the frame read back) takes 1.4 ms on Metal, uploading
74 kB; drawing that canvas straight every frame instead took 171 ms (every
glyph of the grid rasterized and drawn again).

## Direct3D 11

The Direct3D 11 executor is the Metal one translated again: the same
shaders in HLSL (`src/gpu/shaders/scene.hlsl`), the same premultiplied
blending, stencil-and-cover paths at 4×4 into a scratch target, pooled layer
targets, scissor rectangles, stencil polygons and analytic rounded clips (in
the constant buffer's last four `float4`s). Every target is
`B8G8R8A8_UNORM` with a `D24_UNORM_S8_UINT` buffer beside it (D3D11 has no
stencil-only format). It runs on a hardware device when there is one and on
WARP, the software rasterizer every Windows ships, otherwise. All of it goes
through hand-written COM vtables (`src/gpu/d3d/abi.rs` lists every slot it
calls and the descriptor layouts, which are unit-tested against the SDK's
sizes on any host).

The shaders are compiled when the renderer is created, with `D3DCompile`
from `d3dcompiler_47.dll`, loaded at run time. That DLL is part of Windows
8.1 and later, so nothing ships with the app; checked-in DXBC would need
Microsoft's compiler on every machine that changes a shader (it doesn't run
off Windows, and no shader compiler is allowed as a dependency), for a
compile that takes a few milliseconds once. Without the DLL the renderer is
unavailable and the app draws on the CPU.

A window drawn on the GPU gets a swap chain from
`IDXGIFactory2::CreateSwapChainForHwnd`: two `B8G8R8A8_UNORM` buffers,
flip-sequential (its buffers keep their frames, so a frame redraws only what
changed since the one before last and presents only that with `Present1`;
flip-discard where flip-sequential can't be made, drawn and presented
whole), stretched while the window is resized ahead of its next frame. Its buffers are resized to each frame's
physical size, so a resize or a move to a monitor with another DPI
(`WM_DPICHANGED` resizes the window, and the next frame is drawn at the new
scale) reaches the swap chain with the frame drawn for it. A frame-latency
waitable object (`SetMaximumFrameLatency(1)`) keeps at most one frame
queued: the renderer waits on it before drawing, so what it draws is the next
frame shown, and it paces the frame clock (see
[Frame pacing](#frame-pacing)). While the swap chain shows the frames the window stops
painting its bitmap; when the renderer falls back, the swap chain is
released and the bitmap is painted again.

A removed or reset device (`DXGI_ERROR_DEVICE_REMOVED` from `Present`, a
failed `Map`, `GetDeviceRemovedReason`), or any call that fails mid-frame, is
a lost device: that frame is drawn on the CPU and the renderer is set up
again, once, as on Metal.

Offscreen, `draw_scene_scaled` waits on a reusable Direct3D event query.
Only a caller asking for pixels (`render_scene_scaled`) pays for a staging
texture and a copy to the CPU.

Stipple keeps a renderer on the calling thread. When a worker exits,
Windows holds the loader lock while destroying its thread-local data.
The last release of a Direct3D device can wait for driver threads that
need that same lock to exit. Stipple releases the context and its resources
on the owner thread and queues the final device reference for the Windows
thread pool. The GPU comparison suite exercises this under Wine and DXVK
on Linux as well as on native Windows in CI. The Linux run uses Vulkan
underneath, so hardware validation on Windows remains open.

### HDR output in scRGB

A window that asked for HDR output (`App::hdr`, `WindowAttributes::hdr`),
on an output in HDR mode whose display shows more than SDR white, has its
frames shown in scRGB: its swap chain's buffers become
`R16G16B16A16_FLOAT` (`ResizeBuffers` with the new format; flip-model
swap chains, which every window's is, take half floats) in
`DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709` (`IDXGISwapChain3::SetColorSpace1`,
where `CheckColorSpaceSupport` says it presents it): linear light in
BT.709's primaries, 1 being 80 cd/m². The frame isn't drawn straight into
them, as the renderer blends encoded sRGB values: it is drawn into a
`R16G16B16A16_FLOAT` target the swap chain keeps, and into layers of that
format, holding the same encoded values an SDR frame's targets hold
(Metal's extended frame, [HDR output](#hdr-output)), the YUV shader
tone mapping a PQ or HLG picture to the display's headroom (`u5.x`) and
writing its highlights past 1. A last pass (`scrgb_ps`, a quad over what
changed) then decodes that target into the buffer: unpremultiplied, the
sRGB curve carried on past 1, times SDR white in scRGB (the display's
`DISPLAYCONFIG_SDR_WHITE_LEVEL`, thousandths of 80 cd/m², which Settings'
*SDR content brightness* sets), premultiplied again. The UI's white thus
lands where Windows puts an SDR window's white, and a picture's peak at
the headroom times that.

Partial redraws keep working: the kept target holds the window's last
frame, so it redraws only what changed since; the buffer, two frames old
as an SDR one is, is decoded again where either of the last two frames
changed (all of it when the SDR white level moved), and `Present1` says
only that. The headroom (`plan.output`) and the SDR white come from the
window's monitor through the backend ([video.md](video.md#hdr-output)).
An SDR frame to the window (its monitor left HDR mode, it moved to one
without) puts the buffers back to `B8G8R8A8_UNORM` in sRGB and drops the
kept target. The decoding shader is compiled the first time a window
wants it; should it not compile, or the swap chain refuse half floats or
scRGB, such windows are drawn SDR from then on, as on Metal.

## The web

In a browser the module can't reach a GPU API itself, so the lowered frame
crosses into the page: `src/gpu/web.rs` encodes it as a compact buffer of
32-bit words (the format is at the top of that file) and `web/gpu.js` draws
it. Everything geometric is done in Rust, once: each draw carries its
vertices in device pixels (path fills as fan triangles; boxes and image
quads batched, each batch one draw with its quad vertices). Images are
textures the page keeps by id, uploaded the first time an image is drawn and
freed when it's dropped or unused for 120 frames, exactly as the other
executors cache theirs; each glyph atlas page is a texture too, updated with
only what changed in it (`writeTexture`, `texSubImage2D`). A resampled layer
(`Scene::draw_offscreen`, a game's pixel-art frame) is an op of its own: the
page draws what follows in the layer's own pixels and composites that part
of the layer into its rectangle, so a game's frame is never uploaded. An
external image the page holds (`ExternalImage::web_source`, the camera's
`<video>`) is drawn straight from the page's object each frame: WebGPU
imports a `<video>` or `VideoFrame` as a `texture_external`
(`importExternalTexture`, drawn by `quad_ext_fs` in a shader module of its
own) and copies an `ImageBitmap` or canvas on the GPU
(`copyExternalImageToTexture`); WebGL2 hands the object to `texImage2D`.
Nothing crosses the module's memory for it.

`gpu.js` first *records* the frame (the clip, layer and path logic, shared by
both APIs) into a list of render-target switches and draws, one array of
vertices and one of uniforms, then *replays* it with one upload of each:

- **WebGPU** through `canvas.getContext("webgpu")` in the browser's preferred
  format, premultiplied: the Metal executor's four shaders in WGSL, a
  `stencil8` texture beside each target, stencil-and-cover paths at 4×4 in an
  `r8unorm` scratch target, layers in offscreen targets, uniforms at dynamic
  offsets in one buffer.
- **WebGL2** where there's no WebGPU (or it can't draw into the canvas): the
  same in GLSL ES 3.0, with a `DEPTH24_STENCIL8` renderbuffer beside each
  target, one uniform block per draw (`bindBufferRange`) and sampler objects
  for nearest and bilinear sampling. The canvas is drawn y-down and
  offscreen targets top row first, so all of them sample alike.

The frame goes straight into the canvas: nothing is read back. On WebGPU it
is drawn into a texture of the renderer's own and copied into the canvas's,
and on WebGL2 the drawing buffer is preserved, so a frame redraws only what
changed over the one before (the op buffer's header says the frame is
partial; a page with no frame to draw over answers so, and the next frame is
drawn whole). A canvas holds
one kind of context, so the GPU's is taken on the app's first GPU frame; if
the app ends up on the CPU, `stipple.js` puts a fresh canvas in its place for
the 2D context.

Choosing: `App::renderer` and the page's `renderer` option (`auto`,
`software`, `gpu`, `webgpu`, `webgl2`; `?renderer=` in the URL overrides
both). `auto` is the app's choice, and on the web `Renderer::Auto` is the
GPU when the browser has a hardware one: it is much faster there (below),
while a browser without one hands out WebGPU and WebGL2 on SwiftShader,
where the software renderer is faster. `stipple.js` tells them apart once
per page: WebGL2 refuses a context asked for with
`failIfMajorPerformanceCaveat` on a software rasterizer, and the renderer's
name (`WEBGL_debug_renderer_info`) catches the rest (SwiftShader, llvmpipe,
lavapipe, Microsoft Basic Render). Only a module built with the renderer
(one that imports `gpu_frame`) is told (`stipple_gpu_hardware`). Natively
`Auto` stays the CPU until 6h.

Setting up is asynchronous (`requestAdapter`, `requestDevice`): the first
frame waits for it, then the page asks for a whole frame. WebGPU is tried
with a test clear of the canvas, since a browser without GPU compositing can
hand out a device and still fail to give the canvas a texture; then WebGL2
gets a fresh canvas. A fallback adapter (`isFallbackAdapter`: SwiftShader)
is passed over unless WebGPU was asked for by name (`webgpu`): it is slower
than WebGL2 on the same rasterizer, and in Chrome compositing in software
(no GPU) that test clear itself fails in the GPU process, which drops every
GPU context of the page's process, other frames' WebGL2 and 2D canvases
included (they came back blank, which is what left the site check's
examples blank). A lost device (`GPUDevice.lost`, `webglcontextlost`) is
set up again once, as natively, and a second loss leaves the app on the CPU.
So does a WebGPU validation error, which also asks for a new frame right
away so the one it spoiled is drawn on the CPU.

For a window that asked for [HDR output](#hdr-output) the module asks the
page how far past SDR white the canvas shows light (`gpu_headroom`): SDR
unless the renderer is WebGPU, the display matches
`(dynamic-range: high)` and the canvas takes extended tone mapping
(configured `rgba16float` with `toneMapping: { mode: "extended" }` once,
which `getConfiguration()` must confirm). An extended-range frame says so
in the op buffer's header; WebGPU then draws it into `rgba16float`
targets, with pipelines made for that format the first time (the path
scratch's shared), and configures the canvas for it, putting it back to
the preferred format for an SDR frame. The query, and the screen's
headroom where the page may read it, are watched from the first time the
module asks, a change asking for a whole frame. WebGL2 frames stay SDR
([video.md](video.md#hdr-output) says why).

### Checking it

`examples/webdemo/gpucompare.html` loads `gpucompare.wasm` (the cdylib
example `gpucompare`, built with `--features gpu`), which holds the
comparison corpus of `src/gpu/corpus.rs`, draws each scene with the software
renderer and on WebGPU and WebGL2 into a canvas, and diffs the frames with
the same tolerances as the native tests (`pixel-viewport` is a resampled
layer), and draws two external sources, a canvas and a `VideoFrame` of it,
against the CPU reading them back (both exact on SwiftShader, with no
upload). It loses each device and checks a
new one comes up, times both renderers, and with `?app=webdemo.wasm` runs the
web demo with `renderer: "gpu"` through two lost devices (back on the GPU
after the first, on the CPU after the second). CI's `visual-web-gpu` job runs
it in headless Chrome on SwiftShader; the site check (`tools/site/check.py`)
runs six of the examples a second time with `?renderer=gpu`, reporting the
texture uploads over the second half of each run, and fails `spritedemo`
if it uploads any (none on WebGL2 here: 0 in 45 frames). It also checks
a partial redraw: a frame presented whole, then another redrawn only in a
rectangle over it.

```sh
cargo build --release --target wasm32-unknown-unknown --features gpu --example gpucompare --example webdemo
# serve gpucompare.html, stipple.js, gpu.js, the two .wasm and font.ttf, open gpucompare.html?app=webdemo.wasm
```

In Chrome on an Apple M5 Max, the corpus stays within a mean of 0.33 of 255
per channel on both APIs (0.24 on SwiftShader), with at most 0.32% of the
pixels off by more than 64 (the 1.5× nine-slice, as natively).

Per frame, including lowering the scene and waiting for the GPU, against
rasterizing in the module and `putImageData` (the software path):

| Scene (Chrome, M5 Max) | Software | WebGPU | WebGL2 |
|---|---|---|---|
| The busy widget window at 2560×1600 (the harness) | 37 ms | 1.4 ms | 1.1 ms |
| 2000 sprites at 1920×1080 (the harness) | 58–65 ms | 1.4 ms | 1.0 ms |
| `themegallery` at 2560×1600, a whole new frame | 35 ms | 2.9 ms | 3.8 ms |
| `spritedemo` at 2560×1600, a whole new frame | 6.9 ms | 1.7 ms | 3.6 ms |
| `widgetsdemo` at 2560×1600, a whole new frame | 426 ms | 3.5 ms | 4.5 ms |

A scene of many long paths gains least: `canvasdemo` takes 300 ms on the
CPU and about 220 ms on WebGL2, most of it moving its vertices (a 34 MB op
buffer a frame); smaller path vertices are 6f's. (Before batching and the
glyph atlas, the harness's widget window took 2.9 ms on WebGPU and 3.3 ms on
WebGL2, its sprites 3.6 and 3.7 ms.) On SwiftShader
the GPU path is no faster than the CPU (27 to 150 ms against 38 to 41 for
the widget window, 63 against 56 for the sprites).
## Vulkan

The Vulkan executor (`src/gpu/vk/`, feature `vk`) runs the same operation
list in two steps. `record.rs` turns the plan into render passes and draws
(which pipeline, scissor, stencil reference, vertex range, push constants and
texture), the Metal executor's clip, layer and stencil-and-cover bookkeeping
without any Vulkan in it, so it is unit-tested on every host. `exec.rs` then
turns that into one command buffer: the frame's new images uploaded through a
staging buffer (textures cached by the image's identity, in shared 16 MB
memory blocks rather than an allocation each), as are the glyph atlas
pages (whole the first time, then only what changed), every vertex of the
frame in one host-visible buffer (the paths' and clips', then the batched
quads'), the remaining uniforms as push constants (the rounded clips in
force in the last 64 of their 128 bytes), one descriptor set per texture. Render passes load and store; a pass that starts cleared clears
inside it; between passes one barrier makes the last pass's writes visible
and moves images that change roles (a layer drawn, then composited) to their
new layout. Targets are `R8G8B8A8_UNORM` (the frame, layers) and `R8_UNORM`
(the path scratch), each with the first stencil format the device can attach
(`S8_UINT`, else a depth-stencil one). One frame is in flight.

`libvulkan` is loaded at run time (through the `dlsym` crate, then
everything else through `vkGetInstanceProcAddr`), so a build with `vk` still
starts where there's no Vulkan, and falls back to GLES or the CPU. (Not in a
static fullrust build, where the pointers `vkGetInstanceProcAddr` returns
would each need wrapping to switch the C library's thread pointer: see
[Static builds](platforms/linux.md#static-builds).) The device picked is a discrete GPU, else an integrated
one, else whatever there is (lavapipe).

### The shaders

The shaders are GLSL 4.50 in `src/gpu/shaders/` (`scene.vert`, `quad.vert`,
`quad.frag`, `quadbox.frag`, `flat.frag`, `resolve.frag`, the GLSL ES and MSL ones
translated), with their SPIR-V checked in next to them and included with
`include_bytes!`: no shader compiler is a dependency. `tools/shaders.sh`
compiles them with glslang's `glslang`, at the release it pins (built without
the optimizer, so the bytes are the same on every machine), and with
`--check` fails if the checked-in SPIR-V differs; CI's `shaders` job builds
that glslang and runs the check. Unit tests read the modules back and check
their push-constant offsets and descriptor bindings against the ones the
recorder writes.

```sh
GLSLANG=path/to/glslang tools/shaders.sh          # after editing a shader
GLSLANG=path/to/glslang tools/shaders.sh --check  # what CI runs
```

### Presenting

The frame is drawn into its offscreen target exactly as for a read-back, then
copied into the acquired swapchain image on the GPU (`vkCmdBlitImage`, or a
copy when the formats match): a pass more than drawing into the swapchain
image, but one set of pipelines and one path for both. The swapchain is
FIFO, in an 8-bit UNORM format (the frame's encoded sRGB values copied as
they are, as the CPU frames are shown), re-made when the window's size
changes or it is out of date. Since the frame target persists, a window's
frame redraws only what changed in it, and with `VK_KHR_incremental_present`
the present names that rectangle (a new swapchain's first frame names none).
With `VK_GOOGLE_display_timing`, a new swapchain's refresh
(`vkGetRefreshCycleDurationGOOGLE`) is reported to the frame clock.

- **X11** (`VK_KHR_xcb_surface`). The backend speaks X11 over its own
  socket and has no `xcb_connection_t`, but a window's id is the same on
  every connection to the server: the GPU opens one of its own with libxcb
  (`libxcb.so.1`, loaded at run time when a window is first presented to;
  every X11 desktop has it) and makes the surface on the backend's window.
  The driver's presentation (DRI3 and Present, or `PutImage` under a software
  driver) goes over that connection, everything else over the backend's.
  Without libxcb, frames are read back.
- **Android** (`VK_KHR_android_surface`) on the activity's `ANativeWindow`,
  sized to the whole window, the app drawn at its content rectangle and the
  rest filled with the color the backend takes from the frame's corner (as
  the system bars are, see [android.md](platforms/android.md)). When the window goes away the backend has
  the swapchain destroyed before it hands the window back.
- **Wayland**: as `dma-buf`s, see [below](#wayland).
- **HDR output** ([above](#hdr-output), Android): an extended-range frame
  is drawn into `R16G16B16A16_SFLOAT` targets, the frame's and its
  layers', through a render pass and pipelines made for that format the
  first time one is wanted (a hardware buffer's own pipeline too, when it
  is first drawn into one), and the window's swapchain is made in half
  floats and extended sRGB (`VK_EXT_swapchain_colorspace`, which the
  instance turns on where it is offered): encoded
  (`EXTENDED_SRGB_NONLINEAR`), the frame copied as it is, or linear
  (`EXTENDED_SRGB_LINEAR`), the frame decoded by one more pass
  (`decode.frag` over `scene.vert`, into a target of its own) and copied
  from there. A change of the window's output makes the swapchain again.
  A surface that offers neither, or pipelines that aren't made, leave the
  window's frames SDR from then on; a transparent window's are always SDR.
- **macOS**, for working on the executor: `vk` also builds there and runs on
  MoltenVK (the Vulkan SDK's, or Homebrew's `molten-vk` and `vulkan-loader`),
  presenting to the window's `CAMetalLayer` through `VK_EXT_metal_surface`.
  Metal stays the platform's renderer. On an Apple M5 Max the benchmark of
  [How fast](#how-fast) takes 0.56 ms a frame for the widget window (2.4 ms read back) and
  0.66 ms for the sprites (1.6 ms), about Metal's own times.

### Wayland

`VK_KHR_wayland_surface` and `wl_egl_window` both take libwayland-client's
`wl_display` and the window's `wl_surface` proxy; the backend speaks the
protocol itself, and its objects can't be lent to a second connection (a
client's object ids are its own, and a subsurface must belong to the same
client as its parent). So on Wayland Vulkan and GLES present the way the
compositor composites anyway, through `dma-buf`s on the backend's own
connection:

- The window's GPU layer (`GpuLayer::Wayland`) is its `wl_surface` and a
  sink (`platform::dmabuf`) that the backend implements with
  `zwp_linux_dmabuf_v1`, written by hand like the rest of the backend
  (`backend/wayland/dmabuf.rs`). The formats and modifiers the compositor
  takes come from its default feedback (version 4: a format table shared as
  an fd, tranches of indices into it, `done`), or from the `modifier` events
  of versions 3 and below; they are asked for the first time a window wants a
  GPU layer, before the renderer is made.
- **Device**: the feedback names the compositor's main device (a `dev_t`),
  and each tranche the device it reads those buffers with and whether they
  can be scanned out. The main device is published (`platform::dmabuf::
  set_main_device`) for the renderer about to be made: Vulkan ranks the
  physical device that `VK_EXT_physical_device_drm` says is that device
  (its primary or render node) above the others; GLES, whose surfaceless
  display sits on another GPU, moves to the main device's EGL device
  (`EGL_EXT_device_enumeration`, `EGL_EXT_device_drm`,
  `EGL_EXT_platform_device`), keeping a software renderer where it was
  forced. A format is picked from the first tranche with one both sides take,
  scan-out tranches first; from a tranche read by another device than the
  renderer's, only `LINEAR` counts. stderr says once which it is (`stipple:
  Vulkan renders on the GPU of the Wayland compositor's main device
  (226:128)`).
- The renderer keeps a ring of up to three buffers per window, each a
  `wl_buffer` made once (`create_params`, an `add` per plane with its fd,
  `create`, answered by `created` or `failed`), and draws into one the
  compositor has released (`wl_buffer.release`), waiting a little for one
  when all three are held. Each frame is drawn into the persistent frame
  target as for any present (only the damage, over the window's last frame),
  copied whole into the buffer on the GPU, and committed with
  `wl_surface.damage_buffer` naming what changed (all of a new buffer ring's
  first frame) and a `wl_surface.frame` callback, which paces the next frame
  as for CPU frames.
- **Vulkan** draws into an image whose memory is a `dma-buf`
  (`VK_KHR_external_memory_fd` and `VK_EXT_external_memory_dma_buf`, with a
  dedicated allocation; the instance asks for Vulkan 1.1, where these are
  core or build on core). With `VK_EXT_image_drm_format_modifier` the image
  is created with the modifiers both the driver and the compositor take (the
  driver picks one and says which, and where each memory plane is);
  without it, a linear image, which the compositor must take as `LINEAR`.
  The format is `XBGR8888` where the compositor takes it (the frame target's
  own byte order, opaque: a plain copy), else `ABGR8888`, `XRGB8888` or
  `ARGB8888` (the frame blitted into a swizzled image first, as some drivers
  can't blit into a linear one). The image is released to
  `VK_QUEUE_FAMILY_EXTERNAL` after the copy.
- **GLES** stays on its offscreen context (Mesa's surfaceless platform) and
  copies the frame into a texture exported with
  `EGL_MESA_image_dma_buf_export` (`glCopyTexSubImage2D`: the frame
  target's rows are already top first). A GL texture's layout is the
  driver's choice, so this works where the compositor takes the modifier
  the export reports (any modifier for a GPU and compositor on the same
  driver; `LINEAR` under llvmpipe). It is given to the compositor as
  `XBGR8888` (the same bytes as the exported `ABGR8888`, alpha ignored), or
  `ABGR8888`; a compositor that takes only `XRGB8888`/`ARGB8888` with that
  modifier gets the frame drawn into the texture with red and blue swapped
  (a quad sampling `.bgra`, into a framebuffer on the exported texture)
  instead of copied.
- **Synchronization**: where the compositor has `wp_linux_drm_syncobj_v1`
  and a render node does timeline syncobjs (`DRM_CAP_SYNCOBJ_TIMELINE`),
  frames go with explicit sync (`backend/wayland/syncobj.rs`, the protocol
  and the DRM syncobj ioctls by hand). Each buffer has a timeline, a DRM
  syncobj shared with the compositor (`import_timeline`); each commit sets
  an acquire point, which carries the GPU's fence, and a release point, which
  the compositor signals once it no longer reads the buffer (then the buffer
  is free: `wl_buffer.release` means nothing on such a surface). Vulkan
  signals a semaphore exported as a `sync_file` from the copy's submission
  (`VK_KHR_external_semaphore_fd`, `SYNC_FD`); GLES puts a native fence
  after the copy (`EGL_ANDROID_native_fence_sync`). The `sync_file` is moved
  onto the acquire point (imported into a binary syncobj, transferred), and
  the commit goes out without waiting for the GPU. A renderer that can't
  export a fence waits for the GPU and the acquire point is signalled at
  once. Without explicit sync (or with `STIPPLE_WAYLAND_SYNCOBJ=0`) the
  renderer waits for the GPU to finish the frame (its fence, `glFinish`)
  before the commit, so the compositor never reads a half-drawn buffer, with
  or without implicit synchronization on the `dma-buf`; buffers come back
  with `wl_buffer.release`. stderr says once which (`stipple: Vulkan frames
  go to the Wayland compositor with explicit sync (a GPU fence as the
  acquire point)`).
- **Decorations Stipple draws** (compositors without `xdg-decoration`, such
  as GNOME's Mutter and Weston): the window's surface shows the title bar
  and the resize margin alone, in a `wl_shm` buffer with a transparent hole,
  and GPU frames go to a `wl_subsurface` above it at the content's corner
  (`backend/wayland/content.rs`). The subsurface is synchronized, so a
  frame and the decorations around it (a resize, maximizing) apply together
  with the window surface's commit; its input region is empty, so the
  pointer over the content is over the window surface, in the coordinates a
  framed `wl_shm` buffer has: moving, resizing, the buttons and the app's
  own pointer events work as for CPU frames. The decorations are drawn again
  only when they look different (hover, press, focus, title, size), from the
  frame or from the event that changed them. Fullscreen (no title bar),
  frames go to the window surface itself and the subsurface is emptied; a
  frame read back empties it too.
- **Falling back**: before the first frame the renderer exports a small
  buffer and has the compositor import it. Without `zwp_linux_dmabuf_v1`,
  without the export extensions, without a format and modifier both sides
  take, or when the compositor fails the import, the window's frames are read
  back and presented through `wl_shm` as before, and stderr says why once
  (`stipple: Vulkan can't present to the Wayland window (…); reading frames
  back`). `STIPPLE_WAYLAND_DMABUF=0` forces that.

When it works, stderr says so once, with what was chosen:

```text
stipple: presenting with Vulkan to the Wayland window through linux-dmabuf (XB24, modifier 0x0, 1 plane)
```

Run locally against a small scripted compositor (it maps `LINEAR` buffers
and checks what they show): Vulkan on an NVIDIA driver (modifiers, linear
`XBGR8888`, and `ARGB8888` through the swizzle), GLES on Mesa's llvmpipe
(linear) and on NVIDIA's EGL (its block-linear modifier, where the
compositor takes it), with frame pacing, a resize, the compositor refusing
the buffer and an unknown modifier (both read back). Then, against the same
compositor grown with `wl_subcompositor` and `wp_linux_drm_syncobj_v1` (it
waits for each acquire point on its own import of the timeline and signals
release points with the DRM ioctls): explicit sync with Vulkan's and with
GLES's fences on NVIDIA and with llvmpipe's native fence (every acquire
point signalled, frames complete); client-side decorations (title bar in
the window surface, frames in the subsurface at the content's corner, its
input region empty, the window geometry around both), going fullscreen and
back with and without explicit sync; the GLES swizzle to `XRGB8888` on
llvmpipe (mapped, the same image as `XBGR8888`) and on NVIDIA's EGL; a
scan-out tranche preferred; the main device matched (render and primary
node) and a foreign one taking `LINEAR` only. CI runs widgetsdemo
and framepacing under sway on a `vkms` virtual display (its DRM backend and
GLES renderer, on llvmpipe), the app on lavapipe and llvmpipe (Mesa exports
through `udmabuf`), screenshots it with `grim` and checks the frames come at
the display's 60 Hz (`visual-gpu-present`, required; passing with both), noting whether that sway offers explicit sync (the runner's
sway 1.11 offers `linux-drm-syncobj` only when its renderer and DRM device
do timeline syncobjs, which `vkms` with llvmpipe doesn't: no driver a
runner has does, `vkms` and `vgem` lack `DRIVER_SYNCOBJ_TIMELINE`, so no
compositor in CI can offer it; the step checks it's used should one ever
do); and widgetsdemo
under headless Weston 14 (no `xdg-decoration`, `linux-dmabuf` from its GL
renderer on llvmpipe, no explicit sync), checking Stipple draws the
title bar and the GPU frames go in the subsurface through `linux-dmabuf`,
with Vulkan (lavapipe) and GLES (llvmpipe), screenshotting it with
`weston-screenshooter` (required).

Explicit sync against a real compositor: sway 1.11 (wlroots 0.19) built
from source, its headless backend with the GLES renderer on an RTX 5080's
render node (NVIDIA 595, `EGL_ANDROID_native_fence_sync` and
`DRM_CAP_SYNCOBJ_TIMELINE`), which offers `wp_linux_drm_syncobj_manager_v1`.
Vulkan and GLES both find the main device, use explicit sync (`frames go to
the Wayland compositor with explicit sync (a GPU fence as the acquire
point)`), and with `STIPPLE_WAYLAND_DEBUG` log each commit's points
(`explicit sync: buffer … acquire point 3, release point 4`): buffers come
back once sway signals their release points and are drawn into again (two
or three buffers in turn over 240 frames), framepacing runs at the 60 Hz
output from the frame callbacks, and grim's screenshot shows the widgets
demo whole; the same with a title bar Stipple draws (that sway built
without `xdg-decoration`), the GPU frames in the subsurface with explicit
sync. No bug turned up.

## Frame pacing

Animation frames come from the frame clock (`stipple::platform::frame`, see
[Animation](animation.md#where-frames-come-from)): a view that animates asks
for a frame, the display source ticks at the next refresh, and the app
builds and presents. When nothing asks, no source is armed, nothing is
presented and the event loop doesn't wake: an idle app does no GPU work at
all (a frame with no damage isn't drawn either). What paces each frame:

| Platform | CPU frames | GPU frames |
|---|---|---|
| X11 | Present's `PresentNotifyMSC`, a `CompleteNotify` at the window's next vblank, on a connection of the clock's own | the same, the swapchain FIFO (Vulkan) or EGL's swap interval behind it |
| Wayland | `wl_surface.frame`, requested with each commit | the same, requested with each `dma-buf` commit (or `wl_shm` one, read back) |
| Windows | `DwmFlush`, DWM's composition pass | the swap chain's frame-latency waitable object, after a present |
| macOS | `CVDisplayLink` | the same, into a display-synced `CAMetalLayer` |
| iOS | `CADisplayLink` | the same |
| Android | `AChoreographer` | the same |
| Web | `requestAnimationFrame` | the same, into the canvas |

On X11 the Present clock runs on a thread with its own connection, so the
backend's connection never sees Present's generic events: armed, it asks for
the vblank after the last one it saw (at once if that has passed) and ticks
when the notify comes. Without Present it isn't installed and the timer
paces frames at RandR's refresh, as before (`STIPPLE_X11_PRESENT_CLOCK=0`
forces that). On Windows, once a window has a swap chain, the clock's thread
waits on (a duplicate of) its waitable object after each present instead of
calling `DwmFlush`, and hands the signal it consumed to the renderer, which
then draws without waiting again: the frame is drawn exactly when the swap
chain has room for it. A frame with nothing presented since falls back to
`DwmFlush`.

The display's refresh comes from what the platform reports, each logged and
used to pace the fallback timer: RandR's mode and Present's UST/MSC over 60
vblanks (X11), `wl_output.mode`, `VK_GOOGLE_display_timing`, `CVDisplayLink`'s
nominal period, `UIScreen.maximumFramesPerSecond`. The clock also measures
the refresh it sees: the median gap between back-to-back ticks over the last
16 (`FrameStats::measured_interval`). A source that doesn't deliver a
requested frame within two refreshes is backed up by the timer, and one that
misses three in a row is no longer waited for, as before.

With `STIPPLE_DEBUG_FRAMES=1` the clock logs the reported and measured
refresh and, once a second while frames are presented, how many there were
and where they came from:

```text
stipple: frame pacing: Present reports a 16.66 ms refresh (60.0 Hz)
stipple: frame pacing: Present ticks every 16.71 ms (59.8 Hz), measured
stipple: frames: 60 presents in 1.00 s (60.0/s): 60 from the display (Present), 0 from the timer, 60 wakeups
```

Games are paced the same way: `App::game_loop`'s update runs when the
clock delivers a frame, and the frame it repaints goes through the same
present (`spritedemo --selftest` prints the presents' mean and longest
times and where the frames came from). On Xvfb, 60 frames a second from
Present with the CPU and with GLES on llvmpipe; with Vulkan on NVIDIA's
driver (which has no DRI3 on Xvfb) a 1280×720 present takes about 20 ms
and the game runs at about 50.

An idle app logs nothing. The `framepacing` example animates for three
seconds, then idles for three, and checks the presents came at roughly the
display's rate and that the idle app presented nothing and never woke. CI
requires it on Xvfb (CPU, and in `visual-gpu-present` with Vulkan on
lavapipe and GLES on llvmpipe), under headless sway (CPU) and under sway on
`vkms` (Vulkan and GLES through `dma-buf`s), on Windows (CPU and Direct3D
11) and on macOS (CPU and Metal). Run locally on
Xvfb with the CPU, GLES and Vulkan: 60 presents a second from Present, none
and no wakeups idle.

## Occlusion

A window nobody can see draws no frames. Each backend reports a window
becoming fully hidden, and visible again, as `Event::Occluded`:

| Platform | Hidden when | Checked |
|---|---|---|
| macOS | `windowDidChangeOcclusionState:` without `NSWindowOcclusionStateVisible` (minimized, covered, on another Space, the display asleep) | CI miniaturizes `framepacing` on the CPU and on Metal, required |
| iOS | the app in the background (`Lifecycle::Background`, as before: UIKit posts it once every scene is) | lifecycle tests |
| Windows | `IsIconic`, or cloaked (`DWMWA_CLOAKED`: another virtual desktop), read on resize, move, paint and focus changes; and a swap chain's `DXGI_STATUS_OCCLUDED` from `Present` | CI minimizes `framepacing` on the CPU and on Direct3D 11 (WARP), required: 0 presents in 3 s hidden, 60 (CPU) and 46 (WARP) in the second back |
| X11 | unmapped (iconified by an ICCCM window manager), `_NET_WM_STATE_HIDDEN`, or `VisibilityNotify` saying `FullyObscured` (never under a compositing manager) | locally under xfwm4 on Xvfb (CPU, Vulkan and GLES on NVIDIA); CI under openbox, required |
| Wayland | `xdg_toplevel`'s `suspended` state (`xdg_wm_base` version 6, now bound up to 6), or a frame callback unanswered for 500 ms (sway, which has no `suspended`; see below) | `suspended` against the scripted compositor; the frame callbacks locally under sway 1.11 (a workspace switch, on the CPU, Vulkan and GLES, with and without a title bar Stipple draws) and in CI under sway, required |
| Android | the activity's window destroyed (`onNativeWindowDestroyed`) until a new one comes | compile-checked |
| Web | the canvas out of view or the tab hidden (an `IntersectionObserver`, `visibilitychange`), as before | headless Chrome |

A hidden window's wakes still run the app's updates and timers, but
nothing is built or presented, on the CPU or the GPU: what changed is
drawn, whole, when it shows again. Once every window is hidden the frame
clock is suspended too (as in the background), so no display source is
armed and the event loop sleeps until an event or a timer. A swap chain's
`DXGI_STATUS_OCCLUDED` stops only that window's frames, not the clock, and
any event for the window but a wake (a repaint the system asks for, a
resize, focus, input) ends it, since no API says when such a window shows
again. `framepacing --hidden SECS` minimizes its own window while
animating and checks nothing is presented meanwhile and that frames come
back once it's restored (it needs a window manager on X11):

```text
framepacing: hidden: 0 presents, 0 wakeups in 3.00 s; shown again: 60 presents in 1 s
```

`STIPPLE_DEBUG_WINDOWS=1` logs each change (`occluded 0x… true`).

**A display that takes no frames.** With the display asleep (DPMS) a
window isn't hidden, as X11 sees it, but NVIDIA's driver holds each FIFO
present of a Vulkan swapchain for about a second, on the thread that
handles the window's events. The Vulkan executor times what blocks in a
present (acquiring the image, `vkQueuePresentKHR`): a display paces those
by its refresh, so after two in a row that took 250 ms or more
(`gpu::renderer::PresentStall`) it answers that the window's presents are
stalled and for how long. The window is then hidden as by
`DXGI_STATUS_OCCLUDED` (its frames stop, the clock runs on), with one
difference: a wake at that time tries a frame again, a second later at
first, then two and four seconds apart while the tries keep blocking, and
the first that doesn't block has frames flowing again. Between tries the
executor presents nothing, whoever asks, so an event for the window can't
block either. A swapchain image that doesn't come within a second counts
as a present that blocked. This is checked on the decision
(`presents_that_block_stop_the_frames_and_are_retried_less_often`, on the
test clock) and on a stand-in GPU
(`a_window_whose_presents_block_tries_a_frame_when_told`), and
`framepacing` on Vulkan still presents 60 a second under Xvfb; it has not
been watched with a display actually asleep.

**Many Vulkan devices at once.** Setting up and tearing down a Vulkan
executor take a process-wide lock (`vk::exec::Lifecycle`): NVIDIA's driver
(595.99) hangs in its teardown, and now and then crashes, when several
threads each create and destroy an instance and a device at the same
time, which the `gpu::` tests do (a renderer per test thread) and an app,
with one renderer for its windows, doesn't. Frames aren't serialized. The
same driver gives a process 64 devices at most (`vkCreateDevice` fails
with `VK_ERROR_INITIALIZATION_FAILED` for the next).

On Wayland, a compositor that hides a window without `suspended` (sway 1.11
on a workspace switch) only stops answering its frame callbacks, and the
frame clock's fallback timer (meant for a compositor that skipped a
callback) would keep an animating window drawing at about 30 frames a
second. So each window keeps the frame callback of one of its commits
outstanding (`backend/wayland/visibility.rs`), and one unanswered for
500 ms, timed from the commit, means the window is hidden; the answer,
which the compositor sends once it draws the window again, means it shows.
A frame the app is slow to draw doesn't count (the callback goes with the
commit), and a compositor would have to leave a window it shows undrawn
for half a second for a false alarm, which the next answer ends. Where the
compositor does send `suspended` it still counts, and its resuming the
window is believed (the callback is timed afresh). An idle window asks for
no callbacks, so it's reported only if the hide catches one outstanding.
Under sway (CPU, Vulkan and GLES on NVIDIA, and in CI): about 500 ms of
frames after the switch, then `occluded 0x… true (frame callback)` and
nothing presented, no wakeups; back on its workspace,
`occluded 0x… false (frame callback)` and 60 frames a second again
(`framepacing --hidden 3 --hide-cmd "swaymsg workspace 2" --show-cmd
"swaymsg workspace 1"`).

Once the frame that answers the configure suspending it has gone out, a
suspended Wayland window commits nothing: no frames (to its surface or,
under a title bar Stipple draws, to the subsurface its GPU frames go in),
and no redrawn decorations either (a focus or hover change while suspended
is drawn once it shows again). Checked against the scripted compositor:
one commit after `suspended`, none in the next two seconds of an animating
window, frames again once it's resumed.

## OpenGL ES on a window

Where there's no Vulkan, the GLES2 executor presents too: on the first frame
for a window it moves its context to an EGL display on the window system
(EGL's XCB platform, `EGL_EXT_platform_xcb` in Mesa 21 and later, on the
GPU's own libxcb connection, on X11; the one display on Android), picks the
first window config the window's surface takes, and from then on draws each
frame into its offscreen target, then that target into the window surface
as one quad flipped to the window's rows, and swaps (with
`eglSwapBuffersWithDamageKHR`/`EXT` naming what changed, where EGL has it).
No read-back. Read-backs
(tests, `render_scene_scaled`) keep working on the same context without a
surface. Where EGL takes no context without a surface (no
`EGL_KHR_surfaceless_context`: the Android emulator's `libEGL_emulation`
answers `EGL_BAD_MATCH`), the context is current on a 1×1 pbuffer instead
whenever it draws to no window, and the window config is one that makes
pbuffers too; everything is still drawn into framebuffer objects. CI's API
34 emulator starts `androiddemo` built with `gl` and checks it presents with
GLES (required; it passes locally with `-gpu swiftshader_indirect` too).

On Android a window's extended-range frame ([HDR output](#hdr-output)) is
drawn into `RGBA16F` targets (a GLES 3 context that renders to them) and
presented to a window surface of a half-float config
(`EGL_EXT_pixel_format_float`) in scRGB (`EGL_GL_COLORSPACE_SCRGB_EXT`,
the frame's values as they are) or, failing that, linear scRGB, the last
quad then decoding them (the sRGB transfer undone, carried on past 1). A
context draws into such a surface where it was made without a config
(`EGL_KHR_no_config_context`, as Android's own renderer does for its
wide-color windows): the first extended-range frame moves it to one where
the display makes it, its caches starting over once. The window takes one
surface at a time, so the other kind is let go of before one is made.
Should any piece be missing, the window's frames are drawn SDR from then
on; a transparent window's, and an X11 window's, always are.

## How close it is to the software renderer

Unit tests (`src/gpu/compare.rs`) draw the same scenes both ways, on GLES2,
Vulkan, Metal or Direct3D 11, and compare them pixel by pixel: boxes, paths, images, clips, layers (translated, rotated,
scaled, translucent and nested), text, a canvas, a whole app through
`App::render_with`, and a screen of controls under `Theme::native()`, at
scales 1, 1.5 and 2. On Windows that screen has the controls uxtheme draws,
and the test also checks that they differ from the self-drawn ones, that a
second frame uploads none of them again, and that dropping the OS-drawn
bitmaps uploads them anew. AppKit and UIKit draw only on the main thread,
which a test isn't on: there `nativegallery --gpu-check` (built with a GPU
feature) renders the native gallery both ways on the main thread, at the
same scales and tolerance, and prints `nativegallery gpu: ok`. On Mesa's llvmpipe the mean
difference per channel stays under 0.25 of 255, with no pixel off by more than
64 in any of them (the tests allow a mean of 0.5 to 1 and a handful of edge
pixels). On Metal the mean stays under 0.23, with at most one such pixel in
the corpus. The corpus has rounded clips too (`round-clip`,
`rounded-images`, `discs`, `nested-round-clips`: a card clipping what
overflows it, pictures with rounded corners, round avatars, and rounded
clips nested around a plain one and three deep). Vulkan through MoltenVK on the same Mac gives Metal's numbers to
the last digit; CI runs the corpus on Vulkan under Mesa's lavapipe. Edges can differ by a shade where the two antialias differently, an
upright clip at a fractional pixel is rounded to the nearest pixel instead of
blended, and glyph positions are rounded to a sixteenth of a pixel.

Further tests draw an app with `App::renderer(Renderer::Gpu)`, lose the
device mid-run and check the frame falls back to the CPU and the GPU comes
back, and (on a stand-in device) that a second loss leaves the app on the CPU.

The tests skip when there is no device, and fail instead when
`STIPPLE_REQUIRE_GPU` is set. `STIPPLE_GPU_DUMP=<dir>` writes both frames of
each comparison there.

```sh
STIPPLE_REQUIRE_GPU=1 cargo test --features gl --lib gpu::   # Linux, GLES
STIPPLE_REQUIRE_GPU=1 cargo test --features vk --lib gpu::   # Linux, Vulkan
STIPPLE_REQUIRE_GPU=1 cargo test --features mtl --lib gpu::  # macOS
STIPPLE_REQUIRE_GPU=1 cargo test --features vk --lib gpu::   # macOS, MoltenVK
STIPPLE_REQUIRE_GPU=1 cargo test --features d3d --lib gpu::  # Windows
```

With `STIPPLE_RENDERER` set, the comparisons draw on the API it names
(`vulkan`, `gl`, …; unset, the platform's first that starts), so a build with
several can be tested on each. It doesn't reach the apps the tests make:
there the override an app reads is the test's own, one per thread and unset
unless the test sets it (`app_gpu::test_env`, as the tests' clock is
`platform::time`'s), so the suite passes with the variable unset, `gl`,
`vulkan` or `software`, and the CPU baselines stay on the CPU.

CI's GPU job runs them under Mesa's llvmpipe (GLES) and lavapipe (Vulkan) and
screenshots `gpuwindow` under Xvfb; the `visual-gpu-present` jobs screenshot
`widgetsdemo` presented straight to an Xvfb window with each of Vulkan and
GLES, and to a Wayland window (sway on `vkms`, and headless Weston with
client-side decorations) through `dma-buf`s; the
Android emulator run (API 34) starts the demo built with `vk`, then with
`gl`, and checks it presents with each, and the camera job runs
`cameraview` with each, its preview drawing the camera's buffers (both
required); `gpu-android` runs the corpus itself on that
emulator with GLES and Vulkan, and `gpu-ios-sim` with Metal in the iOS
simulator, each as a test executable (`tools/gpu-mobile.sh`; required); the macOS visual
job runs the corpus on the runner's Metal device, prints the frame times, and
screenshots `widgetsdemo` with `STIPPLE_RENDERER=metal`; the Windows visual
job runs them on WARP and screenshots `widgetsdemo` with
`STIPPLE_RENDERER=d3d11` (both required, having passed there). Both also
run `nativegallery --gpu-check`, the native theme on Metal and on Direct3D
11 against the CPU (required on both). They all upload the frames. The
`visual-gpu-present` jobs and the macOS and Windows visual jobs also run
`spritedemo --selftest` drawn with their GPU (it fails if pixels were
uploaded each frame) and `spritedemo --bench` on that GPU and on the CPU,
required.

## The default

`Renderer::Auto` draws on the GPU on a platform once its GPU path meets
Phase 6's exit criteria (ROADMAP 6h): it presents straight to the window,
matches the software renderer on the whole comparison corpus in CI, meets
the benchmarks' targets on a hardware GPU (`gallery_4k` and `sprites_10k`
within 4 ms, `transition` frames within 8.3 ms at the 95th percentile;
[performance](performance.md#baselines-and-budgets)), and falls back to
the CPU in tests when the device is lost or there is none. Where each
stands (updated January 2027).

| Criterion | macOS | iOS | Windows | Linux, X11 | Linux, Wayland | Android | Web |
|---|---|---|---|---|---|---|---|
| Presents straight to the window | **met**: Metal into a `CAMetalLayer`; CI screenshots `widgetsdemo` on the runner's (paravirtual) Metal, blocking; run on an M5 Max | **unverified**: the window's Metal layer is compile-checked only, never presented to on a device or the simulator (the executor itself runs there: see below) | **met on WARP only**: CI screenshots `widgetsdemo` on Direct3D 11 and paces it (both required); never run on a hardware GPU | **met**: CI presents with Vulkan (lavapipe) and GLES (llvmpipe) on Xvfb, required; run locally with Vulkan and GLES on an RTX 5080 (Xvfb, 60 presents a second), and on a real X server with Vulkan on it (Xorg 21.1.24, NVIDIA 595.99.02; below) | **partly**: `dma-buf`s for every window (under a title bar Stipple draws, in a subsurface), explicit sync where the compositor has `linux-drm-syncobj`; CI under sway on `vkms` and headless Weston (client-side decorations), required, and under headless Mutter (Stipple's title bar, the GPU's frames in a subsurface under it) and KWin (server-side decorations), Vulkan and GLES each presenting `dma-buf`s at 60 frames a second, required; never on a hardware GPU there; locally under sway 1.11 on an RTX 5080 with explicit sync (Vulkan and GLES), which no CI compositor can offer (no runner DRM driver does timeline syncobjs) | **met on the emulator only**: Vulkan and GLES on API 34, required | **met**: WebGPU or WebGL2 into the canvas |
| Matches the CPU on the corpus in CI | **met**: `visual-macos`, Metal, blocking | **met on the simulator**: `gpu-ios-sim` spawns the corpus in CI's simulator (required); passed locally in the iOS 27 simulator, whose Metal is the Mac's GPU (an M5 Max; 107 tests, every comparison within tolerance, none fixed for it); never on an iPhone | **met on WARP**: `visual-windows`, required (93 tests) | **met**: `visual-gpu`, GLES on llvmpipe and Vulkan on lavapipe, blocking; also run locally on the RTX 5080 (123 and 124 tests with the app's; 47 comparisons each, mean at most 0.56) | **met** (the same executors as X11) | **met on the emulator**: `gpu-android` runs it with GLES and Vulkan on API 34 (SwiftShader, required); passed locally on an API 35 arm64 emulator with both, on SwiftShader and on the host's GPU (an M5 Max through the emulator's gfxstream and MoltenVK; 106 tests each); never on a phone | **met, non-blocking**: `gpucompare.html` in headless Chrome (SwiftShader, flaky) |
| Benchmarks meet their targets on a hardware GPU | **met** on an M5 Max: 0.76 ms, 2.6 ms, 3.5 ms (locally; CI's runner has no hardware GPU) | **unverified** on an iPhone; in the simulator on an M5 Max: 0.96 ms, 3.1 ms, p95 5.6 ms (locally, `tools/gpu-mobile.sh ios-sim bench`; within the targets, but the simulator's Metal is a desktop GPU) | **unverified**: no hardware GPU run | **met** on an RTX 5080 with Vulkan (0.19 ms, 0.96 ms, p95 3.84 ms) and GLES (0.21 ms, 1.06 ms, p95 3.50 ms) | as X11 (the same offscreen benchmark) | **unverified** on a phone; on an emulator over an M5 Max: Vulkan 1.6 ms, 5.2 ms, p95 6.7 ms; GLES 13 ms, 17 ms, p95 8.4 ms (locally, `tools/gpu-mobile.sh android bench`; through the emulator's translation, not a phone's GPU) | **unverified** for the benchmark (it runs on the CPU in the module); a 2560×1600 widget frame takes 2.8 ms on WebGPU on an M5 Max |
| Device loss and a missing GPU fall back in tests | **met**: `compare.rs` loses the runner's Metal device (blocking); the App's fallback on a stand-in | **met in the simulator**: `compare.rs` loses the Metal device there (locally; `gpu-ios-sim`, required); the App's fallback on a stand-in | **met on WARP** (`visual-windows`, required) | **met**: on lavapipe (blocking) and the RTX 5080 (locally) | **met** (the same executors) | **met on the emulator**: `compare.rs` loses the GLES and the Vulkan device (locally; `gpu-android`, required); the App's fallback on a stand-in | **met, non-blocking**: two lost devices in headless Chrome |
| **`Auto` draws on the GPU** | **yes**, on a hardware Metal device | no | no | **yes**, on a hardware Vulkan device | **yes**, on a hardware Vulkan device (run on one so far: sway on NVIDIA, locally) | no | **yes**, on a hardware GPU (since 6e) |

So `Auto` draws on the GPU on macOS (Metal), on Linux (Vulkan, X11 and
Wayland windows alike), and in a browser, and only on a hardware GPU. iOS,
Windows and Android haven't run their GPU paths on the hardware `Auto`
would pick (a phone, a Windows PC with a GPU), so they stay on the CPU:
iOS's and Android's executors match the CPU in the simulator and the
emulator, and meet the targets there on the Mac's GPU, but neither is a
phone's GPU, and iOS hasn't presented to a window on the GPU yet
(`tools/gpu-mobile.sh` runs the corpus and the benchmark on a connected
Android phone as on the emulator). Wayland's rests on less than X11's: its
`dma-buf` path presents every window straight (a window with a title bar
Stipple draws too, its frames in a subsurface under it; nothing is read
back), but has run on a real compositor with a hardware GPU only locally,
under sway on NVIDIA (explicit sync included); AMD and Intel, and Mutter
and KWin on a hardware GPU, are yet to be tried (CI runs Mutter and KWin
headless on Mesa's software GPUs only, where `Auto` stays on the CPU
anyway). Where a compositor takes none of the GPU's `dma-buf`s, or has no
`linux-dmabuf`, `Auto` draws that window on the CPU. GLES stays an explicit
choice on Linux. It meets the [offscreen targets](performance.md) on the
RTX 5080, but on that GPU's own X server it reaches a window only through
Mesa's llvmpipe (below).

How `Auto` decides, in a build with the platform's feature (`mtl`, `vk`;
`gpu` on the web):

- A window whose backend hands out a GPU layer (an X11 window's, a Wayland
  window's where the compositor offers `linux-dmabuf`, a Metal layer) gets
  the GPU renderer, set up on its first frame. If its device
  is a software one (`gpu::is_hardware_device`: not llvmpipe, lavapipe,
  softpipe, SwiftShader, WARP, a paravirtual device, or a device without a
  name), it's let go and the window draws on the CPU from then on;
  `STIPPLE_RENDERER=gpu` (or `Renderer::Gpu`) still draws on it. CI's
  runners all have software GPUs, so there `Auto` draws on the CPU.
- A window without a GPU layer, one the GPU can't present to (a Wayland
  compositor that imports none of its `dma-buf`s), and frames that would be
  read back (`App::render_once`, tests, the benchmark's CPU runs) draw on the
  CPU: `Auto` never reads back.
- A GPU that doesn't start, or is lost twice, leaves the app on the CPU, as
  with `Renderer::Gpu`.
- `STIPPLE_RENDERER`, `App::renderer(Renderer::Software)` and
  `App::render_with` win over all of this.

`src/app_gpu/auto_tests.rs` checks each of these on a stand-in GPU and
window; `compare.rs`'s device-loss test runs on each real backend CI and
the local machine have (Metal, Vulkan, GLES, Direct3D 11). Run with
`STIPPLE_RENDERER` unset on X11 with an RTX 5080: `stipple: drawing with
Vulkan (the default here)`, presenting straight to the window; with no
Vulkan driver (`VK_ICD_FILENAMES` pointing nowhere), `the GPU renderer is
unavailable …; drawing on the CPU`, and the same 60 frames a second.

On a real X server (December 2026: Xorg 21.1.24 with Xfwm4 and no
compositing manager, a 3840×2160 display at 60 Hz, an RTX 5080 on NVIDIA's
595.99.02 driver), with `STIPPLE_RENDERER` unset, `vulkan` and `gl`:

- The corpus and the device-loss tests pass on both APIs on the hardware
  device (`cargo test --features vk --lib -- gpu:: app_gpu`, then `gl`:
  123 and 124 tests, 47 comparisons each, the mean difference at most 0.56
  of 255 and 0.09 on average, under 0.5% of a frame's pixels off by more
  than 64).
- `Auto` picks Vulkan (`drawing with Vulkan (the default here)`, on
  `NVIDIA GeForce RTX 5080` as `spritedemo --selftest` names it) and
  presents straight to the window: `widgetsdemo` (within 0.1 of the CPU's
  frame on average, also after a resize to 900×620), `spritedemo
  --selftest` (240 frames at 58 to 60 a second, nothing uploaded after the
  warm-up), `glass` at 0, 70 and 100% (opaque without a compositing
  manager, the background as the CPU draws it), `multiwindow --selftest`
  (each window within 0.02 of the CPU's), and `framepacing`: 180 presents
  in 3.00 s paced by Present's vblank, none while idle, none while
  minimized (`--hidden 3`) and 60 a second again once restored. With no
  Vulkan driver it says so and draws on the CPU.
- The benchmark on Vulkan: `gallery_4k` 0.31 ms, `sprites_10k` 1.02 ms,
  `transition` p95 3.1 ms, within the targets; on GLES (offscreen, the
  NVIDIA device): 5.0 ms, 6.1 ms, p95 3.0 ms. The first two GLES timings
  included a full read-back, removed in January 2027.
- `STIPPLE_RENDERER=gl` on a window doesn't reach the NVIDIA device:
  NVIDIA's EGL returns no display for `EGL_EXT_platform_xcb` on its own X
  server, glvnd falls through to Mesa, and the window is drawn by llvmpipe
  (`drawn with llvmpipe`), correctly and at the display's rate. GLES on
  that GPU's X11 windows would take EGL's Xlib platform, which Stipple
  doesn't use.
- With the display asleep under DPMS, the driver answers
  `PresentNotifyMSC` at once with MSC 0: the frame clock now takes a
  notify short of the MSC it asked for as no vblank and lets its timer
  pace the frames (58 a second on the CPU and llvmpipe; they ran as fast
  as the server answered before, some 15 000 a second). A Vulkan
  swapchain presents once a second then (the driver holds FIFO presents
  back while no display is on), which blocked the thread that handles
  events: presents that block now stop the window's frames, with a try
  every few seconds ([Occlusion](#occlusion)); not yet watched with the
  display asleep.

The session's screen saver covered the screen during these runs (a window
under it is `Event::Occluded` and presents nothing, as it should), so each
window was redirected to an offscreen pixmap through Composite, as a
compositing manager redirects it, and its contents read from there.
Presenting to an unredirected window on a lit screen, and a translucent
window blended by a compositing manager, haven't been watched on a
hardware GPU yet.

## Not done yet

The plan for hardware rendering on every platform, presented straight to the
window, is Phase 6 in the [roadmap](../ROADMAP.md#phase-6--hardware-rendering).
Today:

- GLES2, Vulkan, Metal, Direct3D 11, WebGPU and WebGL2 execute the scene.
- Metal, Vulkan and GLES (X11, Android, and Wayland as `dma-buf`s),
  Direct3D 11 and the web (into the canvas) present straight to the window.
  On Wayland, explicit sync has run against one real compositor, locally
  (sway 1.11 on NVIDIA; CI's can't offer it, no runner's DRM driver does
  timeline syncobjs), and the formats come from
  the default feedback only (not the surface feedback a compositor updates
  when a window could be scanned out, so a format isn't chosen again then).
- The X11 and Android present paths (Vulkan and GLES) have been
  compile-checked and run in CI only, under Mesa's software drivers and the
  emulator; the Vulkan swapchain code has run on macOS through MoltenVK.
- Direct3D 11 is exercised by CI on WARP; it hasn't been tried on a
  hardware GPU yet.
- `Renderer::Auto` draws on the GPU only on macOS, Linux (X11 and Wayland)
  and the web, on a hardware GPU ([The default](#the-default)): iOS,
  Windows and Android haven't met the exit criteria. The Linux default
  rests on one hardware GPU (NVIDIA: X11 on Xvfb, where its driver has no
  DRI3, and Wayland under sway); AMD and Intel, a real X server, and Mutter
  and KWin on a hardware GPU are yet to be tried.
- Occlusion ([Occlusion](#occlusion)) has run on X11 and, in CI, on
  Windows and macOS; Wayland's
  stalled frame callbacks under sway (locally, and in CI, required),
  its `suspended` state against the scripted compositor only; Android's is
  compile-checked only, and a window covered by others is
  reported only on X11 without a compositing manager, on macOS, and by a
  Direct3D 11 swap chain.
- On iOS the Metal executor runs the corpus in the simulator (locally and
  in CI's required `gpu-ios-sim`), but presenting to a window's Metal
  layer is compile-checked only, and nothing has run on an iPhone.
- [HDR output](#hdr-output) hasn't been seen on an HDR display: a test
  presents an extended-range frame to an off-screen Metal layer and reads
  its half floats back, and one on WARP draws an scRGB frame off screen
  and reads back what the decode wrote; Direct3D 11's switch of a
  window's swap chain to half floats in scRGB has run nowhere, and
  Vulkan's and GLES's (Android) and WebGPU's output sides are
  compile-checked only, their choices (the swapchain format, the EGL
  extensions, what the page says) tested as plain functions. A Wayland or
  X11 window, and WebGL2, draw a window that asks for it in SDR.
- Only frames presented to a window are redrawn in part; a frame that is
  read back (`render_once`, the native benchmark's GPU runs, a Wayland
  window that can't take `dma-buf`s) is
  drawn whole. The partial presents of Direct3D 11, Vulkan and GLES (X11,
  Android) have been compile-checked and run in CI only; the partial
  redraw itself is checked on every backend by the comparison tests.
- Embedded-content viewports: on a read-back frame the app blits registered
  content over the placeholder, as on the CPU path; presenting straight to
  the window, a `Pixmap` is drawn as an image, uploaded every frame, and an
  external image is imported (see
  [External images](#external-images-without-a-copy), with what of it has
  run where).
