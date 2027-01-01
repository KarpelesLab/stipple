# Custom painting

`Element::canvas` is a leaf whose pixels come from your code. It is laid out
and hit-tested like any other element, takes handlers, transforms and opacity,
and its content can change without rebuilding the view: you tell the app which
part of it changed, and only that part is painted again, rasterized and
presented. A terminal's grid, a chart, a waveform or a game board fits this
model.

<!-- live: canvasdemo -->

```rust
use stipple::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

const GRID: CanvasId = CanvasId(1);

let rows = Rc::new(RefCell::new(vec![String::new(); 40]));
let font = Font::system_default();
let view_rows = rows.clone();
let app = App::new((), move |_: &(), _: &mut Cx<()>| {
    let (rows, font) = (view_rows.clone(), font.clone());
    Element::canvas(GRID, move |c: &mut Canvas| {
        let Some(font) = &font else { return };
        for (i, line) in rows.borrow().iter().enumerate() {
            let top = i as f64 * 17.0;
            let row = Rect::from_xywh(0.0, top, c.size().width, 17.0);
            if !c.needs_paint(row) {
                continue; // outside the area being painted
            }
            c.fill_rect(row, Color::BLACK);
            let mut run = GlyphRun::new(font, 13.0, Color::WHITE);
            run.push_cells(line, Point::new(0.0, top), 8.0);
            c.fill_glyph_run(&run);
        }
    })
    .grow(1.0)
});

// Later, from any thread, after changing row 3:
let handle = app.handle();
handle.invalidate_canvas_rect(GRID, Rect::from_xywh(0.0, 3.0 * 17.0, 960.0, 17.0));
```

## The paint callback

