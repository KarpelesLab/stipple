# Images and SVG

Use `image` for a bitmap, `animated_image` for playback and `svg` for vector graphics. Everything is
decoded by the [`oxideav`](https://github.com/OxideAV) stack, the same pure-Rust
media stack Stipple renders with; Stipple uses no other image library.

<!-- live: imagedemo -->

```rust
use std::sync::Arc;
use stipple::prelude::*;

struct State {
    photo: Arc<Pixmap>,
    logo: Arc<Svg>,
}

let state = State {
    photo: Arc::new(Pixmap::decode(include_bytes!("photo.png"))?),
    logo: Arc::new(Svg::parse(include_bytes!("logo.svg"))?),
};

// In the view:
row(vec![
    image(&state.photo).width(128.0),       // height follows the aspect ratio
    svg(&state.logo).width(64.0).height(64.0),
    svg(&state.logo).fit(ImageFit::Cover).width(160.0).height(64.0).clip(),
])
```

`examples/imagedemo` shows both, and every fit mode. It reads them as
packaged files rather than compiling them in:

```rust
let sun = stipple::platform::assets().image("sun.png")?; // assets/sun.png
let logo = stipple::platform::assets().svg("logo.svg")?;
```

`include_bytes!` is fine for a few small images. For more, keep them as
files the app is packaged with (the APK's `assets/`, the bundle's, next to
the executable, on the web server) and load each when it's needed, off the UI
thread with `AppHandle::load_asset`; see
[Packaged assets](os-integration.md#packaged-assets).

## Sprite sheets and preview tiles

Keep the sheet in an `Arc<Pixmap>` and pass a source rectangle in its
original pixels. The layout uses the clipped tile's aspect ratio, so
a width of 89 displays this 178 × 100 preview at 89 × 50. Changing the
tile keeps the same texture.

```rust
use std::sync::Arc;
use stipple::geometry::Rect;
use stipple::prelude::*;

fn thumbnail(sheet: &Arc<Pixmap>, index: usize) -> Element {
    let x = (index % 10) as f64 * 178.0;
    let y = (index / 10) as f64 * 100.0;
    image(sheet).source(Rect::from_xywh(x, y, 178.0, 100.0)).width(89.0)
}
```

`source` supports bitmaps and YUV images. It rounds the edges to whole
pixels, clips to the picture, and draws nothing if the region is empty.
Use `sheet.crop(rect)` to copy the same pixels for export or editing.

## Formats

| Format | Crate | Notes |
|---|---|---|
| PNG, APNG | `oxideav-png` | stills and animation |
| JPEG | `oxideav-mjpeg` | baseline, progressive, lossless, arithmetic |
| GIF | `oxideav-gif` | stills and animation |
| WebP | `oxideav-webp` | lossy and lossless, stills and animation |
| BMP | `oxideav-bmp` | |
| SVG, SVGZ | `oxideav-svg` | rasterized by `oxideav-raster` |

`Pixmap::decode` sniffs the format through the `oxideav-image` gateway, over a
registry the codec crates above register into (`stipple::render::image_formats`).
For a format the stack has that Stipple doesn't register (HEIF, AVIF, TIFF, …),
build an `oxideav_core::RuntimeContext`, register that crate into it, and call
`Pixmap::decode_with(&ctx, bytes)`.

Stipple applies EXIF orientation when decoding a file, including rotated
and mirrored phone photos. The reported dimensions are the dimensions on
screen. This also applies to packaged images, animated images and
`remote_image` thumbnails, including reduced JPEG decodes. Apps that
already handle orientation or need stored pixel coordinates can use
`Pixmap::decode_unoriented(bytes)`. Raw frame and pixel conversions
keep their original coordinates.

SVG support is what `oxideav-svg` parses: shapes, paths, gradients, transforms,
`<use>`, clip paths, masks and CSS styling. `<text>` is skipped unless a font
resolver is installed in `oxideav-svg`. In the current release a gradient in
`objectBoundingBox` units (the default) draws as a flat color; give gradients
`gradientUnits="userSpaceOnUse"` and absolute coordinates.

## Animated images

Decode once, then keep the animation in state. The widget takes the
same size, fit and corner options as `image`. This example starts at the
first frame of the app's [animation timeline](animation.md).

```rust,no_run
use std::time::Duration;
use stipple::prelude::*;

let clip = stipple::platform::assets().animated_image("loading.webp")?;
App::new(clip, |clip, cx| {
    animated_image(cx, clip, Duration::ZERO).width(96.0)
}).run();
# Ok::<(), stipple::platform::AssetError>(())
```

To start later or replay, save `stipple::anim::now()` in the event handler
and pass that time in place of `Duration::ZERO`. The widget requests a
[delayed frame](animation.md) at each change and skips ahead if it
misses a frame. It holds the last picture when finished, or shows the
first under reduced motion. A still image requests no redraws.

- `AnimatedImage::decode(bytes)` reads GIF, APNG and WebP frame delays
  and play counts. A zero or missing delay lasts 100 ms. The default is
  one play when the file has no count. Use `set_plays(0)` to repeat
  forever or `set_plays(2)` to play twice.
- `AnimatedImage::from_frames` accepts pairs of `Arc<Pixmap>` and
  `Duration` for a sequence you already have. All frames must have the
  same dimensions.
- To scrub or pause, display `image(clip.frame_at(elapsed))`. Use
  `frame_index_at(elapsed)` for the current index, `next_frame_in(elapsed)`
  for the time left until a change and `duration()` for one play.

Every frame is a complete canvas in memory. A hundred 320 × 200 frames
take about 25.6 MB of RGBA pixels. `AnimatedImage::decode_limited(bytes,
8_000_000)` rejects files with over eight million pixels across all
frames. The limit counts pixels, so allow extra memory for decoding
and GPU textures. For larger or longer clips, see [video](video.md).

For a still preview, `Pixmap::decode` stops after one frame, as do
`assets().image` and `remote_image`. `Pixmap::decode_limited(bytes, n)`
applies the pixel budget to just that frame.

## Thumbnails

`Pixmap::decode_thumbnail(bytes, PhysicalSize::new(320, 180))` decodes
a still preview that fits in a 320 × 180 physical pixel box. It can
decode JPEGs at a fraction of their original dimensions. Other formats
are decoded at full size first. On an existing bitmap, use
`pixmap.thumbnail(bounds)` to get a smaller copy.

Both methods keep the aspect ratio, round to whole pixels and never
enlarge the image. They average the source pixels with alpha weights
so transparent edges retain their colour. A zero width or height gives
an empty thumbnail. To fill the entire box with cropping, see
`ImageFit::Cover` on the image widget.

## Frames from the rest of the stack

Pixels from elsewhere in `oxideav` (a decoded video frame, a filter's output)
come in as a `VideoFrame`:

- `Pixmap::from_video_frame(&frame, size, format)` converts any pixel layout
  the stack converts from (YUV, RGB, gray, palettes, 16-bit) to RGBA. Packed
  RGBA is a row copy.
- `Pixmap::from_owned_video_frame(frame, size, format)` takes ownership of
  the frame. RGBA rows keep their allocation, even with padding. For
  other formats the converter receives the original plane buffers.
- `ImageSource::from_video_frame(...)` does the same and wraps the result for
  `image(...)`.
- `Pixmap::to_video_frame()` goes the other way: a single packed-RGBA plane.
  Use `into_video_frame()` to transfer the pixels without copying, or
  `into_rgba8()` to take the byte vector alone. A pixmap carries no timestamp.
- `Pixmap::from_oxideav_image(&img)` takes an `oxideav_image::Image`.

The `oxideav` types are re-exported in `stipple::render::oxideav_bridge`.

## Frames an app decodes itself

For a single SDR frame, `Pixmap::from_yuv_planes(format, size, planes, space)`
reads borrowed 4:2:0 buffers directly into an opaque RGBA pixmap. Pass
`&[(&y, y_stride), (&uv, uv_stride)]` for NV12 or P010, or separate Y, Cb
and Cr buffers for I420 or I010. Each stride counts **bytes**, including
padding, even for 10-bit formats. Odd sizes round chroma dimensions up.
No padding is required after a plane's last row. Short buffers, missing
planes and strides shorter than a row return an error.
For another frame of the same dimensions, `pixmap.write_yuv_planes(format,
planes, space)` reuses the pixel buffer and leaves it intact on error.

A video an app decodes itself (its own decoder, a stream `stipple::video`
doesn't play) hands over a YUV picture each frame. Converting each to an
RGBA `Pixmap` costs a pass over every pixel on the CPU and, at 1080p, an
8 MB upload; a `YuvImage` is drawn from its planes instead. It holds a
4:2:0 picture in memory, `YuvFormat::I420` (Y, Cb, Cr planes), `Nv12` (Y,
then Cb and Cr interleaved) or their 10-bit forms `I010` and `P010` (16-bit
samples, the bits low and high), each plane with its stride, in a
`YuvColorSpace`: BT.601, BT.709 or BT.2020, full or limited ("video")
range. An HDR or wide-gamut picture says its `YuvTransfer` (PQ or HLG) and
`YuvPrimaries` (BT.2020) too: it is tone mapped and mapped to BT.709 as
it's drawn.

```rust
use std::sync::Arc;
use stipple::prelude::*;
use stipple::render::external::YuvColorSpace;
use stipple::render::{YuvFormat, YuvImage};

struct Player {
    frame: Arc<YuvImage>,
}

// Made once, at the stream's size and in its color space:
let frame = Arc::new(
    YuvImage::new(YuvFormat::I420, PhysicalSize::new(1920, 1080))
        .color_space(YuvColorSpace::Bt709Limited),
);

// On the decoder's thread, each picture written in place, then a new view:
frame.write(&[(y, y_stride), (u, u_stride), (v, v_stride)])?;
handle.update(|_| {});

// In the view:
image(&state.frame).fit(ImageFit::Contain)
```

- **Writing.** `write` copies a picture in (each plane's bytes and the
  bytes between its rows; the image keeps its own strides), `write_plane`
  one plane, `update` hands the planes over to be written in place (a
  decoder that writes into a buffer it's given), `write_video_frame` takes
  an `oxideav` `VideoFrame` (`YuvFormat::from_pixel_format` maps its
  `PixelFormat`). `YuvImage::from_planes` makes one of the app's own
  buffers, without a copy. A plane shorter than its rows need is an error,
  and nothing is written.
- **Versions.** Each write moves `version()` on, and each plane remembers
  the version it last changed at. An `ImageSource` made of the image
  (`image(&frame)` makes one) holds the version it had, so a view built
  after a new frame compares unequal and repaints the element: write, then
  ask for a view (`AppHandle::update`).
- **Drawing.** `image(...)` takes it like a bitmap (fit, padding, rounded
  corners); `Scene::draw_yuv_image(rect, &frame)` and
  `draw_yuv_image_region(src, dst, &frame, &options)` draw it in a canvas
  or a scene (a part of it, rotated, mirrored, tinted, faded, as
  `draw_image_region`).
- **On the GPU** (`App::render_with` with `stipple::gpu`) the planes are
  textures (`R8`, and `RG8` for NV12's chroma), kept by the image's
  identity, and only a plane whose version moved goes up again, into the
  texture it has: 1.5 bytes a pixel, 3 MB a 1080p frame, converted to RGB
  in the shader by the color space's matrix. 10-bit planes go up as half
  floats holding each sample's code (3 bytes a pixel), converted at full
  precision (a GLES 2 context narrows them to 8 bits). See
  [gpu.md](gpu.md#yuv-pictures-in-memory).
- **HDR.** `.transfer(YuvTransfer::Pq)` (or `Hlg`) and
  `.primaries(YuvPrimaries::Bt2020)`, as the stream signals them (H.273's
  transfer characteristics 16 and 18, colour primaries 9), tone map the
  picture to the SDR range as it's drawn: BT.2390's EETF from the
  picture's peak down to SDR white at 203 cd/m², BT.2020's primaries
  mapped to BT.709's in linear light, the same on every renderer (the
  steps are in [video.md](video.md#hdr)). `.peak_luminance(nits)` gives a
  PQ picture's peak, its stream's MaxCLL (else its mastering display's
  peak luminance); without it, a nominal 1000 cd/m². An SDR picture in
  BT.2020's primaries is only mapped to BT.709; one in BT.709's (the
  default) is drawn as its matrix gives it.
- **On the CPU** (the software renderer, `render_once`) the picture is
  converted to RGBA once per version (fixed point at the samples' depth,
  each 2×2 block's chroma; an HDR one's tone mapping through tables) and
  drawn as a bitmap; `to_pixmap()` gives that bitmap.

## Size and fit

An image sizes to its natural size in logical pixels: one logical pixel per
bitmap pixel, or the SVG's `width`/`height`. Set one of `.width()` / `.height()`
and the other follows the aspect ratio; set both to fix the box. `.fit(...)`
places the image in its box:

- `ImageFit::Contain` (default): scaled to fit, centered, letterboxed.
- `ImageFit::Cover`: scaled to cover, centered, clipped to the box.
- `ImageFit::Fill`: stretched to the box.

A bitmap is scaled when drawn, so it softens at high DPI unless it was decoded
at the higher resolution. An SVG is rasterized at the physical size of its box,
so it stays sharp at any scale; the last raster is cached.

## Rounded corners

An element's `radius` rounds the picture it shows, antialiased, as it rounds
its fill: a thumbnail on a card, a round avatar (a square with half its side
as the radius is a disc).

```rust
// A 16:9 thumbnail with 10 px corners, and a round avatar.
let thumb = image(&state.thumb).fit(ImageFit::Cover).width(320.0).height(180.0).radius(10.0);
let face = image(&state.face).fit(ImageFit::Cover).width(40.0).height(40.0).radius(20.0);
```

It's the box that is rounded, as CSS's `border-radius` rounds it: a picture
letterboxed by `ImageFit::Contain` keeps its own corners inside it, and with
padding the picture's corners are rounded by what of the radius the padding
leaves. A container that `clip`s its children clips them to its rounded box
when it has a radius, so a picture, a video or a canvas in a rounded card is
rounded with it, as are children that overflow the card:

```rust
let card = Element::layers(vec![image(&state.thumb).fit(ImageFit::Cover)])
    .width(320.0)
    .height(180.0)
    .radius(10.0)
    .clip();
```

Drawing a scene yourself, `Scene::push_round_clip(rect, radius)` clips what
follows to a rounded box (until `pop_clip`; clips nest), and
`Scene::draw_image_source_rounded` draws a picture with rounded corners. The
software renderer and the GPU renderers both draw the edge antialiased (see
[GPU rendering](gpu.md)).

## Pictures that arrive later

A feed's thumbnails come from the network as it scrolls. `remote_image`
shows what an `ImageLoader` has for a key (the app's own string, a URL
say): a placeholder while the bytes are on their way, the picture fading
in when they arrive, an error look when they can't be had. The network
stays the app's: the loader asks the app's code for each key's bytes.

```rust
use stipple::prelude::*;
use stipple::widgets::{ListState, VirtualList, virtual_list};

struct Feed {
    list: ListState,
    videos: Vec<Video>,
    thumbs: ImageLoader,
}

let feed = Feed {
    // ...
    // Run on the loader's threads, never on the UI thread.
    thumbs: ImageLoader::new(|url: &str| http_get(url)),
};

// In the view: a virtual_list builds the rows in view, each with its thumbnail.
let spec = VirtualList::fixed(s.videos.len(), 106.0).plain(true);
virtual_list(cx, &s.list, |s| &mut s.list, spec, |cx, r| {
    let video = &s.videos[r.index];
    let thumb = remote_image(&s.thumbs, &video.thumbnail_url)
        .fit(ImageFit::Cover)
        .width(160.0)
        .height(90.0)
        .radius(8.0)
        .view(cx);
    row(vec![thumb, label(cx, &video.title)]).gap(12.0).padding(Insets::uniform(8.0))
})
```

Keep the loader in the app's state; it's a cheap handle, so clone it into
handlers and threads. Its threads end when its last clone is dropped.

### Getting the bytes

- `ImageLoader::new(fetch)`: a blocking closure, given the key, returning
  the bytes or an error (any `Display`). It runs on the loader's own
  threads, as many as loads may run at once (`concurrent_loads`, 4 by
  default), started as they're needed: any blocking HTTP client, a file, a
  database.
- `ImageLoader::from_requests(start)`: the app starts each load itself and
  answers the `ImageRequest` later, from any thread, with
  `request.finish(result)`: an asynchronous client, or on the web the
  browser's `fetch`. With the `tokio` feature:

  ```rust
  let thumbs = ImageLoader::from_requests(move |request: ImageRequest| {
      let client = client.clone();
      stipple::core::runtime().spawn(async move {
          let result = client.get(request.key()).await; // the app's own client
          request.finish(result);
      });
  });
  ```

  A load counts against `concurrent_loads` until it's answered. A request
  dropped unanswered fails its picture (or, if it was cancelled, forgets
  it).
- **On the web** there are no threads: the loads run on the page's thread,
  through the app's event loop (each load, and each decode, in a turn of
  its own, as `AppHandle::update` runs work). A `new` loader's closure would
  stop the page while it waits, so use `from_requests` there, answered from
  the `fetch`'s callback.

### Decoding at the size shown

The bytes are decoded off the UI thread (on the web, on the page's), at
the size the picture is shown at, in physical pixels: give the size in the
spec (`width`, `height`), not on the element `view` returns (with a
width alone, the placeholder has no height until the picture comes: give
the element an `aspect_ratio` if the pictures' is known). A JPEG is
decoded at a half, a quarter or an eighth of its size when that's still
enough, through its decoder's DCT scaling (the full-size picture is never
made); then any format is averaged down to the size, weighted by alpha.
Never larger than the file's. A picture shown larger later (a detail page
after the feed) is decoded again, the smaller one shown meanwhile.

### What shows

| While | Shows |
|---|---|
| its bytes are on their way | the placeholder: the theme's faint fill, or `.placeholder(...)` a color, a picture of the app's (an `Arc<Pixmap>`: a generic thumbnail, a tiny blurred preview), an element (a spinner, an icon: centered if it has a size, else filling the box), or `Placeholder::none()` (the element's own fill, or nothing) |
| it arrives | the picture, fading in over the placeholder over 200 ms (`ImageLoader::fade`). A picture already loaded shows at once (a row scrolled back in), and every one does under [reduced motion](animation.md#reduced-motion) |
| it can't be had | `.error(...)` (the same kinds as a placeholder), or by default the placeholder with a broken-picture mark. With `.retry_on_tap()` a tap on it loads it again (off by default, so a card the picture is in keeps its taps) |

The fit, size and radius apply in every state: a rounded placeholder turns
into a rounded picture. `ImageLoader::state(key)` says where a picture is
(`NotLoaded`, `Loading`, `Ready(pixmap)`, `Failed(message)`); `retry(key)`
and `retry_failed()` ask again for failures, which are otherwise
remembered rather than fetched again each frame; `remove(key)` and
`clear()` forget; `stats()` tells what the loader holds and does
(`LoaderStats`: pictures and their bytes, loads queued, under way, failed
and cancelled).

### Loading ahead and refreshing

A gallery can warm the next thumbnail without adding an element to the
layout. Use the same dimensions and fit as the visible thumbnail. For
example, in a view with the next photo's key available:

```rust,no_run
# use stipple::prelude::*;
# use stipple::widgets::{ImageLoader, remote_image};
# fn warm(cx: &Cx<()>, thumbs: &ImageLoader, key: &str) {
remote_image(thumbs, key).width(96.0).height(64.0).prefetch(cx);
# }
```

Visible loads go first. A repeated request for a key shares its load.
Once fetched, a prefetched image uses the usual cache budget and can be
evicted. Keep the lookahead small. When the image is already ready,
`view(cx)` shows it immediately. Use `remove(key)` to cancel a prefetch.

When the server tells you a visible photo changed, call
`thumbs.refresh(key)` once. This bypasses the cached file and keeps the
previous picture on screen, including if the new fetch fails.
`thumbs.is_loading(key)` includes refreshes. On a low-memory warning,
`thumbs.trim()` drops encoded bytes, unused pictures and offscreen work
while keeping the visible pictures. It returns the byte count removed
from the cache. See the [image feed example](../examples/imagefeed/main.rs).

### Scrolling

Loads run a few at a time, the pictures shown most recently first: the
rows on screen now before the ones a fling went past. When a build of the
view ends, queued loads it no longer shows are dropped, except explicit prefetches (a
row that scrolled out of a `virtual_list` before its turn costs no fetch)
and are queued again if they come back. A load under way isn't stopped: a
blocking fetch runs to its end and its picture is kept, so scrolling back
shows it at once; `ImageRequest::is_cancelled` tells an app's own load
that nothing shows its picture any more, and it may stop.

Closing a window releases its pictures from the visible set. If a second
window shows the same key, the request stays active until both let go.

[Memoized subtrees](performance.md#memoized-subtrees-cxmemo) can contain
remote images. While an image loads, fades in or shows an error, the
subtree rebuilds with the view. Once the image settles, the subtree can
be reused and the picture still counts as visible. Removing the key from
the loader invalidates that cached view at the next build. Include the
image key in the memo dependencies if it can change.

### The cache

Decoded pictures are kept up to `cache_bytes` (64 MB by default; a picture
costs 4 bytes a pixel at the size it was decoded at), the least recently
shown let go of first and never one on screen, so a thumbnail that
scrolls back in shows at once. `encoded_cache_bytes(n)` (none by default)
keeps the fetched bytes too, in a budget of their own, so a picture let go
of decodes again without a fetch. A disk cache, and the HTTP caching
rules, are the app's client's.

`examples/imagefeed` is a feed of a thousand cards whose thumbnails come
from a pretend server (drawn and encoded on request after a delay, one in
seventeen failing the first time); `imagefeed --selftest` runs it
off-screen, with no network: placeholders, then the pictures, a retry, and
a fast scroll whose passed-over loads are dropped.

## Backgrounds and nine-slices

Any element can have an image behind its content, drawn over its fill and
under its border: `.background_image(...)`.

- `BackgroundImage::image(source, fit)` places a bitmap or SVG in the box per
  an `ImageFit`: a painted screen behind a menu. (`ImageFit::Cover` clips what
  overflows.) With a `radius` it is rounded with the fill.
- A `NineSlice` is a frame drawn once and stretched to any size: the bitmap
  cut into nine by `insets` (in its pixels), the four corners drawn at their
  own size, the edges stretched along their length, the center filling what
  is left. Panels, buttons, text fields, dialogue boxes and bars are skinned
  this way.

```rust
use stipple::render::{NineSlice, SliceFill};

let frame = NineSlice::new(atlas.clone(), Insets::uniform(6.0))
    .region(Rect::from_xywh(0.0, 32.0, 24.0, 24.0)) // a part of an atlas
    .edges(SliceFill::Tile)    // or Stretch (the default), Round
    .center(SliceFill::Hidden) // a hollow frame
    .scale(2.0)                // logical pixels per source pixel
    .nearest();                // hard pixels, for pixel art
panel(cx).background_image(&frame).children(vec![...]);
```

- **Edges and center**: `SliceFill::Stretch` stretches, `Tile` repeats at the
  slice's size from the start and cuts the last copy short, `Round` repeats a
  whole number of copies each stretched a little to fit (CSS's `round`), and
  `Hidden` leaves the part out.
- **Scale**: `scale` is logical pixels per source pixel. Small pixel art
  wants 2 or 3 with `.nearest()`; art drawn at twice the size for high-density
  screens wants 0.5. The corners keep their size; when the box is smaller
  than two of them they shrink together, keeping their shape.
- **Padding**: the element's padding grows, side by side, to at least the
  slice's scaled insets, so the content stays off the frame. `.padding(...)`
  on the slice sets another content padding (a frame whose drawn border is
  thinner than its cuts); `.padding(...)` on the element afterwards wins.
- **Tint and opacity**: `.tint(color)` multiplies the pixels (one gray frame,
  tinted per use), `.opacity(o)` fades it.
- **Per state**: overrides swap it like any style:
  `.hovered(|e| e.background_image(&lit))`. A tappable element with a
  background image doesn't get the theme's hover highlight (a rectangle over
  a shaped frame would show its corners): give it a hovered frame instead.
  `StateSkin::apply` sets all the states at once. For the built-in widgets,
  put the frames in a `Skin` on the theme; see
  [games.md](games.md#skins-painted-frames).

`gameui`'s "Painted" look (choose "Look" on its title menu) dresses a whole
game UI in nine-slices drawn at start-up:

<!-- live: gameui -->

`Scene::draw_nine_slice(dst, &slice)` draws one directly (in a canvas, a
game's own drawing). Each piece is an image region whose edges land on whole
physical pixels, so the pieces meet without seams at any display scale: on the
software renderer an unscaled or whole-number-scaled slice takes the region
blit's fast path, and on the GPU each piece is a textured quad from the
bitmap's one texture. A tiled edge is cut into at most 1024 pieces, a tiled
center into about 16 000; past that the tiles grow.

## Keep the `Arc`

Images compare by identity, not by pixels. Decode once and keep the `Arc` in
your state (or a `static`); building the view from the same `Arc` each frame
costs nothing, and swapping in a different one repaints just the image's area.
Decoding inside the view would decode, and repaint, every frame.

## Memory

A decoded bitmap is RGBA, 4 bytes a pixel, whatever its file's size: a
1170×2532 phone background is 11.9 MB once decoded though its JPEG was a few
hundred kilobytes, and a 4096×4096 sprite sheet 64 MB. An SVG costs its parsed
tree plus its last raster (the box's physical size, again 4 bytes a pixel).
The GPU path then holds each bitmap a second time, as an RGBA texture; it
doesn't keep compressed (ASTC, ETC2, BC) textures yet.

So decode what the screen shows, at the size it's shown at, and let the rest
go: an image is freed when the last `Arc` to it is dropped, which a game does
as it leaves a scene. Loading the next scene's art with
`AppHandle::load_asset` decodes it on a worker thread, behind a loading
screen. Pictures fetched as the view needs them are decoded at the size
they're shown at, and their cache is bounded in bytes: see
[Pictures that arrive later](#pictures-that-arrive-later).

## Limits

- On the GPU path (`App::render_with` with `stipple::gpu`), each bitmap is a
  texture cached by its `Arc`, so keeping the `Arc` also saves the upload. See
  [gpu.md](gpu.md).
- A `YuvImage` accepts 4:2:0. By default HDR pictures are tone mapped to
  SDR using their declared peak or a nominal 1000 cd/m². See
  [HDR output](video.md#hdr-output) for the platforms and GPU paths that
  support an HDR window.
- A remote image's cache counts the decoded pictures, not the textures the
  GPU path makes of them.