`Element::canvas(id, paint)` takes a `Fn(&mut Canvas)`. A `Canvas` is a
[`Scene`](https://docs.rs/stipple/latest/stipple/render/struct.Scene.html) in
the element's own coordinates: `(0, 0)` is its top-left corner, `c.size()` its
size, and what you draw is clipped to that box. Every `Scene` method works on
it.

The callback doesn't run while the view is built: it runs when the canvas is
**rasterized**, once for each area being rasterized, and `c.dirty()` is that
area. Draw at least the dirty area. Drawing more is harmless (anything outside
it is dropped before rasterizing), so testing rows with `c.needs_paint(rect)`
is only an optimization, but for a large grid it's the one that matters. The
callback may run several times per frame, each with a different area.

The callback isn't given the app state. It reads what it draws from data it
shares with the app: an `Rc<RefCell<…>>` you also keep in the state, or an
`Arc<Mutex<…>>` a background thread writes (a terminal's PTY reader).

## Repainting

- `AppHandle::invalidate_canvas(id)` repaints all of the canvas.
- `AppHandle::invalidate_canvas_rect(id, rect)` repaints `rect`, in the
  canvas's coordinates. A terminal passes the rows that changed.

Both are safe from any thread and don't rebuild the view: the app paints the
tree already on screen again, rasterizes only the invalidated areas (the
canvas callback asked for just those), and presents only them. Invalidations
that arrive before the app gets to them are merged. If a view rebuild happens
at the same time (a state update ran too), the invalidated areas are still
added to that frame's damage.

A rebuilt view doesn't repaint a canvas on its own: a new closure every build
would otherwise repaint it every build, and a hover change elsewhere would
repaint a whole terminal. Invalidate it, or give it a `revision`:

```rust
# use stipple::prelude::*;
# struct State { generation: u64 }
# fn view(s: &State, _: &mut Cx<State>) -> Element {
Element::canvas(CanvasId(2), |c: &mut Canvas| { /* … */ })
    .revision(s.generation) // a new value repaints all of it
# }
```

Moving or resizing the canvas repaints it, like any element. Through a
transform, invalidated areas are presented where the canvas is drawn.

## Scrolling

When a terminal's output scrolls by a line, nearly every pixel moves and only
one row is new. `AppHandle::scroll_canvas_rect(id, rect, delta)` moves what
the canvas shows in `rect` (its coordinates) by `delta` without painting it
again: the pixels already on screen are copied, and the paint callback is
asked only for the part of `rect` they uncover.

```rust
# use stipple::prelude::*;
# use stipple::geometry::Vec2;
# fn f(handle: AppHandle<()>, lines: &mut Vec<String>, size: Size) {
# const GRID: CanvasId = CanvasId(1);
lines.remove(0);
lines.push("new output".into());
// Everything up a row; the callback paints the bottom row.
let screen = Rect::from_xywh(0.0, 0.0, size.width, size.height);
handle.scroll_canvas_rect(GRID, screen, Vec2::new(0.0, -17.0));
# }
```

A scroll region (`DECSTBM`) passes just its rows. Change the data first, then
scroll: the move applies to the canvas as it was last painted. Repaints asked
for before the scroll move with the pixels, repaints asked for after it stay
where they were asked for, and several scrolls in one frame add up. What is
drawn over the canvas (a focus ring, a popup, a scroll bar) stays where it is.

The pixels move with whatever shows through the canvas, so scroll an area the
canvas paints opaquely, as a terminal does when it fills its background. A
canvas drawn rotated, scaled or faded, or a move by part of a device pixel,
repaints the whole of `rect` instead. On the software renderer the window's
pixels are moved; on a GPU renderer the canvas's texture moves its own (see
[gpu.md](gpu.md)).

## What to draw with

- Rects and rounded rects: `fill_rect`, `stroke_rect`, `fill_round_rect`,
  `stroke_round_rect`.
- Lines and paths: `draw_line(from, to, color, width)`, and `Path` (lines,
  quadratic and cubic Béziers) with `fill_path` and `stroke_path`;
  `StrokeStyle` sets the width, `LineCap`, `LineJoin` and a dash pattern.
- Bitmaps: `draw_image(rect, Arc<Pixmap>)` for straight-alpha RGBA. Drawing
  doesn't copy the pixels; when rasterizing, only the part of the bitmap inside
  the area being rasterized is copied. Keep the `Arc` and draw it every time
  (an inline sixel or iTerm2 image).
- Parts of bitmaps: `draw_image_region(src, dst, &image, &opts)` draws a
  source rect (a sprite-sheet frame, a tile) flipped, rotated, scaled, tinted,
  faded, smooth or as hard pixels, through fast blits; see
  [games.md](games.md).
- Text at exact positions: `GlyphRun` holds clusters, each with its pen on the
  baseline, in one `Font` (family and style, so a bold run is a run with
  `font.bold()`), size and color, plus an optional `Decoration` (underlines in
  any style, strikethrough, overline) drawn along each stretch of adjacent
  clusters. `push_cells(text, top_left, advance)` places one character per cell;
  `push_cell(cluster, pen, width)` places a cluster spanning cells or carrying
  combining marks; `push(cluster, pen)` uses the cluster's own advance. Draw it
  with `fill_glyph_run`. `draw_decoration` draws decorations alone.
- Laid-out text: `fill_text(text, origin, &TextPaint::new(&font, size, color))`
  and `fill_layout`, as anywhere else.
- Clips: `push_clip(rect)` … `pop_clip()`, and `push_round_clip(rect,
  radius)` for a box with rounded corners, antialiased (a round avatar, a
  thumbnail); clips nest. `draw_image_source_rounded` draws an `ImageSource`
  with its corners rounded.
- Anything else: `push_node` takes an `oxideav-core` node.

## Blend modes

Everything is drawn source-over unless it is inside a blend scope:
`push_blend(mode)` … `pop_blend()` on the canvas (or any `Scene`), with
`stipple::render::BlendMode`.

```rust
use stipple::render::BlendMode;

c.push_blend(BlendMode::Add);
c.fill_round_rect(glow, 12.0, Color::rgba(255, 160, 40, 120));
c.draw_image_region(src, dst, &sparks, &opts);
c.pop_blend();
```

Colors are premultiplied by their alpha; with `s` the color being drawn, `d`
what is there and `sa` the alpha of `s`, per channel:

| Mode | Color | Alpha | For |
| --- | --- | --- | --- |
| `Normal` | `s + d·(1 − sa)` | `sa + da·(1 − sa)` | the default |
| `Add` | `min(1, s + d)` | `min(1, sa + da)` | glows, fire, sparks |
| `Multiply` | `d·(s + 1 − sa)` | unchanged | shadows, tinting |
| `Screen` | `s + d·(1 − s)` | `sa + da·(1 − sa)` | lightening without clipping |

So a fully transparent pixel never changes anything, in any mode, and
`Multiply` draws nothing where nothing was drawn yet (it only darkens what is
there). Antialiased edges and translucent colors scale `s` and `sa` alike,
which fades each mode toward leaving the destination alone.

- Each primitive in the scope (a rect, a path, a glyph, an image region)
  blends on its own with what is under it, in order: two overlapping additive
  rects add twice where they overlap.
- A translucent layer (`push_layer` with an opacity below 1) inside a scope
  is drawn on its own, source-over, and then blended once as a whole with the
  scope's mode.
- Scopes nest; the inner mode replaces the outer one until it is popped
  (`push_blend(BlendMode::Normal)` inside a scope draws source-over again).
  The content of a translucent layer or of `draw_offscreen` starts at
  `Normal`, whatever scope the layer itself is in.
- Clips, transforms and opacity work as outside a scope.

The software and GPU renderers give the same result (compared in the GPU
tests, see [gpu.md](gpu.md#what-is-drawn-how)). In the software renderer
source-over keeps its fast paths, and each primitive in a scope is blended
separately instead of merged into runs with its neighbors, so a scope costs
somewhat more per primitive. On a GPU a mode is a blend state: a change of
mode ends a batch, so draw what shares a mode together (scopes of one mode
drawn one after the other, with nothing between them, are one change of
state: two additive particle systems in a row share their draw calls).

### In a vector export

A scene exported as vectors (`into_vector_frame`, the `oxideav-core`
`VectorFrame` an SVG or PDF writer takes) draws a scope's content
source-over: the mode is lost, and nothing marks where the scope was. The
frame's nodes have no place for it:

- A `Group` carries a transform, an opacity, a clip and a cache key, and no
  blend mode, so there is nothing for a writer to turn into SVG's
  `mix-blend-mode` or a PDF graphics state's `/BM`.
- The one node that blends is a filter (`Node::Filter` with an `feBlend`
  primitive, in `oxideav-core` 0.1.44 and later; its `BlendMode` has the
  sixteen PDF and CSS modes, no additive one). It blends two of the filter's
  own inputs; blending with what is under the node would take the
  `BackgroundImage` input, which Filter Effects 1 dropped, browsers never
  drew and `oxideav-raster` doesn't offer. It would also blend the scope once
  as a whole, where a scope blends each primitive on its own.

Were the frame to get a blend mode on groups, the modes map this way (each
primitive of the scope its own blended element, a translucent layer one
element):

| Mode | SVG / CSS `mix-blend-mode` | PDF `/BM` | Exact? |
| --- | --- | --- | --- |
| `Screen` | `screen` | `/Screen` | yes, alpha included |
| `Multiply` | `multiply` | `/Multiply` | over an opaque backdrop. Over a translucent one they also draw the source where nothing is (`s·(1 − da)` more, and alpha grows); `Multiply` here leaves alpha alone |
| `Add` | `plus-lighter` | none | in SVG and CSS, yes; PDF has no additive mode (the nearest, `/Screen`, is dimmer wherever both are lit) |

Until then, to export a blended picture, rasterize it (`SoftwareRenderer`)
and place the image.

## Cost, and checking it

The software rasterizer works area by area: for an area repaint, everything that
can't touch the area is dropped first, so repainting one row of a 120×36 grid
costs about one row's worth. A whole frame with many primitives (a screenful
of glyphs, or any canvas) is rasterized in bands of 32 pixel rows the same way,
with the same result.

Ordinary labels and positioned glyph runs share the software renderer's
coverage masks. The renderer caches each glyph by font, size, transform
and position within a pixel, rounded to 1/128 of a pixel. It can reuse
the mask in different colors. The cache is limited to 16 MiB per thread.
GPU renderers keep the glyphs in their atlas. Every cell of a 200×60 grid in mixed colors repaints in
about 3 ms on an Apple M5 (6 ms at scale 2), and scrolling it by a line in
0.2 ms (`canvas_full_1x`, `canvas_full_2x` and `canvas_scroll` in
[performance.md](performance.md)).

`RasterStats::get()` / `RasterStats::take()` report how many pixels the
software rasterizer has filled, and in how many runs. The `canvasdemo` example
animates a 120×36 grid from a background thread at the display's refresh rate,
changing a few rows per tick; with `--selftest` it checks that the pixels
rasterized add up to the invalidated rows and not to whole frames. CI runs it on
X11, Wayland, Windows and macOS.

A custom renderer set with `App::render_with` gets the scene. The structured
`DrawCmd`s don't describe paths or canvases (`Scene::has_effects` returns `true`
for such a scene), but `stipple::gpu::render_scene_scaled` walks the scene's
nodes instead: it runs a canvas's paint callback for the part on screen and
draws what it painted on the GPU like the rest of the scene (see
[gpu.md](gpu.md)).

## Viewport content from another thread

For content a background thread renders into a whole bitmap (a video frame, a
sandboxed page), an embedded viewport (`Element::viewport`) fits better than a
canvas. `AppHandle::set_viewport_content(id, pixmap)` (and
`clear_viewport_content`) replace a viewport's content from any thread while
the app runs; only the viewport's area is presented, and the view isn't
rebuilt. Content that is already a GPU buffer (a content process's
`dma-buf` or `IOSurface`, a DXGI shared handle) goes through
`AppHandle::set_viewport_external(id, image)`: a GPU renderer imports it
without a copy (see [gpu.md](gpu.md#external-images-without-a-copy)). Area repaints now work on windows with viewports too: the content is
put back over its placeholder after each area render.
